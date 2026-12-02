// SPDX-License-Identifier: GPL-3.0-or-later
//! Two-way sync for one account.
//!
//! The SQLite lock is held only around local reads and writes. HTTP runs
//! without it. A 412 refetches and merges; it never becomes a PUT without
//! a precondition.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use crate::ics;
use crate::merge;
use crate::store::{List, Store, Task};

use super::caldav::{self, CollectionDelta, FetchedBody, RemoteChange, Session};
use super::plan::{Conflict412, PushAction, RemoteAction, after_412, plan_push, plan_remote};

const RETRIES_AFTER_CONFLICT: u32 = 1;

pub async fn sync_account(
    store: &Mutex<Store>,
    account_id: i64,
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<Vec<String>, String> {
    let session = Session::connect(server_url, username, password)
        .await
        .map_err(|err| err.message)?;
    let (home, calendars) = session.discover().await.map_err(|err| err.message)?;
    {
        let db = lock(store);
        db.set_caldav_home(account_id, &home)
            .map_err(|err| err.to_string())?;
    }

    let mut warnings = Vec::new();
    let known = {
        let db = lock(store);
        db.lists_including_deleted()
            .map_err(|err| err.to_string())?
            .into_iter()
            .filter(|list| list.account_id == Some(account_id))
            .collect::<Vec<_>>()
    };
    let hidden: HashSet<String> = known
        .iter()
        .filter(|list| list.deleted)
        .filter_map(|list| list.href.as_deref().map(caldav::normalise_href))
        .collect();

    for calendar in &calendars {
        let href = caldav::normalise_href(&calendar.href);
        if hidden.contains(&href) {
            continue;
        }
        let list_id = {
            let db = lock(store);
            db.upsert_remote_list(
                account_id,
                &calendar.href,
                &calendar.name,
                calendar.color.as_deref(),
            )
            .map_err(|err| err.to_string())?
        };
        if let Err(err) = sync_list(&session, store, list_id).await {
            warnings.push(err);
        }
    }

    for list in &known {
        if list.deleted || list.href.is_some() {
            continue;
        }
        match session.mkcalendar(&home, &list.display_name).await {
            Ok(href) => {
                if let Err(err) = lock(store).set_list_href(list.id, &href) {
                    warnings.push(err.to_string());
                    continue;
                }
                if let Err(err) = sync_list(&session, store, list.id).await {
                    warnings.push(err);
                }
            }
            Err(err) => warnings.push(format!(
                "could not create calendar {}: {}",
                list.display_name, err.message
            )),
        }
    }

    push_dirty(&session, store, account_id, &mut warnings).await;
    Ok(warnings)
}

async fn sync_list(session: &Session, store: &Mutex<Store>, list_id: i64) -> Result<(), String> {
    let list = lock(store).list(list_id).map_err(|err| err.to_string())?;
    let href = list
        .href
        .clone()
        .ok_or_else(|| format!("list {} has no href", list.display_name))?;
    let (token, ctag) = session
        .collection_props(&href)
        .await
        .map_err(|err| err.message)?;
    if unchanged(&list, token.as_deref(), ctag.as_deref()) {
        return Ok(());
    }
    let delta = session
        .delta(&href, list.sync_token.as_deref())
        .await
        .map_err(|err| err.message)?;
    apply_delta(session, store, &list, &delta).await?;
    let new_token = delta.new_token.as_deref().or(token.as_deref());
    lock(store)
        .set_list_sync(list_id, new_token, ctag.as_deref())
        .map_err(|err| err.to_string())?;
    Ok(())
}

fn unchanged(list: &List, token: Option<&str>, ctag: Option<&str>) -> bool {
    if token.is_none() && ctag.is_none() {
        return false;
    }
    if list.sync_token.is_none() && list.ctag.is_none() {
        return false;
    }
    list.sync_token.as_deref() == token && list.ctag.as_deref() == ctag
}

async fn apply_delta(
    session: &Session,
    store: &Mutex<Store>,
    list: &List,
    delta: &CollectionDelta,
) -> Result<(), String> {
    let href = list.href.clone().unwrap_or_default();
    let tasks = lock(store)
        .tasks_including_tombstones(list.id)
        .map_err(|err| err.to_string())?;
    let mut by_href: HashMap<String, Vec<Task>> = HashMap::new();
    for task in tasks {
        if let Some(task_href) = task.href.as_deref() {
            by_href
                .entry(caldav::normalise_href(task_href))
                .or_default()
                .push(task);
        }
    }

    let mut fetch_hrefs = Vec::new();
    let mut present = HashSet::new();
    for change in &delta.changes {
        let key = caldav::normalise_href(&change.href);
        if change.deleted {
            apply_absent(store, by_href.get(&key).cloned().unwrap_or_default())?;
            continue;
        }
        present.insert(key.clone());
        let local = by_href.get(&key);
        if needs_fetch(local, change) {
            fetch_hrefs.push(change.href.clone());
        }
    }
    if delta.full {
        for (key, tasks) in &by_href {
            if !present.contains(key) {
                apply_absent(store, tasks.clone())?;
            }
        }
    }

    let bodies = session
        .fetch(&href, &fetch_hrefs)
        .await
        .map_err(|err| err.message)?;
    let fetched_keys: HashSet<String> = bodies
        .iter()
        .map(|body| caldav::normalise_href(&body.href))
        .collect();
    for requested in &fetch_hrefs {
        if !fetched_keys.contains(&caldav::normalise_href(requested)) {
            apply_absent(
                store,
                by_href
                    .get(&caldav::normalise_href(requested))
                    .cloned()
                    .unwrap_or_default(),
            )?;
        }
    }
    for body in bodies {
        apply_body(store, list.id, &body)?;
    }
    Ok(())
}

fn needs_fetch(local: Option<&Vec<Task>>, change: &RemoteChange) -> bool {
    let Some(tasks) = local else {
        return true;
    };
    if tasks.is_empty() {
        return true;
    }
    tasks.iter().any(|task| {
        task.dirty
            || task.tombstone
            || task.etag.as_deref() != change.etag.as_deref()
            || change.etag.is_none()
    })
}

fn apply_absent(store: &Mutex<Store>, tasks: Vec<Task>) -> Result<(), String> {
    let db = lock(store);
    for task in tasks {
        match plan_remote(task.dirty, task.tombstone, false, true) {
            RemoteAction::DeleteLocal | RemoteAction::DropTombstone => {
                db.remove_task(task.id).map_err(|err| err.to_string())?;
            }
            RemoteAction::Recreate | RemoteAction::KeepLocal | RemoteAction::DeleteOnServer => {}
            RemoteAction::Upsert | RemoteAction::Merge | RemoteAction::AdoptRemote => {}
        }
    }
    Ok(())
}

fn apply_body(store: &Mutex<Store>, list_id: i64, body: &FetchedBody) -> Result<(), String> {
    let pieces = ics::tasks_from_resource(&body.data).map_err(|err| err.to_string())?;
    let db = lock(store);
    let existing = db
        .tasks_including_tombstones(list_id)
        .map_err(|err| err.to_string())?;
    for piece in pieces {
        let fields = ics::first_todo(&piece).map_err(|err| err.to_string())?;
        let local = existing.iter().find(|task| task.uid == fields.uid);
        let Some(task) = local else {
            db.apply_remote(list_id, &body.href, &body.etag, &piece)
                .map_err(|err| err.to_string())?;
            continue;
        };
        let etag_changed = task.etag.as_deref() != Some(body.etag.as_str());
        match plan_remote(task.dirty, task.tombstone, true, etag_changed) {
            RemoteAction::Upsert | RemoteAction::AdoptRemote => {
                db.apply_remote(list_id, &body.href, &body.etag, &piece)
                    .map_err(|err| err.to_string())?;
            }
            RemoteAction::Merge => {
                let base = task.base_ics.as_deref().unwrap_or(task.raw_ics.as_str());
                let merged = merge::merge(base, &task.raw_ics, &piece);
                db.set_dirty_raw(task.id, &merged)
                    .map_err(|err| err.to_string())?;
            }
            RemoteAction::KeepLocal | RemoteAction::DeleteOnServer | RemoteAction::Recreate => {}
            RemoteAction::DeleteLocal | RemoteAction::DropTombstone => {
                db.remove_task(task.id).map_err(|err| err.to_string())?;
            }
        }
    }
    Ok(())
}

async fn push_dirty(
    session: &Session,
    store: &Mutex<Store>,
    account_id: i64,
    warnings: &mut Vec<String>,
) {
    let tasks = match lock(store).dirty_tasks(account_id) {
        Ok(tasks) => tasks,
        Err(err) => {
            warnings.push(err.to_string());
            return;
        }
    };
    for task in tasks {
        if let Err(err) = push_task(session, store, &task).await {
            warnings.push(err);
        }
    }
}

async fn push_task(session: &Session, store: &Mutex<Store>, task: &Task) -> Result<(), String> {
    let list = lock(store)
        .list(task.list_id)
        .map_err(|err| err.to_string())?;
    let collection = list
        .href
        .clone()
        .ok_or_else(|| format!("list {} is not on the server yet", list.display_name))?;
    let action = plan_push(task.dirty, task.tombstone, task.etag.is_some());
    let Some(action) = action else {
        return Ok(());
    };
    match action {
        PushAction::DropNeverSynced => {
            lock(store)
                .remove_task(task.id)
                .map_err(|err| err.to_string())?;
            Ok(())
        }
        PushAction::Create => {
            let href = task
                .href
                .clone()
                .unwrap_or_else(|| caldav::resource_href(&collection, &task.uid));
            put_creating(session, store, task, &collection, &href).await
        }
        PushAction::Update => {
            let href = task
                .href
                .clone()
                .ok_or_else(|| format!("task {} has no href", task.uid))?;
            let etag = task.etag.clone().unwrap_or_default();
            let body = fresh_raw(store, task.id)?;
            match session.put_update(&href, &body, &etag).await {
                Ok(new_etag) => {
                    lock(store)
                        .mark_synced(task.id, &href, &new_etag)
                        .map_err(|err| err.to_string())?;
                    Ok(())
                }
                Err(err) if err.conflict => {
                    resolve_conflict(session, store, task, &collection, &href).await
                }
                Err(err) => Err(err.message),
            }
        }
        PushAction::Delete => {
            let href = task
                .href
                .clone()
                .ok_or_else(|| format!("task {} has no href", task.uid))?;
            let etag = task.etag.clone().unwrap_or_default();
            match session.delete(&href, &etag).await {
                Ok(()) => {
                    lock(store)
                        .remove_task(task.id)
                        .map_err(|err| err.to_string())?;
                    Ok(())
                }
                Err(err) if err.conflict || err.status == Some(404) => {
                    resolve_conflict(session, store, task, &collection, &href).await
                }
                Err(err) => Err(err.message),
            }
        }
    }
}

async fn put_creating(
    session: &Session,
    store: &Mutex<Store>,
    task: &Task,
    collection: &str,
    href: &str,
) -> Result<(), String> {
    let body = fresh_raw(store, task.id)?;
    match session.put_new(href, &body).await {
        Ok(etag) => {
            lock(store)
                .mark_synced(task.id, href, &etag)
                .map_err(|err| err.to_string())?;
            Ok(())
        }
        Err(err) if err.conflict => resolve_conflict(session, store, task, collection, href).await,
        Err(err) => Err(err.message),
    }
}

/// One refetch. Edit versus a deleted resource is recreated with `If-None-Match`.
/// A remote edit versus a local delete keeps the server copy. No unconditional PUT.
async fn resolve_conflict(
    session: &Session,
    store: &Mutex<Store>,
    task: &Task,
    collection: &str,
    href: &str,
) -> Result<(), String> {
    let remote = session
        .fetch_one(collection, href)
        .await
        .map_err(|err| err.message)?;
    let task = fresh_task(store, task.id)?;
    match after_412(task.tombstone, remote.is_some()) {
        Conflict412::AlreadyGone => {
            lock(store)
                .remove_task(task.id)
                .map_err(|err| err.to_string())?;
            Ok(())
        }
        Conflict412::AdoptRemote => {
            let remote = remote.ok_or_else(|| "missing remote body".to_string())?;
            adopt(store, task.list_id, &remote)
        }
        Conflict412::Recreate => {
            let body = task.raw_ics.clone();
            match session.put_new(href, &body).await {
                Ok(etag) => lock(store)
                    .mark_synced(task.id, href, &etag)
                    .map_err(|err| err.to_string()),
                Err(err) => Err(err.message),
            }
        }
        Conflict412::MergeAndPut => {
            let remote = remote.ok_or_else(|| "missing remote body".to_string())?;
            let piece = remote_piece_for(&remote.data, &task.uid).unwrap_or(remote.data.clone());
            let base = task.base_ics.as_deref().unwrap_or(task.raw_ics.as_str());
            let merged = merge::merge(base, &task.raw_ics, &piece);
            lock(store)
                .set_dirty_raw(task.id, &merged)
                .map_err(|err| err.to_string())?;
            match session.put_update(href, &merged, &remote.etag).await {
                Ok(etag) => lock(store)
                    .mark_synced(task.id, href, &etag)
                    .map_err(|err| err.to_string()),
                Err(err) if RETRIES_AFTER_CONFLICT == 1 => Err(format!(
                    "conflict on {} remains after one merge: {}",
                    task.uid, err.message
                )),
                Err(err) => Err(err.message),
            }
        }
    }
}

fn adopt(store: &Mutex<Store>, list_id: i64, remote: &FetchedBody) -> Result<(), String> {
    let pieces = ics::tasks_from_resource(&remote.data).map_err(|err| err.to_string())?;
    let db = lock(store);
    if pieces.is_empty() {
        return Err(format!("{} has no VTODO", remote.href));
    }
    for piece in pieces {
        db.apply_remote(list_id, &remote.href, &remote.etag, &piece)
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

fn remote_piece_for(raw: &str, uid: &str) -> Option<String> {
    let pieces = ics::tasks_from_resource(raw).ok()?;
    pieces.into_iter().find(|piece| {
        ics::first_todo(piece)
            .ok()
            .is_some_and(|fields| fields.uid == uid)
    })
}

fn fresh_raw(store: &Mutex<Store>, id: i64) -> Result<String, String> {
    Ok(fresh_task(store, id)?.raw_ics)
}

fn fresh_task(store: &Mutex<Store>, id: i64) -> Result<Task, String> {
    lock(store).task(id).map_err(|err| err.to_string())
}

fn lock(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(|err| err.into_inner())
}

/// Commands from the GTK thread. The password lives only in this process.
pub enum Command {
    Sync {
        store: std::sync::Arc<Mutex<Store>>,
        account_id: i64,
        server_url: String,
        username: String,
        password: String,
    },
    Shutdown,
}

pub enum Event {
    Finished { warnings: Vec<String> },
    Failed { message: String },
}

pub struct Handle {
    commands: async_channel::Sender<Command>,
    events: async_channel::Receiver<Event>,
}

impl Handle {
    pub fn spawn() -> Self {
        let (cmd_tx, cmd_rx) = async_channel::bounded::<Command>(4);
        let (ev_tx, ev_rx) = async_channel::unbounded::<Event>();
        std::thread::Builder::new()
            .name("tikk-sync".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(err) => {
                        let _ = ev_tx.try_send(Event::Failed {
                            message: format!("sync runtime failed: {err}"),
                        });
                        return;
                    }
                };
                runtime.block_on(async move {
                    while let Ok(command) = cmd_rx.recv().await {
                        match command {
                            Command::Shutdown => break,
                            Command::Sync {
                                store,
                                account_id,
                                server_url,
                                username,
                                password,
                            } => {
                                let event = match sync_account(
                                    &store,
                                    account_id,
                                    &server_url,
                                    &username,
                                    &password,
                                )
                                .await
                                {
                                    Ok(warnings) => Event::Finished {
                                        warnings: warnings
                                            .into_iter()
                                            .map(|warning| caldav::redact(&warning, &password))
                                            .collect(),
                                    },
                                    Err(message) => Event::Failed {
                                        message: caldav::redact(&message, &password),
                                    },
                                };
                                if ev_tx.send(event).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            })
            .ok();
        Self {
            commands: cmd_tx,
            events: ev_rx,
        }
    }

    pub fn request(&self, command: Command) {
        if self.commands.try_send(command).is_err() {
            // A sync is already queued. The running one finishes, and the
            // caller sets a follow-up flag when the channel is full.
        }
    }

    pub fn command_sender(&self) -> async_channel::Sender<Command> {
        self.commands.clone()
    }

    pub fn event_receiver(&self) -> async_channel::Receiver<Event> {
        self.events.clone()
    }

    pub fn try_event(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    pub fn shutdown(&self) {
        let _ = self.commands.try_send(Command::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{AccountKind, Store};

    #[test]
    fn skip_only_when_a_known_token_matches() {
        let store = Store::open_memory().unwrap();
        let id = store.create_list("Work", None).unwrap();
        let list = store.list(id).unwrap();
        assert!(!unchanged(&list, None, None));
        assert!(!unchanged(&list, Some("t"), Some("c")));
        store.set_list_sync(id, Some("t"), Some("c")).unwrap();
        let list = store.list(id).unwrap();
        assert!(unchanged(&list, Some("t"), Some("c")));
        assert!(!unchanged(&list, Some("t2"), Some("c")));
        assert!(!unchanged(&list, None, None));
    }

    #[tokio::test]
    #[ignore = "needs a Nextcloud on TIKK_IT_URL"]
    async fn nextcloud_round_trip() {
        let url = match std::env::var("TIKK_IT_URL") {
            Ok(url) => url,
            Err(_) => return,
        };
        let username = std::env::var("TIKK_IT_USER").expect("TIKK_IT_USER");
        let password = std::env::var("TIKK_IT_PASSWORD").expect("TIKK_IT_PASSWORD");
        let store = Mutex::new(Store::open_memory().unwrap());
        let account = {
            let db = lock(&store);
            db.create_account(AccountKind::Manual, None, Some(&url), Some(&username), None)
                .unwrap()
        };
        let list_id = lock(&store).create_list("Tikk IT", Some(account)).unwrap();
        let parent = lock(&store)
            .create_task(list_id, "Parent", None, Some(0))
            .unwrap();
        lock(&store)
            .create_task(list_id, "Child", Some(&parent.uid), Some(0))
            .unwrap();

        let warnings = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("first sync");
        assert!(warnings.is_empty(), "{warnings:?}");
        let parent = lock(&store).task(parent.id).unwrap();
        assert!(!parent.dirty, "pushed task stays dirty");
        assert!(parent.etag.is_some(), "missing etag");
        let href = parent.href.clone().unwrap();
        let child = lock(&store)
            .tasks(list_id)
            .unwrap()
            .into_iter()
            .find(|task| task.summary == "Child")
            .unwrap();
        assert!(child.etag.is_some(), "subtask was not pushed");

        let session = Session::connect(&url, &username, &password)
            .await
            .expect("reconnect");
        let collection = lock(&store).list(list_id).unwrap().href.unwrap();
        let remote = session
            .fetch_one(&collection, &href)
            .await
            .expect("fetch")
            .expect("remote body");
        let edited = ics::set_summary(&remote.data, "Parent remote", &ics::stamp_now()).unwrap();
        session
            .put_update(&href, &edited, &remote.etag)
            .await
            .expect("remote edit");

        let warnings = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("second sync");
        assert!(warnings.is_empty(), "{warnings:?}");
        let parent = lock(&store).task(parent.id).unwrap();
        assert_eq!(parent.summary, "Parent remote");
        assert!(!parent.dirty);

        lock(&store).set_summary(parent.id, "Parent local").unwrap();
        // LAST-MODIFIED is whole seconds. An equal stamp keeps the local
        // edit, so the server edit has to fall on a later second.
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let remote = session
            .fetch_one(&collection, &href)
            .await
            .unwrap()
            .unwrap();
        let edited = ics::set_summary(&remote.data, "Parent server", &ics::stamp_now()).unwrap();
        session
            .put_update(&href, &edited, &remote.etag)
            .await
            .unwrap();
        let warnings = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("conflict sync");
        assert!(warnings.is_empty(), "{warnings:?}");
        let parent = lock(&store).task(parent.id).unwrap();
        assert_eq!(parent.summary, "Parent server");
        assert!(!parent.dirty, "merged task must be clean");
        let hrefs = lock(&store)
            .tasks_including_tombstones(list_id)
            .unwrap()
            .into_iter()
            .filter(|task| task.summary.starts_with("Parent"))
            .count();
        assert_eq!(hrefs, 1, "412 must not create a second copy");
    }
}
