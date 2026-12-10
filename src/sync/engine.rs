// SPDX-License-Identifier: GPL-3.0-or-later
//! Two-way sync for one account.
//!
//! The SQLite lock is held only around local reads and writes. HTTP runs
//! without it. A 412 refetches and merges; it never becomes a PUT without
//! a precondition. A write the server refuses (403, 404, 405) is final: the
//! local change is rolled back and leaves the queue, so it is never retried.
//! Errors are kept per list in the returned [`SyncReport`].

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard};

use crate::ics;
use crate::merge;
use crate::store::{List, Store, Task};

use super::caldav::{self, CollectionDelta, DavFailure, FetchedBody, RemoteChange, Session};
use super::plan::{
    Conflict412, PushAction, RemoteAction, WriteFailure, after_412, classify_write_failure,
    plan_push, plan_remote,
};
use super::report::{RejectReason, Rejection, SyncFailure, SyncReport};

const RETRIES_AFTER_CONFLICT: u32 = 1;

/// A step that either finished or was undone because the server said no.
enum PushOutcome {
    Done,
    Rejected(Rejection),
}

pub async fn sync_account(
    store: &Mutex<Store>,
    account_id: i64,
    server_url: &str,
    username: &str,
    password: &str,
) -> Result<SyncReport, SyncFailure> {
    let session = Session::connect(server_url, username, password)
        .await
        .map_err(SyncFailure::from)?;
    let (home, calendars) = session.discover().await.map_err(SyncFailure::from)?;
    {
        let db = lock(store);
        db.set_caldav_home(account_id, &home)
            .map_err(|err| err.to_string())?;
    }

    let mut report = SyncReport::default();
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
            let id = db
                .upsert_remote_list(
                    account_id,
                    &calendar.href,
                    &calendar.name,
                    calendar.color.as_deref(),
                )
                .map_err(|err| err.to_string())?;
            // The server's word on privileges wins. A server that says
            // nothing leaves the flag as it was.
            if let Some(writable) = calendar.writable {
                db.set_list_read_only(id, !writable)
                    .map_err(|err| err.to_string())?;
            }
            if let Some(owned) = calendar.owned {
                db.set_list_owned(id, owned)
                    .map_err(|err| err.to_string())?;
            }
            id
        };
        // Changes queued before Tikk knew the list was read-only (an item
        // added on a phone, say) are undone first, so they never reach the
        // server and the pull below starts from clean rows.
        settle_read_only(store, list_id, &mut report);
        match sync_list(&session, store, list_id).await {
            Ok(()) => report.reached.push(list_id),
            Err(err) => report.add_issue(list_id, err),
        }
    }

    for list in &known {
        if list.deleted || list.href.is_some() {
            continue;
        }
        match session.mkcalendar(&home, &list.display_name).await {
            Ok(href) => {
                if let Err(err) = lock(store).set_list_href(list.id, &href) {
                    report.add_issue(list.id, SyncFailure::other(err.to_string()));
                    continue;
                }
                match sync_list(&session, store, list.id).await {
                    Ok(()) => report.reached.push(list.id),
                    Err(err) => report.add_issue(list.id, err),
                }
            }
            Err(err) => report.add_issue(
                list.id,
                SyncFailure {
                    detail: format!(
                        "could not create calendar {}: {}",
                        list.display_name, err.message
                    ),
                    ..SyncFailure::from(err)
                },
            ),
        }
    }

    push_dirty(&session, store, account_id, &mut report).await;
    Ok(report)
}

/// Undo every pending change in a list the server will not let us write.
fn settle_read_only(store: &Mutex<Store>, list_id: i64, report: &mut SyncReport) {
    let db = lock(store);
    let Ok(list) = db.list(list_id) else {
        return;
    };
    if !list.read_only {
        return;
    }
    if let Ok(undone) = db.roll_back_list(list_id) {
        for done in undone {
            report.rejections.push(Rejection {
                list_id,
                summary: done.summary,
                change: done.change,
                reason: RejectReason::ReadOnly,
            });
        }
    }
}

async fn sync_list(
    session: &Session,
    store: &Mutex<Store>,
    list_id: i64,
) -> Result<(), SyncFailure> {
    let list = lock(store).list(list_id).map_err(|err| err.to_string())?;
    let href = list
        .href
        .clone()
        .ok_or_else(|| format!("list {} has no href", list.display_name))?;
    let (token, ctag) = session
        .collection_props(&href)
        .await
        .map_err(SyncFailure::from)?;
    if unchanged(&list, token.as_deref(), ctag.as_deref()) {
        return Ok(());
    }
    let delta = session
        .delta(&href, list.sync_token.as_deref())
        .await
        .map_err(SyncFailure::from)?;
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
) -> Result<(), SyncFailure> {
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
        .map_err(SyncFailure::from)?;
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
    report: &mut SyncReport,
) {
    let tasks = match lock(store).dirty_tasks(account_id) {
        Ok(tasks) => tasks,
        Err(err) => {
            // No list to pin this on. It belongs to every list that has work.
            let list_ids: HashSet<i64> = lock(store)
                .lists_including_deleted()
                .unwrap_or_default()
                .into_iter()
                .filter(|list| list.account_id == Some(account_id) && !list.deleted)
                .map(|list| list.id)
                .collect();
            for id in list_ids {
                report.add_issue(id, SyncFailure::other(err.to_string()));
            }
            return;
        }
    };
    for task in tasks {
        match push_task(session, store, &task).await {
            Ok(PushOutcome::Done) => {}
            Ok(PushOutcome::Rejected(rejection)) => report.rejections.push(rejection),
            Err(err) => report.add_issue(task.list_id, err),
        }
    }
}

async fn push_task(
    session: &Session,
    store: &Mutex<Store>,
    task: &Task,
) -> Result<PushOutcome, SyncFailure> {
    let list = lock(store)
        .list(task.list_id)
        .map_err(|err| err.to_string())?;
    let collection = list
        .href
        .clone()
        .ok_or_else(|| format!("list {} is not on the server yet", list.display_name))?;
    let action = plan_push(task.dirty, task.tombstone, task.etag.is_some());
    let Some(action) = action else {
        return Ok(PushOutcome::Done);
    };
    if list.read_only && !matches!(action, PushAction::DropNeverSynced) {
        // Never send a write the server has already said it will not take.
        return rejected(store, task, &list, RejectReason::ReadOnly);
    }
    match action {
        PushAction::DropNeverSynced => {
            lock(store)
                .remove_task(task.id)
                .map_err(|err| err.to_string())?;
            Ok(PushOutcome::Done)
        }
        PushAction::Create => {
            let href = task
                .href
                .clone()
                .unwrap_or_else(|| caldav::resource_href(&collection, &task.uid));
            put_creating(session, store, task, &list, &href).await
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
                    Ok(PushOutcome::Done)
                }
                Err(err) => match classify_write_failure(err.status) {
                    // Some servers answer 404 to an If-Match PUT when the
                    // resource is gone. Look before deciding.
                    WriteFailure::Conflict | WriteFailure::Refused(404) => {
                        resolve_conflict(session, store, task, &list, &href, err.status).await
                    }
                    WriteFailure::Refused(code) => {
                        refused(store, task, &list, code).map(PushOutcome::Rejected)
                    }
                    WriteFailure::Transient => Err(err.into()),
                },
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
                    Ok(PushOutcome::Done)
                }
                Err(err) => match classify_write_failure(err.status) {
                    WriteFailure::Conflict | WriteFailure::Refused(404) => {
                        resolve_conflict(session, store, task, &list, &href, err.status).await
                    }
                    WriteFailure::Refused(code) => {
                        refused(store, task, &list, code).map(PushOutcome::Rejected)
                    }
                    WriteFailure::Transient => Err(err.into()),
                },
            }
        }
    }
}

async fn put_creating(
    session: &Session,
    store: &Mutex<Store>,
    task: &Task,
    list: &List,
    href: &str,
) -> Result<PushOutcome, SyncFailure> {
    let body = fresh_raw(store, task.id)?;
    match session.put_new(href, &body).await {
        Ok(etag) => {
            lock(store)
                .mark_synced(task.id, href, &etag)
                .map_err(|err| err.to_string())?;
            Ok(PushOutcome::Done)
        }
        Err(err) => match classify_write_failure(err.status) {
            WriteFailure::Conflict => {
                resolve_conflict(session, store, task, list, href, err.status).await
            }
            // Into a collection that exists, a 404 is a permission problem
            // (Nextcloud's answer for a read-only share), not a missing list.
            WriteFailure::Refused(code) => {
                refused(store, task, list, code).map(PushOutcome::Rejected)
            }
            WriteFailure::Transient => Err(err.into()),
        },
    }
}

/// The server said no for good. Undo the change, and if it never told us the
/// list's privileges, remember that the list is read-only.
fn refused(
    store: &Mutex<Store>,
    task: &Task,
    list: &List,
    code: u16,
) -> Result<Rejection, SyncFailure> {
    if !list.read_only {
        // A server that reports privileges has already set this flag from
        // them in discovery, so this only fills the gap for one that does not.
        let _ = lock(store).set_list_read_only(list.id, true);
    }
    undo(store, task, list.id, RejectReason::Refused(code))
}

fn rejected(
    store: &Mutex<Store>,
    task: &Task,
    list: &List,
    reason: RejectReason,
) -> Result<PushOutcome, SyncFailure> {
    undo(store, task, list.id, reason).map(PushOutcome::Rejected)
}

fn undo(
    store: &Mutex<Store>,
    task: &Task,
    list_id: i64,
    reason: RejectReason,
) -> Result<Rejection, SyncFailure> {
    let done = lock(store)
        .roll_back_task(task.id)
        .map_err(|err| err.to_string())?;
    // `None`: nothing was pending any more. Report what we know anyway.
    let (summary, change) = match done {
        Some(done) => (done.summary, done.change),
        None => (task.summary.clone(), crate::store::ChangeKind::Edited),
    };
    Ok(Rejection {
        list_id,
        summary,
        change,
        reason,
    })
}

/// One refetch. Edit versus a deleted resource is recreated with `If-None-Match`.
/// A remote edit versus a local delete keeps the server copy. No unconditional PUT.
/// A conflict that remains after one merge gives up the local change and keeps
/// the server copy, so the item cannot loop.
async fn resolve_conflict(
    session: &Session,
    store: &Mutex<Store>,
    task: &Task,
    list: &List,
    href: &str,
    trigger: Option<u16>,
) -> Result<PushOutcome, SyncFailure> {
    let collection = list.href.clone().unwrap_or_default();
    let remote = session
        .fetch_one(&collection, href)
        .await
        .map_err(SyncFailure::from)?;
    let task = fresh_task(store, task.id)?;
    match after_412(task.tombstone, remote.is_some()) {
        Conflict412::AlreadyGone => {
            lock(store)
                .remove_task(task.id)
                .map_err(|err| err.to_string())?;
            Ok(PushOutcome::Done)
        }
        Conflict412::AdoptRemote => {
            let remote = remote.ok_or_else(|| "missing remote body".to_string())?;
            adopt(store, task.list_id, &remote)?;
            Ok(match trigger {
                // The DELETE itself was refused although the item exists:
                // the delete did not happen, so say so.
                Some(code) if caldav::write_refused(code) => PushOutcome::Rejected(Rejection {
                    list_id: list.id,
                    summary: task.summary.clone(),
                    change: crate::store::ChangeKind::Deleted,
                    reason: RejectReason::Refused(code),
                }),
                _ => PushOutcome::Done,
            })
        }
        Conflict412::Recreate => {
            let body = task.raw_ics.clone();
            match session.put_new(href, &body).await {
                Ok(etag) => {
                    lock(store)
                        .mark_synced(task.id, href, &etag)
                        .map_err(|err| err.to_string())?;
                    Ok(PushOutcome::Done)
                }
                Err(err) => give_up(store, &task, list, err),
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
                Ok(etag) => {
                    lock(store)
                        .mark_synced(task.id, href, &etag)
                        .map_err(|err| err.to_string())?;
                    Ok(PushOutcome::Done)
                }
                Err(err) => {
                    debug_assert_eq!(RETRIES_AFTER_CONFLICT, 1);
                    give_up(store, &task, list, err)
                }
            }
        }
    }
}

/// A write after a refetch failed too. Refused: undo it. Still a conflict:
/// drop the local change and refetch next time. Anything else stays queued.
fn give_up(
    store: &Mutex<Store>,
    task: &Task,
    list: &List,
    err: DavFailure,
) -> Result<PushOutcome, SyncFailure> {
    match classify_write_failure(err.status) {
        WriteFailure::Refused(code) => refused(store, task, list, code).map(PushOutcome::Rejected),
        WriteFailure::Conflict => {
            let rejection = undo(store, task, list.id, RejectReason::Conflict)?;
            // The server copy is newer than the rows. List it again.
            lock(store)
                .reset_list_sync(list.id)
                .map_err(|err| err.to_string())?;
            Ok(PushOutcome::Rejected(rejection))
        }
        WriteFailure::Transient => Err(err.into()),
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
    /// The account was reached. Problems are in the report, per list.
    Finished { account_id: i64, report: SyncReport },
    /// The account could not be reached or listed at all.
    Failed {
        account_id: Option<i64>,
        failure: SyncFailure,
    },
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
                            account_id: None,
                            failure: SyncFailure::other(format!("sync runtime failed: {err}")),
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
                                    Ok(mut report) => {
                                        report.redact(&password);
                                        Event::Finished { account_id, report }
                                    }
                                    Err(mut failure) => {
                                        failure.detail = caldav::redact(&failure.detail, &password);
                                        Event::Failed {
                                            account_id: Some(account_id),
                                            failure,
                                        }
                                    }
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

    fn failure(status: Option<u16>) -> DavFailure {
        DavFailure {
            message: format!("http request returned {status:?}"),
            status,
            token_rejected: false,
            conflict: status == Some(412),
        }
    }

    /// A list on an account, with one task the server has and one it does not.
    fn shared_list() -> (Mutex<Store>, i64, Task, Task) {
        let store = Mutex::new(Store::open_memory().unwrap());
        let (list, synced, fresh) = {
            let db = lock(&store);
            let account = db
                .create_account(
                    AccountKind::Manual,
                    None,
                    Some("https://x"),
                    Some("k"),
                    None,
                )
                .unwrap();
            let list = db
                .upsert_remote_list(
                    account,
                    "/cal/juleliste_shared_by_martine/",
                    "Juleliste",
                    None,
                )
                .unwrap();
            let synced = db.create_task(list, "Kort", None, Some(0)).unwrap();
            db.mark_synced(
                synced.id,
                "/cal/juleliste_shared_by_martine/k.ics",
                "\"e1\"",
            )
            .unwrap();
            let fresh = db.create_task(list, "Gaver", None, Some(1)).unwrap();
            (list, db.task(synced.id).unwrap(), fresh)
        };
        (store, list, synced, fresh)
    }

    #[test]
    fn a_read_only_list_takes_back_queued_changes_without_a_request() {
        let (store, list, synced, fresh) = shared_list();
        lock(&store).set_summary(synced.id, "Kort og tape").unwrap();
        lock(&store).set_list_read_only(list, true).unwrap();
        let mut report = SyncReport::default();
        settle_read_only(&store, list, &mut report);
        assert_eq!(report.rejections.len(), 2);
        assert!(
            report
                .rejections
                .iter()
                .all(|rejection| rejection.reason == RejectReason::ReadOnly)
        );
        assert!(
            lock(&store).task(fresh.id).is_err(),
            "the added item is gone"
        );
        assert_eq!(lock(&store).task(synced.id).unwrap().summary, "Kort");
        assert!(
            lock(&store).dirty_tasks(1).unwrap().is_empty(),
            "queue is empty"
        );
    }

    #[test]
    fn a_writable_list_keeps_its_queue() {
        let (store, list, _, fresh) = shared_list();
        let mut report = SyncReport::default();
        settle_read_only(&store, list, &mut report);
        assert!(report.rejections.is_empty());
        assert!(lock(&store).task(fresh.id).unwrap().dirty);
    }

    #[test]
    fn a_404_on_put_undoes_the_item_and_marks_the_list_read_only() {
        // Nextcloud answers 404, not 403, to a PUT into a read-only share.
        for status in [403, 404, 405] {
            let (store, list, _, fresh) = shared_list();
            let list = lock(&store).list(list).unwrap();
            let outcome = give_up(&store, &fresh, &list, failure(Some(status)))
                .ok()
                .unwrap();
            let PushOutcome::Rejected(rejection) = outcome else {
                panic!("{status} must be a rejection");
            };
            assert_eq!(rejection.reason, RejectReason::Refused(status));
            assert_eq!(rejection.summary, "Gaver");
            assert_eq!(rejection.change, crate::store::ChangeKind::Added);
            assert!(
                lock(&store).task(fresh.id).is_err(),
                "{status}: item removed"
            );
            assert!(
                lock(&store).list(list.id).unwrap().read_only,
                "{status}: list is read-only now"
            );
            assert!(
                lock(&store)
                    .dirty_tasks(1)
                    .unwrap()
                    .iter()
                    .all(|t| t.id != fresh.id),
                "{status}: out of the queue"
            );
        }
    }

    #[test]
    fn a_refused_edit_goes_back_to_the_server_text() {
        let (store, list, synced, _) = shared_list();
        lock(&store).set_summary(synced.id, "Kort og tape").unwrap();
        let list = lock(&store).list(list).unwrap();
        let task = lock(&store).task(synced.id).unwrap();
        let outcome = give_up(&store, &task, &list, failure(Some(403)))
            .ok()
            .unwrap();
        let PushOutcome::Rejected(rejection) = outcome else {
            panic!("rejection expected");
        };
        assert_eq!(rejection.change, crate::store::ChangeKind::Edited);
        let back = lock(&store).task(synced.id).unwrap();
        assert_eq!(back.summary, "Kort");
        assert!(!back.dirty);
    }

    #[test]
    fn a_conflict_that_remains_gives_up_the_local_change_and_relists() {
        let (store, list, synced, _) = shared_list();
        lock(&store)
            .set_list_sync(list, Some("tok"), Some("ctag"))
            .unwrap();
        lock(&store).set_summary(synced.id, "Lokal").unwrap();
        let list = lock(&store).list(list).unwrap();
        let task = lock(&store).task(synced.id).unwrap();
        let outcome = give_up(&store, &task, &list, failure(Some(412)))
            .ok()
            .unwrap();
        let PushOutcome::Rejected(rejection) = outcome else {
            panic!("rejection expected");
        };
        assert_eq!(rejection.reason, RejectReason::Conflict);
        assert_eq!(lock(&store).task(synced.id).unwrap().summary, "Kort");
        assert!(lock(&store).list(list.id).unwrap().sync_token.is_none());
        assert!(
            !lock(&store).list(list.id).unwrap().read_only,
            "412 is not a permission error"
        );
    }

    #[test]
    fn a_server_error_keeps_the_item_queued_for_the_next_sync() {
        for status in [None, Some(500), Some(503), Some(401)] {
            let (store, list, _, fresh) = shared_list();
            let list = lock(&store).list(list).unwrap();
            let err = give_up(&store, &fresh, &list, failure(status))
                .err()
                .unwrap();
            assert!(!err.detail.is_empty());
            assert!(lock(&store).task(fresh.id).unwrap().dirty, "{status:?}");
            assert!(!lock(&store).list(list.id).unwrap().read_only, "{status:?}");
        }
    }

    /// The signed-in user has a task list shared read-only. The server's own
    /// answers decide the outcome, so this runs against a real Nextcloud (the
    /// CI job sets up the share) or any CalDAV server that reports privileges.
    #[tokio::test]
    #[ignore = "needs a server with a read-only share, see TIKK_IT_RO_* in ci.yml"]
    async fn read_only_share_is_detected_and_writes_are_taken_back() {
        let Ok(url) = std::env::var("TIKK_IT_URL") else {
            return;
        };
        let username = std::env::var("TIKK_IT_RO_USER").expect("TIKK_IT_RO_USER");
        let password = std::env::var("TIKK_IT_RO_PASSWORD").expect("TIKK_IT_RO_PASSWORD");
        let wanted = std::env::var("TIKK_IT_RO_LIST").expect("TIKK_IT_RO_LIST");
        let store = Mutex::new(Store::open_memory().unwrap());
        let account = lock(&store)
            .create_account(AccountKind::Manual, None, Some(&url), Some(&username), None)
            .unwrap();

        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("first sync");
        assert!(report.issues.is_empty(), "{report:?}");
        let shared = lock(&store)
            .lists()
            .unwrap()
            .into_iter()
            .find(|list| list.display_name.contains(&wanted))
            .unwrap_or_else(|| panic!("no list named like {wanted:?}"));
        assert!(shared.read_only, "the share must be seen as read-only");
        let own: Vec<_> = lock(&store)
            .lists()
            .unwrap()
            .into_iter()
            .filter(|list| list.id != shared.id && list.owned)
            .collect();
        assert!(
            own.iter().all(|list| !list.read_only),
            "the user's own lists stay writable: {own:?}"
        );

        // What the server really does with a write into the share.
        let session = Session::connect(&url, &username, &password).await.unwrap();
        let href = caldav::resource_href(shared.href.as_deref().unwrap(), "probe@tikk");
        let body = ics::new_todo("probe@tikk", "probe", &ics::stamp_now());
        let err = session
            .put_new(&href, &body)
            .await
            .expect_err("write must fail");
        assert!(err.refused(), "expected 403, 404 or 405, got {err:?}");

        // An item queued before Tikk knew (the old phone bug) is taken back,
        // once, and the next sync is clean.
        lock(&store)
            .create_task(shared.id, "Gaver", None, Some(99))
            .unwrap();
        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("second sync");
        assert!(report.issues.is_empty(), "{report:?}");
        assert_eq!(report.rejections.len(), 1, "{report:?}");
        assert_eq!(report.rejections[0].reason, RejectReason::ReadOnly);
        assert!(
            lock(&store)
                .tasks(shared.id)
                .unwrap()
                .iter()
                .all(|task| task.summary != "Gaver")
        );
        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("third sync");
        assert!(report.is_clean(), "{report:?}");

        // Clear the flag and queue again. Discovery learns it afresh from the
        // server's privilege set, so the item is taken back the same way.
        lock(&store).set_list_read_only(shared.id, false).unwrap();
        lock(&store)
            .create_task(shared.id, "Pynt", None, Some(100))
            .unwrap();
        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("fourth sync");
        assert!(report.issues.is_empty(), "{report:?}");
        assert_eq!(report.rejections.len(), 1, "{report:?}");
        assert!(lock(&store).list(shared.id).unwrap().read_only);
    }

    /// The owner creates a list on the account, shares it read-only and then
    /// read-write with a second user, and the second user sees the right
    /// privileges each time. Needs two users on a Nextcloud: TIKK_IT_USER owns,
    /// TIKK_IT_RO_USER is the sharee.
    #[tokio::test]
    #[ignore = "needs a Nextcloud with two users, see ci.yml"]
    async fn a_new_list_is_shared_read_only_then_read_write() {
        use super::super::share_ops::{Connection, grant, load, revoke, search};
        use super::super::sharing::{Access, PrincipalKind, principal_href};

        let Ok(url) = std::env::var("TIKK_IT_URL") else {
            return;
        };
        let owner = std::env::var("TIKK_IT_USER").expect("TIKK_IT_USER");
        let owner_pw = std::env::var("TIKK_IT_PASSWORD").expect("TIKK_IT_PASSWORD");
        let sharee = std::env::var("TIKK_IT_RO_USER").expect("TIKK_IT_RO_USER");
        let sharee_pw = std::env::var("TIKK_IT_RO_PASSWORD").expect("TIKK_IT_RO_PASSWORD");
        let name = format!("Delt {}", &uuid::Uuid::new_v4().to_string()[..8]);

        // 1. Create the list on the account. The sync makes the calendar.
        let mine = Mutex::new(Store::open_memory().unwrap());
        let account = lock(&mine)
            .create_account(AccountKind::Manual, None, Some(&url), Some(&owner), None)
            .unwrap();
        let list_id = lock(&mine).create_list(&name, Some(account)).unwrap();
        lock(&mine)
            .create_task(list_id, "Pakke inn gaver", None, Some(0))
            .unwrap();
        let report = sync_account(&mine, account, &url, &owner, &owner_pw)
            .await
            .expect("owner sync");
        assert!(report.is_clean(), "{report:?}");
        let list = lock(&mine).list(list_id).unwrap();
        let href = list
            .href
            .clone()
            .expect("the list was created on the server");
        assert!(list.owned && !list.read_only, "{list:?}");

        // The calendar is VTODO-only.
        let session = Session::connect(&url, &owner, &owner_pw).await.unwrap();
        let (_, found) = session.discover().await.unwrap();
        assert!(found.iter().any(|calendar| calendar.name == name));

        // 2. Nobody yet. The sharee search finds the second user.
        let connection = Connection {
            server_url: url.clone(),
            username: owner.clone(),
            password: owner_pw.clone(),
        };
        assert!(load(&connection, &href).await.unwrap().sharees.is_empty());
        let found = search(&connection, &href, &sharee).await.unwrap();
        let candidate = found
            .iter()
            .find(|candidate| candidate.kind == PrincipalKind::User && candidate.id == sharee)
            .unwrap_or_else(|| panic!("{sharee} not in {found:?}"));
        let principal = candidate.href();
        assert_eq!(principal, principal_href(PrincipalKind::User, &sharee));

        // 3. Read-only: the sharee sees the list, read-only and not owned.
        let invite = grant(&connection, &href, &principal, Access::Read)
            .await
            .unwrap();
        assert_eq!(invite.sharees.len(), 1, "{invite:?}");
        assert_eq!(invite.sharees[0].access, Access::Read);
        let theirs = Mutex::new(Store::open_memory().unwrap());
        let their_account = lock(&theirs)
            .create_account(AccountKind::Manual, None, Some(&url), Some(&sharee), None)
            .unwrap();
        let report = sync_account(&theirs, their_account, &url, &sharee, &sharee_pw)
            .await
            .expect("sharee sync");
        assert!(report.issues.is_empty(), "{report:?}");
        let seen = lock(&theirs)
            .lists()
            .unwrap()
            .into_iter()
            .find(|list| list.display_name.contains(&name))
            .expect("the sharee sees the list");
        assert!(seen.read_only && !seen.owned, "{seen:?}");
        assert_eq!(lock(&theirs).tasks(seen.id).unwrap().len(), 1);

        // 4. Read-write: the same share, changed. They may write now and still
        // do not own it.
        let invite = grant(&connection, &href, &principal, Access::ReadWrite)
            .await
            .unwrap();
        assert_eq!(invite.sharees.len(), 1, "{invite:?}");
        assert_eq!(invite.sharees[0].access, Access::ReadWrite);
        lock(&theirs)
            .create_task(seen.id, "Pynt til tredet", None, Some(1))
            .unwrap();
        let report = sync_account(&theirs, their_account, &url, &sharee, &sharee_pw)
            .await
            .expect("sharee sync after read-write");
        assert!(report.is_clean(), "{report:?}");
        let seen = lock(&theirs).list(seen.id).unwrap();
        assert!(!seen.read_only && !seen.owned, "{seen:?}");
        // The owner receives what the sharee wrote.
        let report = sync_account(&mine, account, &url, &owner, &owner_pw)
            .await
            .expect("owner sync after the sharee wrote");
        assert!(report.is_clean(), "{report:?}");
        assert!(
            lock(&mine)
                .tasks(list_id)
                .unwrap()
                .iter()
                .any(|task| task.summary == "Pynt til tredet")
        );

        // 5. Remove the share: the sharee loses the calendar.
        let invite = revoke(&connection, &href, &principal).await.unwrap();
        assert!(invite.sharees.is_empty(), "{invite:?}");
        let theirs_session = Session::connect(&url, &sharee, &sharee_pw).await.unwrap();
        let (_, left) = theirs_session.discover().await.unwrap();
        assert!(left.iter().all(|calendar| !calendar.name.contains(&name)));

        // 6. A group works the same way. The sharee is a member of it.
        let Ok(group) = std::env::var("TIKK_IT_GROUP") else {
            return;
        };
        let found = search(&connection, &href, &group).await.unwrap();
        let candidate = found
            .iter()
            .find(|candidate| candidate.kind == PrincipalKind::Group && candidate.id == group)
            .unwrap_or_else(|| panic!("group {group} not in {found:?}"));
        let principal = candidate.href();
        let invite = grant(&connection, &href, &principal, Access::Read)
            .await
            .unwrap();
        assert_eq!(invite.sharees.len(), 1, "{invite:?}");
        assert_eq!(invite.sharees[0].kind, PrincipalKind::Group);
        let (_, via_group) = theirs_session.discover().await.unwrap();
        let seen = via_group
            .iter()
            .find(|calendar| calendar.name.contains(&name))
            .expect("a group member sees the list");
        assert_eq!(seen.writable, Some(false), "{seen:?}");
        let invite = grant(&connection, &href, &principal, Access::ReadWrite)
            .await
            .unwrap();
        assert_eq!(invite.sharees[0].access, Access::ReadWrite);
        let (_, via_group) = theirs_session.discover().await.unwrap();
        let seen = via_group
            .iter()
            .find(|calendar| calendar.name.contains(&name))
            .expect("still visible");
        assert_eq!(seen.writable, Some(true), "{seen:?}");
        let invite = revoke(&connection, &href, &principal).await.unwrap();
        assert!(invite.sharees.is_empty(), "{invite:?}");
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

        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("first sync");
        assert!(report.is_clean(), "{report:?}");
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

        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("second sync");
        assert!(report.is_clean(), "{report:?}");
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
        let report = sync_account(&store, account, &url, &username, &password)
            .await
            .expect("conflict sync");
        assert!(report.is_clean(), "{report:?}");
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
