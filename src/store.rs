// SPDX-License-Identifier: GPL-3.0-or-later
//! Offline SQLite store. Passwords are never a column.
//! Schema changes go through `PRAGMA user_version`.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::ics;
use crate::view::ListView;

const SCHEMA_VERSION: i64 = 5;

/// Seconds between automatic syncs. Zero means manual.
pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 300;

const SYNC_INTERVAL_KEY: &str = "sync_interval_secs";
const LAST_LIST_KEY: &str = "last_list_id";
const LIST_VIEW_PREFIX: &str = "list_view_";

pub fn known_sync_interval(secs: u64) -> bool {
    matches!(secs, 0 | 60 | 300 | 900 | 1800 | 3600)
}

#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<ics::IcsError> for StoreError {
    fn from(value: ics::IcsError) -> Self {
        Self(value.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountKind {
    Goa,
    Manual,
}

impl AccountKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Goa => "goa",
            Self::Manual => "manual",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "goa" => Ok(Self::Goa),
            "manual" => Ok(Self::Manual),
            other => Err(StoreError(format!("unknown account kind {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub kind: AccountKind,
    pub goa_account_id: Option<String>,
    pub server_url: Option<String>,
    pub username: Option<String>,
    pub caldav_home: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub id: i64,
    pub account_id: Option<i64>,
    pub href: Option<String>,
    pub display_name: String,
    pub color: Option<String>,
    pub sync_token: Option<String>,
    pub ctag: Option<String>,
    pub deleted: bool,
    /// When set, completed tasks stay in a section at the bottom of the list.
    pub show_completed: bool,
    /// Last store layout used by Sort by store, if any.
    pub store_name: Option<String>,
    /// The server says this account may only read the list (a calendar shared
    /// read-only). Learned in discovery; never edited from the UI.
    pub read_only: bool,
    /// The list belongs to this account's user. A calendar shared with you is
    /// not owned, so it cannot be shared on. Local lists count as owned.
    pub owned: bool,
}

/// What a rolled-back local change was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Edited,
    Deleted,
}

/// One local change that was taken back instead of being pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RolledBack {
    pub list_id: i64,
    pub summary: String,
    pub change: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: i64,
    pub uid: String,
    pub list_id: i64,
    pub href: Option<String>,
    pub etag: Option<String>,
    pub raw_ics: String,
    pub base_ics: Option<String>,
    pub summary: String,
    pub status: Option<String>,
    pub completed: bool,
    pub parent_uid: Option<String>,
    pub sort_order: Option<i64>,
    pub created: Option<i64>,
    pub last_modified: Option<i64>,
    pub due: Option<String>,
    pub dirty: bool,
    pub tombstone: bool,
}

impl Task {
    /// The `CATEGORIES` tags in the stored calendar text. Read from the text
    /// each time, so there is no second copy to keep in step with the server.
    pub fn categories(&self) -> Vec<String> {
        ics::first_todo(&self.raw_ics)
            .map(|todo| todo.categories)
            .unwrap_or_default()
    }
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| StoreError(err.to_string()))?;
            }
        }
        let conn = Connection::open(path).map_err(db_err)?;
        let store = Self { conn };
        store.configure(true)?;
        store.migrate()?;
        Ok(store)
    }

    pub fn open_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory().map_err(db_err)?;
        let store = Self { conn };
        store.configure(false)?;
        store.migrate()?;
        Ok(store)
    }

    pub fn sync_interval_secs(&self) -> Result<u64, StoreError> {
        let Some(raw) = self.setting(SYNC_INTERVAL_KEY)? else {
            return Ok(DEFAULT_SYNC_INTERVAL_SECS);
        };
        Ok(raw
            .parse()
            .ok()
            .filter(|secs| known_sync_interval(*secs))
            .unwrap_or(DEFAULT_SYNC_INTERVAL_SECS))
    }

    pub fn set_sync_interval_secs(&self, secs: u64) -> Result<(), StoreError> {
        if !known_sync_interval(secs) {
            return Err(StoreError(format!("unsupported sync interval {secs}")));
        }
        self.set_setting(SYNC_INTERVAL_KEY, &secs.to_string())
    }

    /// The list that was open last, kept on this device only. It names a row
    /// of `lists` that still exists and is not deleted; anything else is `None`.
    pub fn last_list_id(&self) -> Result<Option<i64>, StoreError> {
        let Some(raw) = self.setting(LAST_LIST_KEY)? else {
            return Ok(None);
        };
        let Some(id) = raw.parse::<i64>().ok() else {
            return Ok(None);
        };
        Ok(self.lists()?.iter().any(|list| list.id == id).then_some(id))
    }

    pub fn set_last_list_id(&self, id: i64) -> Result<(), StoreError> {
        self.set_setting(LAST_LIST_KEY, &id.to_string())
    }

    /// How one list is shown, kept on this device only. `None` until the user
    /// picks something, so the caller can apply its own default.
    pub fn list_view(&self, list_id: i64) -> Result<Option<ListView>, StoreError> {
        let key = format!("{LIST_VIEW_PREFIX}{list_id}");
        Ok(self.setting(&key)?.and_then(|raw| ListView::decode(&raw)))
    }

    pub fn set_list_view(&self, list_id: i64, view: ListView) -> Result<(), StoreError> {
        self.set_setting(&format!("{LIST_VIEW_PREFIX}{list_id}"), &view.encode())
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, StoreError> {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(db_err)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StoreError> {
        if key.to_lowercase().contains("password") {
            return Err(StoreError("settings do not store passwords".to_string()));
        }
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn user_version(&self) -> Result<i64, StoreError> {
        self.conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(db_err)
    }

    pub fn create_account(
        &self,
        kind: AccountKind,
        goa_account_id: Option<&str>,
        server_url: Option<&str>,
        username: Option<&str>,
        caldav_home: Option<&str>,
    ) -> Result<i64, StoreError> {
        self.conn
            .execute(
                "INSERT INTO accounts (kind, goa_account_id, server_url, username, caldav_home)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    kind.as_str(),
                    goa_account_id,
                    server_url,
                    username,
                    caldav_home
                ],
            )
            .map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn accounts(&self) -> Result<Vec<Account>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, kind, goa_account_id, server_url, username, caldav_home
                 FROM accounts ORDER BY id",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_account)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn account(&self, id: i64) -> Result<Account, StoreError> {
        self.conn
            .query_row(
                "SELECT id, kind, goa_account_id, server_url, username, caldav_home
                 FROM accounts WHERE id = ?1",
                [id],
                map_account,
            )
            .map_err(db_err)
    }

    pub fn set_caldav_home(&self, id: i64, home: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE accounts SET caldav_home = ?1 WHERE id = ?2",
                params![home, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_account(&self, id: i64) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM tasks WHERE list_id IN (SELECT id FROM lists WHERE account_id = ?1)",
            [id],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM lists WHERE account_id = ?1", [id])
            .map_err(db_err)?;
        tx.execute("DELETE FROM accounts WHERE id = ?1", [id])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn create_list(&self, name: &str, account_id: Option<i64>) -> Result<i64, StoreError> {
        self.conn
            .execute(
                "INSERT INTO lists (account_id, href, display_name, color, sync_token, ctag, deleted)
                 VALUES (?1, NULL, ?2, NULL, NULL, NULL, 0)",
                params![account_id, name],
            )
            .map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_list(&self, id: i64, name: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET display_name = ?1 WHERE id = ?2",
                params![name, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// A list that already has a server href is hidden (`deleted = 1`) so sync
    /// does not recreate it. The server collection is left in place.
    /// A local-only list is removed.
    pub fn delete_list(&self, id: i64) -> Result<(), StoreError> {
        let list = self.list(id)?;
        // A row id can be reused, so a deleted list must not keep its view.
        self.conn
            .execute(
                "DELETE FROM settings WHERE key = ?1",
                [format!("{LIST_VIEW_PREFIX}{id}")],
            )
            .map_err(db_err)?;
        // Same for the remembered list.
        if self.setting(LAST_LIST_KEY)?.as_deref() == Some(id.to_string().as_str()) {
            self.conn
                .execute("DELETE FROM settings WHERE key = ?1", [LAST_LIST_KEY])
                .map_err(db_err)?;
        }
        if list.href.is_some() {
            self.conn
                .execute("UPDATE lists SET deleted = 1 WHERE id = ?1", [id])
                .map_err(db_err)?;
        } else {
            self.conn
                .execute("DELETE FROM tasks WHERE list_id = ?1", [id])
                .map_err(db_err)?;
            self.conn
                .execute("DELETE FROM lists WHERE id = ?1", [id])
                .map_err(db_err)?;
        }
        Ok(())
    }

    pub fn list(&self, id: i64) -> Result<List, StoreError> {
        self.conn
            .query_row(
                &format!("SELECT {LIST_COLS} FROM lists WHERE id = ?1"),
                [id],
                map_list,
            )
            .map_err(db_err)
    }

    pub fn lists(&self) -> Result<Vec<List>, StoreError> {
        self.lists_filtered(false)
    }

    pub fn lists_including_deleted(&self) -> Result<Vec<List>, StoreError> {
        self.lists_filtered(true)
    }

    pub fn upsert_remote_list(
        &self,
        account_id: i64,
        href: &str,
        name: &str,
        color: Option<&str>,
    ) -> Result<i64, StoreError> {
        if let Some(existing) = self
            .conn
            .query_row(
                "SELECT id FROM lists WHERE account_id = ?1 AND href = ?2",
                params![account_id, href],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(db_err)?
        {
            // Leave `deleted` alone. A list the user hid must not come back
            // because the server still has that calendar.
            self.conn
                .execute(
                    "UPDATE lists SET display_name = ?1, color = ?2 WHERE id = ?3",
                    params![name, color, existing],
                )
                .map_err(db_err)?;
            return Ok(existing);
        }
        self.conn
            .execute(
                "INSERT INTO lists (account_id, href, display_name, color, sync_token, ctag, deleted)
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, 0)",
                params![account_id, href, name, color],
            )
            .map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn set_list_href(&self, id: i64, href: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET href = ?1 WHERE id = ?2",
                params![href, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_list_sync(
        &self,
        id: i64,
        sync_token: Option<&str>,
        ctag: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET sync_token = ?1, ctag = ?2 WHERE id = ?3",
                params![sync_token, ctag, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_list_read_only(&self, id: i64, read_only: bool) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET read_only = ?1 WHERE id = ?2",
                params![i64::from(read_only), id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_list_owned(&self, id: i64, owned: bool) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET owned = ?1 WHERE id = ?2",
                params![i64::from(owned), id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Forget the sync token, so the next sync lists the whole collection.
    pub fn reset_list_sync(&self, id: i64) -> Result<(), StoreError> {
        self.set_list_sync(id, None, None)
    }

    pub fn set_show_completed(&self, id: i64, show: bool) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET show_completed = ?1 WHERE id = ?2",
                params![i64::from(show), id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_store_name(&self, id: i64, name: Option<&str>) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE lists SET store_name = ?1 WHERE id = ?2",
                params![name, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Point a local list at an account so the next sync creates the calendar
    /// and uploads its tasks. A list that already has a server href is refused.
    pub fn attach_account(&self, list_id: i64, account_id: i64) -> Result<(), StoreError> {
        let list = self.list(list_id)?;
        if list.href.is_some() {
            return Err(StoreError("this list is already on a server".to_string()));
        }
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "UPDATE lists SET account_id = ?1 WHERE id = ?2",
            params![account_id, list_id],
        )
        .map_err(db_err)?;
        tx.execute(
            "UPDATE tasks SET dirty = 1 WHERE list_id = ?1 AND tombstone = 0",
            [list_id],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Reorder open top-level tasks by a store layout and remember that store.
    /// Subtasks stay under their parent. Returns how many tasks were rewritten.
    pub fn sort_list_by_store(&self, list_id: i64, store_name: &str) -> Result<usize, StoreError> {
        let layout = self
            .layout_by_name(store_name)?
            .ok_or_else(|| StoreError(format!("no store named {store_name}")))?;
        let tasks = self.tasks(list_id)?;
        let learned = self.learned_categories()?;
        let open: Vec<crate::model::FlatTask> = tasks
            .iter()
            .filter(|task| !task_is_closed(task))
            .map(|task| crate::model::FlatTask {
                id: task.id,
                uid: task.uid.clone(),
                parent_uid: task.parent_uid.clone(),
                sort_order: task.sort_order,
                created_unix: task.created,
                dtstamp_unix: None,
                summary: task.summary.clone(),
                completed: false,
            })
            .collect();
        let tree = crate::model::build_tree(&open);
        let inputs: Vec<crate::stores::SortInput> = tree
            .iter()
            .filter_map(|node| {
                let task = tasks.iter().find(|task| task.id == node.id)?;
                Some(crate::stores::SortInput {
                    id: task.id,
                    summary: task.summary.clone(),
                    sort_order: task.sort_order,
                })
            })
            .collect();
        let changes = crate::stores::plan_store_sort(&inputs, &layout, &learned);
        for (id, order) in &changes {
            self.set_sort_order(*id, *order)?;
        }
        self.set_store_name(list_id, Some(layout.name.as_str()))?;
        Ok(changes.len())
    }

    pub fn open_count(&self, list_id: i64) -> Result<i64, StoreError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM tasks
                 WHERE list_id = ?1 AND tombstone = 0 AND completed = 0
                 AND (status IS NULL OR UPPER(status) != 'CANCELLED')",
                [list_id],
                |row| row.get(0),
            )
            .map_err(db_err)
    }

    pub fn layouts(&self) -> Result<Vec<crate::stores::StoreLayout>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, name FROM store_layouts ORDER BY builtin DESC, name COLLATE NOCASE",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        let mut layouts = Vec::with_capacity(rows.len());
        for (id, name) in rows {
            layouts.push(self.layout_by_id(id, name)?);
        }
        Ok(layouts)
    }

    pub fn layout_by_name(
        &self,
        name: &str,
    ) -> Result<Option<crate::stores::StoreLayout>, StoreError> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM store_layouts WHERE name = ?1 COLLATE NOCASE",
                [name],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_err)?;
        match found {
            Some(id) => {
                let stored = self
                    .conn
                    .query_row(
                        "SELECT name FROM store_layouts WHERE id = ?1",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .map_err(db_err)?;
                Ok(Some(self.layout_by_id(id, stored)?))
            }
            None => Ok(None),
        }
    }

    pub fn learn_category(&self, item_name: &str, slug: &str) -> Result<(), StoreError> {
        let key = crate::stores::match_key(item_name);
        if key.is_empty() {
            return Ok(());
        }
        self.conn
            .execute(
                "INSERT INTO learned_categories (name_key, category_slug) VALUES (?1, ?2)
                 ON CONFLICT(name_key) DO UPDATE SET category_slug = excluded.category_slug",
                params![key, slug],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn learned_categories(
        &self,
    ) -> Result<std::collections::HashMap<String, String>, StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT name_key, category_slug FROM learned_categories")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(db_err)?
            .collect::<Result<std::collections::HashMap<_, _>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn create_layout(&self, name: &str) -> Result<(), StoreError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(StoreError("the store needs a name".into()));
        }
        self.conn
            .execute(
                "INSERT INTO store_layouts (name, builtin) VALUES (?1, 0)",
                [trimmed],
            )
            .map_err(db_err)?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .execute(
                "INSERT INTO store_categories (layout_id, slug, name, position) VALUES (?1, 'other', 'Annet', 0)",
                [id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn rename_layout(&self, name: &str, new_name: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE store_layouts SET name = ?1 WHERE name = ?2 COLLATE NOCASE",
                params![new_name.trim(), name],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_layout(&self, name: &str) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM store_categories WHERE layout_id IN
             (SELECT id FROM store_layouts WHERE name = ?1 COLLATE NOCASE)",
            [name],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM store_layouts WHERE name = ?1 COLLATE NOCASE",
            [name],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn add_aisle(&self, layout_name: &str, aisle_name: &str) -> Result<(), StoreError> {
        let trimmed = aisle_name.trim();
        if trimmed.is_empty() {
            return Err(StoreError("the aisle needs a name".into()));
        }
        let id = self.layout_id(layout_name)?;
        let position: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM store_categories WHERE layout_id = ?1",
                [id],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        let slug = format!("custom-{}", uuid::Uuid::new_v4());
        self.conn
            .execute(
                "INSERT INTO store_categories (layout_id, slug, name, position) VALUES (?1, ?2, ?3, ?4)",
                params![id, slug, trimmed, position],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn rename_aisle(
        &self,
        layout_name: &str,
        slug: &str,
        aisle_name: &str,
    ) -> Result<(), StoreError> {
        let id = self.layout_id(layout_name)?;
        self.conn
            .execute(
                "UPDATE store_categories SET name = ?1 WHERE layout_id = ?2 AND slug = ?3",
                params![aisle_name.trim(), id, slug],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn remove_aisle(&self, layout_name: &str, slug: &str) -> Result<(), StoreError> {
        let id = self.layout_id(layout_name)?;
        self.conn
            .execute(
                "DELETE FROM store_categories WHERE layout_id = ?1 AND slug = ?2",
                params![id, slug],
            )
            .map_err(db_err)?;
        self.repack_aisles(id)
    }

    /// `slugs` is the desired order. Missing slugs stay at the end.
    pub fn reorder_aisles(&self, layout_name: &str, slugs: &[String]) -> Result<(), StoreError> {
        let id = self.layout_id(layout_name)?;
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        for (index, slug) in slugs.iter().enumerate() {
            tx.execute(
                "UPDATE store_categories SET position = ?1 WHERE layout_id = ?2 AND slug = ?3",
                params![index as i64, id, slug],
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn restore_builtin_layouts(&self) -> Result<(), StoreError> {
        let tx = self.conn.unchecked_transaction().map_err(db_err)?;
        tx.execute(
            "DELETE FROM store_categories WHERE layout_id IN (SELECT id FROM store_layouts WHERE builtin = 1)",
            [],
        )
        .map_err(db_err)?;
        tx.execute("DELETE FROM store_layouts WHERE builtin = 1", [])
            .map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        self.seed_builtin_layouts()
    }

    pub fn create_task(
        &self,
        list_id: i64,
        summary: &str,
        parent_uid: Option<&str>,
        sort_order: Option<i64>,
    ) -> Result<Task, StoreError> {
        let uid = format!("{}@tikk", uuid::Uuid::new_v4());
        let now = ics::stamp_now();
        let mut raw = ics::new_todo(&uid, summary, &now);
        if parent_uid.is_some() {
            raw = ics::set_parent(&raw, parent_uid, &now)?;
        }
        if let Some(order) = sort_order {
            raw = ics::set_sort_order(&raw, order, &now)?;
        }
        let id = self.insert_raw(NewTask {
            list_id,
            href: None,
            etag: None,
            raw: &raw,
            base: None,
            dirty: true,
            tombstone: false,
        })?;
        self.task(id)
    }

    pub fn task(&self, id: i64) -> Result<Task, StoreError> {
        self.conn
            .query_row(
                &format!("SELECT {TASK_COLS} FROM tasks WHERE id = ?1"),
                [id],
                map_task,
            )
            .map_err(db_err)
    }

    pub fn task_by_uid(&self, list_id: i64, uid: &str) -> Result<Option<Task>, StoreError> {
        self.conn
            .query_row(
                &format!("SELECT {TASK_COLS} FROM tasks WHERE list_id = ?1 AND uid = ?2"),
                params![list_id, uid],
                map_task,
            )
            .optional()
            .map_err(db_err)
    }

    pub fn tasks(&self, list_id: i64) -> Result<Vec<Task>, StoreError> {
        self.tasks_where(list_id, false)
    }

    pub fn tasks_including_tombstones(&self, list_id: i64) -> Result<Vec<Task>, StoreError> {
        self.tasks_where(list_id, true)
    }

    pub fn dirty_tasks(&self, account_id: i64) -> Result<Vec<Task>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM tasks
                 JOIN lists ON lists.id = tasks.list_id
                 WHERE lists.account_id = ?1 AND lists.deleted = 0 AND tasks.dirty = 1
                 ORDER BY tasks.id"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([account_id], map_task)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    #[cfg(test)]
    pub(crate) fn dirty_tasks_all(&self) -> Result<Vec<Task>, StoreError> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {TASK_COLS} FROM tasks WHERE tasks.dirty = 1 ORDER BY tasks.id"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], map_task)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn set_summary(&self, id: i64, summary: &str) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_summary(&task.raw_ics, summary, &ics::stamp_now())?;
        self.set_dirty_raw(id, &raw)
    }

    /// Tags written as `CATEGORIES`, so Nextcloud Tasks shows them. An empty
    /// slice removes the property.
    pub fn set_categories(&self, id: i64, tags: &[String]) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_categories(&task.raw_ics, tags, &ics::stamp_now())?;
        self.set_dirty_raw(id, &raw)
    }

    pub fn set_completed(&self, id: i64, completed: bool) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let now = ics::stamp_now();
        let raw = if completed {
            ics::complete(&task.raw_ics, &now)?
        } else {
            ics::uncomplete(&task.raw_ics, &now)?
        };
        self.set_dirty_raw(id, &raw)
    }

    pub fn set_parent(&self, id: i64, parent_uid: Option<&str>) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_parent(&task.raw_ics, parent_uid, &ics::stamp_now())?;
        self.set_dirty_raw(id, &raw)
    }

    pub fn set_sort_order(&self, id: i64, order: i64) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_sort_order(&task.raw_ics, order, &ics::stamp_now())?;
        self.set_dirty_raw(id, &raw)
    }

    pub fn set_due_date(&self, id: i64, yyyymmdd: &str) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_due_date(&task.raw_ics, yyyymmdd, &ics::stamp_now())?;
        self.set_dirty_raw(id, &raw)
    }

    pub fn set_dirty_raw(&self, id: i64, raw: &str) -> Result<(), StoreError> {
        let cols = columns(raw)?;
        self.conn
            .execute(
                "UPDATE tasks SET raw_ics = ?1, summary = ?2, status = ?3, completed = ?4,
                 parent_uid = ?5, sort_order = ?6, created = ?7, last_modified = ?8, due = ?9,
                 dirty = 1
                 WHERE id = ?10",
                params![
                    raw,
                    cols.summary,
                    cols.status,
                    cols.completed,
                    cols.parent_uid,
                    cols.sort_order,
                    cols.created,
                    cols.last_modified,
                    cols.due,
                    id
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn tombstone(&self, id: i64) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE tasks SET tombstone = 1, dirty = 1 WHERE id = ?1",
                [id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn remove_task(&self, id: i64) -> Result<(), StoreError> {
        self.conn
            .execute("DELETE FROM tasks WHERE id = ?1", [id])
            .map_err(db_err)?;
        Ok(())
    }

    pub fn mark_synced(&self, id: i64, href: &str, etag: &str) -> Result<(), StoreError> {
        self.conn
            .execute(
                "UPDATE tasks SET href = ?1, etag = ?2, base_ics = raw_ics, dirty = 0, tombstone = 0
                 WHERE id = ?3",
                params![href, etag, id],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Take back one local change that the server refused, and drop it from
    /// the push queue.
    ///
    /// - A task the server never had is removed.
    /// - A deleted task comes back, as the server still has it.
    /// - An edited task returns to the text of the last sync (`base_ics`).
    ///
    /// Returns what the change was, or `None` when the task has nothing pending.
    pub fn roll_back_task(&self, id: i64) -> Result<Option<RolledBack>, StoreError> {
        let task = self.task(id)?;
        if !task.dirty && !task.tombstone {
            return Ok(None);
        }
        let summary = task.summary.clone();
        let list_id = task.list_id;
        let on_server = task.etag.is_some() && task.href.is_some();
        let change = if !on_server {
            self.remove_task(id)?;
            ChangeKind::Added
        } else {
            let change = if task.tombstone {
                ChangeKind::Deleted
            } else {
                ChangeKind::Edited
            };
            match task.base_ics.as_deref() {
                Some(base) => self.restore_clean(id, base)?,
                None => {
                    // No copy of the server text to go back to. Drop the row
                    // and make the next sync list the collection again.
                    self.remove_task(id)?;
                    self.reset_list_sync(list_id)?;
                }
            }
            change
        };
        Ok(Some(RolledBack {
            list_id,
            summary,
            change,
        }))
    }

    /// Roll back every pending change in a list. Used for a list the server
    /// will not let us write, which also recovers changes queued before Tikk
    /// knew that.
    pub fn roll_back_list(&self, list_id: i64) -> Result<Vec<RolledBack>, StoreError> {
        let pending: Vec<i64> = self
            .tasks_including_tombstones(list_id)?
            .into_iter()
            .filter(|task| task.dirty || task.tombstone)
            .map(|task| task.id)
            .collect();
        let mut out = Vec::new();
        for id in pending {
            if let Some(done) = self.roll_back_task(id)? {
                out.push(done);
            }
        }
        Ok(out)
    }

    /// Put `raw` back as the clean text of a task that stays on the server.
    fn restore_clean(&self, id: i64, raw: &str) -> Result<(), StoreError> {
        let cols = columns(raw)?;
        self.conn
            .execute(
                "UPDATE tasks SET raw_ics = ?1, base_ics = ?1, summary = ?2, status = ?3,
                 completed = ?4, parent_uid = ?5, sort_order = ?6, created = ?7,
                 last_modified = ?8, due = ?9, dirty = 0, tombstone = 0
                 WHERE id = ?10",
                params![
                    raw,
                    cols.summary,
                    cols.status,
                    cols.completed,
                    cols.parent_uid,
                    cols.sort_order,
                    cols.created,
                    cols.last_modified,
                    cols.due,
                    id
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Store a server copy over a clean row, or insert it. Caller must not use
    /// this to clobber a dirty local edit; merge first.
    pub fn apply_remote(
        &self,
        list_id: i64,
        href: &str,
        etag: &str,
        raw: &str,
    ) -> Result<i64, StoreError> {
        let cols = columns(raw)?;
        if let Some(existing) = self.task_by_uid(list_id, &cols.uid)? {
            self.conn
                .execute(
                    "UPDATE tasks SET href = ?1, etag = ?2, raw_ics = ?3, base_ics = ?3,
                     summary = ?4, status = ?5, completed = ?6, parent_uid = ?7, sort_order = ?8,
                     created = ?9, last_modified = ?10, due = ?11, dirty = 0, tombstone = 0
                     WHERE id = ?12",
                    params![
                        href,
                        etag,
                        raw,
                        cols.summary,
                        cols.status,
                        cols.completed,
                        cols.parent_uid,
                        cols.sort_order,
                        cols.created,
                        cols.last_modified,
                        cols.due,
                        existing.id
                    ],
                )
                .map_err(db_err)?;
            return Ok(existing.id);
        }
        self.insert_raw(NewTask {
            list_id,
            href: Some(href),
            etag: Some(etag),
            raw,
            base: Some(raw),
            dirty: false,
            tombstone: false,
        })
    }

    fn insert_raw(&self, task: NewTask<'_>) -> Result<i64, StoreError> {
        let NewTask {
            list_id,
            href,
            etag,
            raw,
            base,
            dirty,
            tombstone,
        } = task;
        let cols = columns(raw)?;
        self.conn
            .execute(
                "INSERT INTO tasks (
                    uid, list_id, href, etag, raw_ics, base_ics, summary, status, completed,
                    parent_uid, sort_order, created, last_modified, due, dirty, tombstone
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                params![
                    cols.uid,
                    list_id,
                    href,
                    etag,
                    raw,
                    base,
                    cols.summary,
                    cols.status,
                    cols.completed,
                    cols.parent_uid,
                    cols.sort_order,
                    cols.created,
                    cols.last_modified,
                    cols.due,
                    i64::from(dirty),
                    i64::from(tombstone)
                ],
            )
            .map_err(db_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    fn tasks_where(&self, list_id: i64, include_tombstones: bool) -> Result<Vec<Task>, StoreError> {
        let sql = if include_tombstones {
            format!("SELECT {TASK_COLS} FROM tasks WHERE list_id = ?1 ORDER BY id")
        } else {
            format!(
                "SELECT {TASK_COLS} FROM tasks WHERE list_id = ?1 AND tombstone = 0 ORDER BY id"
            )
        };
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map([list_id], map_task)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    fn lists_filtered(&self, include_deleted: bool) -> Result<Vec<List>, StoreError> {
        let sql = if include_deleted {
            format!("SELECT {LIST_COLS} FROM lists ORDER BY id")
        } else {
            format!("SELECT {LIST_COLS} FROM lists WHERE deleted = 0 ORDER BY id")
        };
        let mut stmt = self.conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map([], map_list)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    fn configure(&self, wal: bool) -> Result<(), StoreError> {
        self.conn
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(db_err)?;
        if wal {
            self.conn
                .pragma_update(None, "journal_mode", "WAL")
                .map_err(db_err)?;
        }
        Ok(())
    }

    fn migrate(&self) -> Result<(), StoreError> {
        let version = self.user_version()?;
        if version > SCHEMA_VERSION {
            return Err(StoreError(format!(
                "database version {version} is newer than this Tikk"
            )));
        }
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        if version == 0 {
            self.conn
                .execute_batch(
                    "CREATE TABLE accounts (
                        id INTEGER PRIMARY KEY,
                        kind TEXT NOT NULL,
                        goa_account_id TEXT,
                        server_url TEXT,
                        username TEXT,
                        caldav_home TEXT
                     );
                     CREATE TABLE lists (
                        id INTEGER PRIMARY KEY,
                        account_id INTEGER REFERENCES accounts(id),
                        href TEXT,
                        display_name TEXT NOT NULL,
                        color TEXT,
                        sync_token TEXT,
                        ctag TEXT,
                        deleted INTEGER NOT NULL DEFAULT 0
                     );
                     CREATE TABLE tasks (
                        id INTEGER PRIMARY KEY,
                        uid TEXT NOT NULL,
                        list_id INTEGER NOT NULL REFERENCES lists(id),
                        href TEXT,
                        etag TEXT,
                        raw_ics TEXT NOT NULL,
                        base_ics TEXT,
                        summary TEXT,
                        status TEXT,
                        completed INTEGER NOT NULL DEFAULT 0,
                        parent_uid TEXT,
                        sort_order INTEGER,
                        created INTEGER,
                        last_modified INTEGER,
                        due TEXT,
                        dirty INTEGER NOT NULL DEFAULT 0,
                        tombstone INTEGER NOT NULL DEFAULT 0,
                        UNIQUE (list_id, uid)
                     );
                     PRAGMA user_version = 1;",
                )
                .map_err(db_err)?;
        }
        if self.user_version()? < 2 {
            self.conn
                .execute_batch(
                    "ALTER TABLE lists ADD COLUMN show_completed INTEGER NOT NULL DEFAULT 0;
                     ALTER TABLE lists ADD COLUMN store_name TEXT;
                     CREATE TABLE store_layouts (
                        id INTEGER PRIMARY KEY,
                        name TEXT NOT NULL UNIQUE,
                        builtin INTEGER NOT NULL DEFAULT 0
                     );
                     CREATE TABLE store_categories (
                        id INTEGER PRIMARY KEY,
                        layout_id INTEGER NOT NULL REFERENCES store_layouts(id) ON DELETE CASCADE,
                        slug TEXT NOT NULL,
                        name TEXT NOT NULL,
                        position INTEGER NOT NULL
                     );
                     CREATE TABLE learned_categories (
                        name_key TEXT PRIMARY KEY,
                        category_slug TEXT NOT NULL
                     );
                     UPDATE tasks SET completed = 1
                     WHERE UPPER(status) = 'CANCELLED' AND completed = 0;
                     PRAGMA user_version = 2;",
                )
                .map_err(db_err)?;
            self.seed_builtin_layouts()?;
        }
        if self.user_version()? < 3 {
            self.conn
                .execute_batch(
                    "CREATE TABLE settings (
                        key TEXT PRIMARY KEY,
                        value TEXT NOT NULL
                     );
                     PRAGMA user_version = 3;",
                )
                .map_err(db_err)?;
        }
        if self.user_version()? < 4 {
            // A list the server lets us read but not write. Existing rows stay
            // writable until discovery says otherwise.
            self.conn
                .execute_batch(
                    "ALTER TABLE lists ADD COLUMN read_only INTEGER NOT NULL DEFAULT 0;
                     PRAGMA user_version = 4;",
                )
                .map_err(db_err)?;
        }
        if self.user_version()? < 5 {
            // Who owns the list. Lists that were already there are the user's
            // own until discovery says a calendar was shared with them.
            self.conn
                .execute_batch(
                    "ALTER TABLE lists ADD COLUMN owned INTEGER NOT NULL DEFAULT 1;
                     PRAGMA user_version = 5;",
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    fn layout_id(&self, name: &str) -> Result<i64, StoreError> {
        self.conn
            .query_row(
                "SELECT id FROM store_layouts WHERE name = ?1 COLLATE NOCASE",
                [name],
                |row| row.get(0),
            )
            .map_err(db_err)
    }

    fn layout_by_id(
        &self,
        id: i64,
        name: String,
    ) -> Result<crate::stores::StoreLayout, StoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT slug, name FROM store_categories WHERE layout_id = ?1 ORDER BY position, id",
            )
            .map_err(db_err)?;
        let categories = stmt
            .query_map([id], |row| {
                Ok(crate::stores::Aisle {
                    slug: row.get(0)?,
                    name: row.get(1)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(crate::stores::StoreLayout { name, categories })
    }

    fn repack_aisles(&self, layout_id: i64) -> Result<(), StoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM store_categories WHERE layout_id = ?1 ORDER BY position, id")
            .map_err(db_err)?;
        let ids = stmt
            .query_map([layout_id], |row| row.get::<_, i64>(0))
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        for (index, id) in ids.iter().enumerate() {
            self.conn
                .execute(
                    "UPDATE store_categories SET position = ?1 WHERE id = ?2",
                    params![index as i64, id],
                )
                .map_err(db_err)?;
        }
        Ok(())
    }

    fn seed_builtin_layouts(&self) -> Result<(), StoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM store_layouts WHERE builtin = 1",
                [],
                |row| row.get(0),
            )
            .map_err(db_err)?;
        if count > 0 {
            return Ok(());
        }
        for layout in crate::stores::builtin_layouts() {
            self.conn
                .execute(
                    "INSERT INTO store_layouts (name, builtin) VALUES (?1, 1)",
                    [layout.name.as_str()],
                )
                .map_err(db_err)?;
            let id = self.conn.last_insert_rowid();
            for (position, aisle) in layout.categories.iter().enumerate() {
                self.conn
                    .execute(
                        "INSERT INTO store_categories (layout_id, slug, name, position)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![id, aisle.slug, aisle.name, position as i64],
                    )
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }
}

const LIST_COLS: &str = "id, account_id, href, display_name, color, sync_token, ctag, deleted, show_completed, store_name, read_only, owned";

const TASK_COLS: &str = "tasks.id, tasks.uid, tasks.list_id, tasks.href, tasks.etag, tasks.raw_ics,
    tasks.base_ics, tasks.summary, tasks.status, tasks.completed, tasks.parent_uid, tasks.sort_order,
    tasks.created, tasks.last_modified, tasks.due, tasks.dirty, tasks.tombstone";

struct NewTask<'a> {
    list_id: i64,
    href: Option<&'a str>,
    etag: Option<&'a str>,
    raw: &'a str,
    base: Option<&'a str>,
    dirty: bool,
    tombstone: bool,
}

struct Columns {
    uid: String,
    summary: String,
    status: Option<String>,
    completed: i64,
    parent_uid: Option<String>,
    sort_order: Option<i64>,
    created: Option<i64>,
    last_modified: Option<i64>,
    due: Option<String>,
}

fn task_is_closed(task: &Task) -> bool {
    task.completed
        || task
            .status
            .as_deref()
            .is_some_and(|status| status.eq_ignore_ascii_case("CANCELLED"))
}

fn columns(raw: &str) -> Result<Columns, StoreError> {
    let todo = ics::first_todo(raw)?;
    Ok(Columns {
        uid: todo.uid,
        summary: todo.summary,
        status: if todo.status.is_empty() {
            None
        } else {
            Some(todo.status)
        },
        completed: i64::from(todo.completed),
        parent_uid: todo.parent_uid,
        sort_order: todo.sort_order,
        created: todo.created_unix,
        last_modified: todo.last_modified_unix,
        due: todo.due,
    })
}

fn map_account(row: &rusqlite::Row<'_>) -> rusqlite::Result<Account> {
    let kind: String = row.get(1)?;
    Ok(Account {
        id: row.get(0)?,
        kind: AccountKind::parse(&kind).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(err))
        })?,
        goa_account_id: row.get(2)?,
        server_url: row.get(3)?,
        username: row.get(4)?,
        caldav_home: row.get(5)?,
    })
}

fn map_list(row: &rusqlite::Row<'_>) -> rusqlite::Result<List> {
    let deleted: i64 = row.get(7)?;
    let show_completed: i64 = row.get(8)?;
    let read_only: i64 = row.get(10)?;
    let owned: i64 = row.get(11)?;
    Ok(List {
        id: row.get(0)?,
        account_id: row.get(1)?,
        href: row.get(2)?,
        display_name: row.get(3)?,
        color: row.get(4)?,
        sync_token: row.get(5)?,
        ctag: row.get(6)?,
        deleted: deleted != 0,
        show_completed: show_completed != 0,
        store_name: row.get(9)?,
        read_only: read_only != 0,
        owned: owned != 0,
    })
}

fn map_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<Task> {
    let completed: i64 = row.get(9)?;
    let dirty: i64 = row.get(15)?;
    let tombstone: i64 = row.get(16)?;
    Ok(Task {
        id: row.get(0)?,
        uid: row.get(1)?,
        list_id: row.get(2)?,
        href: row.get(3)?,
        etag: row.get(4)?,
        raw_ics: row.get(5)?,
        base_ics: row.get(6)?,
        summary: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
        status: row.get(8)?,
        completed: completed != 0,
        parent_uid: row.get(10)?,
        sort_order: row.get(11)?,
        created: row.get(12)?,
        last_modified: row.get(13)?,
        due: row.get(14)?,
        dirty: dirty != 0,
        tombstone: tombstone != 0,
    })
}

fn db_err(err: rusqlite::Error) -> StoreError {
    StoreError(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column_names(store: &Store, table: &str) -> Vec<String> {
        let mut stmt = store
            .conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    #[test]
    fn schema_has_no_password_and_is_versioned() {
        let store = Store::open_memory().unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(
            store.sync_interval_secs().unwrap(),
            DEFAULT_SYNC_INTERVAL_SECS
        );
        let settings = column_names(&store, "settings");
        assert!(settings.iter().all(|name| name == "key" || name == "value"));
        assert!(store.set_setting("password", "nope").is_err());
        let lists = column_names(&store, "lists");
        assert!(lists.iter().any(|name| name == "show_completed"));
        assert!(lists.iter().any(|name| name == "store_name"));
        let layouts = store.layouts().unwrap();
        assert!(layouts.iter().any(|layout| layout.name == "Coop Mega"));
        assert!(layouts.iter().any(|layout| layout.name == "Rema 1000"));
        for table in ["accounts", "lists", "tasks"] {
            let names = column_names(&store, table);
            assert!(
                names
                    .iter()
                    .all(|name| !name.to_lowercase().contains("password")),
                "{table}: {names:?}"
            );
        }
        let accounts = column_names(&store, "accounts");
        for expected in [
            "kind",
            "goa_account_id",
            "server_url",
            "username",
            "caldav_home",
        ] {
            assert!(accounts.iter().any(|name| name == expected), "{accounts:?}");
        }
        let tasks = column_names(&store, "tasks");
        for expected in [
            "raw_ics",
            "base_ics",
            "parent_uid",
            "sort_order",
            "dirty",
            "tombstone",
            "due",
        ] {
            assert!(tasks.iter().any(|name| name == expected), "{tasks:?}");
        }
    }

    #[test]
    fn reopen_persists_and_rejects_a_future_version() {
        let dir = std::env::temp_dir().join(format!("tikk-store-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tikk.db");
        let id = {
            let store = Store::open(&path).unwrap();
            let list = store.create_list("Handleliste", None).unwrap();
            let task = store.create_task(list, "Melk", None, Some(1)).unwrap();
            assert!(task.dirty);
            assert!(task.base_ics.is_none());
            task.id
        };
        let store = Store::open(&path).unwrap();
        assert_eq!(store.task(id).unwrap().summary, "Melk");
        store
            .conn
            .execute_batch("PRAGMA user_version = 99")
            .unwrap();
        drop(store);
        match Store::open(&path) {
            Ok(_) => panic!("opened a database from a newer Tikk"),
            Err(err) => assert!(err.to_string().contains("newer"), "{err}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn dirty_and_tombstone_lifecycle() {
        let store = Store::open_memory().unwrap();
        let account = store
            .create_account(
                AccountKind::Manual,
                None,
                Some("https://cloud.example"),
                Some("ada"),
                None,
            )
            .unwrap();
        let list = store.create_list("Work", Some(account)).unwrap();
        store
            .upsert_remote_list(account, "/cal/work/", "Work", Some("#1f6f4a"))
            .unwrap();
        // The local list and the upserted one are different rows. Use the remote one.
        let lists = store.lists().unwrap();
        let remote = lists.iter().find(|list| list.href.is_some()).unwrap();
        assert_eq!(remote.display_name, "Work");
        let task = store.create_task(remote.id, "Ship", None, Some(0)).unwrap();
        assert!(task.dirty);
        assert!(!task.tombstone);
        store
            .mark_synced(task.id, "/cal/work/ship.ics", "\"etag-1\"")
            .unwrap();
        let synced = store.task(task.id).unwrap();
        assert!(!synced.dirty);
        assert_eq!(synced.base_ics.as_deref(), Some(synced.raw_ics.as_str()));
        assert_eq!(synced.etag.as_deref(), Some("\"etag-1\""));
        let base = synced.base_ics.clone().unwrap();

        store.set_summary(task.id, "Ship it").unwrap();
        let edited = store.task(task.id).unwrap();
        assert!(edited.dirty);
        assert_eq!(edited.summary, "Ship it");
        assert_eq!(edited.base_ics.as_deref(), Some(base.as_str()));
        assert_eq!(store.dirty_tasks(account).unwrap().len(), 1);

        store.tombstone(task.id).unwrap();
        let doomed = store.task(task.id).unwrap();
        assert!(doomed.tombstone && doomed.dirty);
        assert!(store.tasks(remote.id).unwrap().is_empty());
        assert_eq!(
            store.tasks_including_tombstones(remote.id).unwrap().len(),
            1
        );
        store.remove_task(task.id).unwrap();
        assert!(
            store
                .tasks_including_tombstones(remote.id)
                .unwrap()
                .is_empty()
        );

        store.delete_list(remote.id).unwrap();
        assert!(
            store
                .lists()
                .unwrap()
                .iter()
                .all(|list| list.id != remote.id)
        );
        let hidden = store
            .lists_including_deleted()
            .unwrap()
            .into_iter()
            .find(|list| list.id == remote.id)
            .unwrap();
        assert!(hidden.deleted);
        store.delete_list(list).unwrap();
        assert!(store.list(list).is_err());

        store
            .upsert_remote_list(account, "/cal/work/", "Work renamed", None)
            .unwrap();
        let still = store
            .lists_including_deleted()
            .unwrap()
            .into_iter()
            .find(|list| list.id == remote.id)
            .unwrap();
        assert!(still.deleted);
        assert_eq!(still.display_name, "Work renamed");
        assert!(
            store
                .lists()
                .unwrap()
                .iter()
                .all(|list| list.id != remote.id)
        );
    }

    #[test]
    fn version_one_gains_layouts_and_keeps_lists() {
        let dir = std::env::temp_dir().join(format!("tikk-migrate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tikk.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE accounts (
                    id INTEGER PRIMARY KEY, kind TEXT NOT NULL, goa_account_id TEXT,
                    server_url TEXT, username TEXT, caldav_home TEXT);
                 CREATE TABLE lists (
                    id INTEGER PRIMARY KEY, account_id INTEGER, href TEXT,
                    display_name TEXT NOT NULL, color TEXT, sync_token TEXT,
                    ctag TEXT, deleted INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE tasks (
                    id INTEGER PRIMARY KEY, uid TEXT NOT NULL, list_id INTEGER NOT NULL,
                    href TEXT, etag TEXT, raw_ics TEXT NOT NULL, base_ics TEXT,
                    summary TEXT, status TEXT, completed INTEGER NOT NULL DEFAULT 0,
                    parent_uid TEXT, sort_order INTEGER, created INTEGER,
                    last_modified INTEGER, due TEXT, dirty INTEGER NOT NULL DEFAULT 0,
                    tombstone INTEGER NOT NULL DEFAULT 0, UNIQUE (list_id, uid));
                 INSERT INTO lists (display_name) VALUES ('Handleliste');
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.lists().unwrap()[0].display_name, "Handleliste");
        assert!(!store.lists().unwrap()[0].show_completed);
        assert!(store.layout_by_name("Coop Mega").unwrap().is_some());
        store
            .set_show_completed(store.lists().unwrap()[0].id, true)
            .unwrap();
        store.learn_category("2 l melk", "drinks").unwrap();
        assert_eq!(
            store
                .learned_categories()
                .unwrap()
                .get("melk")
                .map(String::as_str),
            Some("drinks")
        );
        let account = store
            .create_account(
                AccountKind::Manual,
                None,
                Some("https://cloud.example"),
                Some("ada"),
                None,
            )
            .unwrap();
        let id = store.lists().unwrap()[0].id;
        store.create_task(id, "Melk", None, Some(0)).unwrap();
        store.attach_account(id, account).unwrap();
        assert_eq!(store.list(id).unwrap().account_id, Some(account));
        assert!(store.tasks(id).unwrap().iter().all(|task| task.dirty));
        assert!(store.attach_account(id, account).is_ok());
        store.set_list_href(id, "/cal/shop/").unwrap();
        assert!(store.attach_account(id, account).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn version_two_gains_settings_and_keeps_the_interval() {
        let dir = std::env::temp_dir().join(format!("tikk-interval-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tikk.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE accounts (
                    id INTEGER PRIMARY KEY, kind TEXT NOT NULL, goa_account_id TEXT,
                    server_url TEXT, username TEXT, caldav_home TEXT);
                 CREATE TABLE lists (
                    id INTEGER PRIMARY KEY, account_id INTEGER, href TEXT,
                    display_name TEXT NOT NULL, color TEXT, sync_token TEXT,
                    ctag TEXT, deleted INTEGER NOT NULL DEFAULT 0,
                    show_completed INTEGER NOT NULL DEFAULT 0, store_name TEXT);
                 CREATE TABLE tasks (
                    id INTEGER PRIMARY KEY, uid TEXT NOT NULL, list_id INTEGER NOT NULL,
                    href TEXT, etag TEXT, raw_ics TEXT NOT NULL, base_ics TEXT,
                    summary TEXT, status TEXT, completed INTEGER NOT NULL DEFAULT 0,
                    parent_uid TEXT, sort_order INTEGER, created INTEGER,
                    last_modified INTEGER, due TEXT, dirty INTEGER NOT NULL DEFAULT 0,
                    tombstone INTEGER NOT NULL DEFAULT 0, UNIQUE (list_id, uid));
                 CREATE TABLE store_layouts (
                    id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE,
                    builtin INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE store_categories (
                    id INTEGER PRIMARY KEY,
                    layout_id INTEGER NOT NULL REFERENCES store_layouts(id) ON DELETE CASCADE,
                    slug TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL);
                 CREATE TABLE learned_categories (
                    name_key TEXT PRIMARY KEY, category_slug TEXT NOT NULL);
                 INSERT INTO lists (display_name) VALUES ('Handleliste');
                 PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.lists().unwrap()[0].display_name, "Handleliste");
        assert_eq!(store.sync_interval_secs().unwrap(), 300);
        store.set_sync_interval_secs(60).unwrap();
        assert_eq!(store.sync_interval_secs().unwrap(), 60);
        assert!(store.set_sync_interval_secs(7).is_err());
        assert_eq!(store.sync_interval_secs().unwrap(), 60);
        store.set_sync_interval_secs(0).unwrap();
        assert_eq!(store.sync_interval_secs().unwrap(), 0);
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.sync_interval_secs().unwrap(), 0);
        assert_eq!(store.lists().unwrap()[0].display_name, "Handleliste");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A task the server has: created, then marked as synced with an etag.
    fn synced_task(store: &Store, list: i64, summary: &str) -> Task {
        let task = store.create_task(list, summary, None, Some(0)).unwrap();
        store
            .mark_synced(task.id, &format!("/cal/{}.ics", task.uid), "\"e1\"")
            .unwrap();
        store.task(task.id).unwrap()
    }

    #[test]
    fn a_new_list_is_writable_until_the_server_says_otherwise() {
        let store = Store::open_memory().unwrap();
        let id = store.create_list("Handleliste", None).unwrap();
        assert!(!store.list(id).unwrap().read_only);
        store.set_list_read_only(id, true).unwrap();
        assert!(store.list(id).unwrap().read_only);
        store.set_list_read_only(id, false).unwrap();
        assert!(!store.list(id).unwrap().read_only);
        assert!(
            store.list(id).unwrap().owned,
            "a new list is the user's own"
        );
        store.set_list_owned(id, false).unwrap();
        assert!(!store.list(id).unwrap().owned);
    }

    #[test]
    fn rolling_back_an_added_item_removes_it() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Juleliste", None).unwrap();
        let task = store.create_task(list, "Gaver", None, Some(0)).unwrap();
        let done = store.roll_back_task(task.id).unwrap().unwrap();
        assert_eq!(done.change, ChangeKind::Added);
        assert_eq!(done.summary, "Gaver");
        assert!(store.tasks_including_tombstones(list).unwrap().is_empty());
        assert!(store.dirty_tasks_all().unwrap().is_empty());
    }

    #[test]
    fn rolling_back_an_edit_restores_the_text_of_the_last_sync() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Juleliste", None).unwrap();
        let task = synced_task(&store, list, "Gaver");
        store.set_summary(task.id, "Gaver og kort").unwrap();
        store.set_completed(task.id, true).unwrap();
        assert!(store.task(task.id).unwrap().dirty);
        let done = store.roll_back_task(task.id).unwrap().unwrap();
        assert_eq!(done.change, ChangeKind::Edited);
        let back = store.task(task.id).unwrap();
        assert_eq!(back.summary, "Gaver");
        assert!(!back.completed);
        assert!(!back.dirty && !back.tombstone);
        assert_eq!(back.etag.as_deref(), Some("\"e1\""), "server identity kept");
    }

    #[test]
    fn rolling_back_a_delete_brings_the_item_back() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Juleliste", None).unwrap();
        let task = synced_task(&store, list, "Gaver");
        store.tombstone(task.id).unwrap();
        assert!(store.tasks(list).unwrap().is_empty());
        let done = store.roll_back_task(task.id).unwrap().unwrap();
        assert_eq!(done.change, ChangeKind::Deleted);
        assert_eq!(store.tasks(list).unwrap().len(), 1);
        assert!(!store.task(task.id).unwrap().dirty);
    }

    #[test]
    fn a_clean_task_has_nothing_to_roll_back() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Juleliste", None).unwrap();
        let task = synced_task(&store, list, "Gaver");
        assert_eq!(store.roll_back_task(task.id).unwrap(), None);
    }

    #[test]
    fn rolling_back_without_a_server_copy_asks_for_a_full_listing() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Juleliste", None).unwrap();
        store
            .set_list_sync(list, Some("tok"), Some("ctag"))
            .unwrap();
        let task = synced_task(&store, list, "Gaver");
        store.set_summary(task.id, "Ny").unwrap();
        // Lose the base text. Only a very old row looks like this.
        store
            .conn
            .execute("UPDATE tasks SET base_ics = NULL WHERE id = ?1", [task.id])
            .unwrap();
        store.roll_back_task(task.id).unwrap().unwrap();
        assert!(store.tasks_including_tombstones(list).unwrap().is_empty());
        let list = store.list(list).unwrap();
        assert!(list.sync_token.is_none() && list.ctag.is_none());
    }

    #[test]
    fn rolling_back_a_list_clears_the_whole_queue_and_nothing_else() {
        let store = Store::open_memory().unwrap();
        let shared = store.create_list("Juleliste (Martine)", None).unwrap();
        let mine = store.create_list("Handleliste", None).unwrap();
        let kept = synced_task(&store, shared, "Gaver");
        store.create_task(shared, "Pynt", None, Some(1)).unwrap();
        let edited = synced_task(&store, shared, "Kort");
        store.set_summary(edited.id, "Kort og tape").unwrap();
        let own = store.create_task(mine, "Melk", None, Some(0)).unwrap();
        let done = store.roll_back_list(shared).unwrap();
        assert_eq!(done.len(), 2);
        assert!(store.task(kept.id).is_ok());
        assert_eq!(store.task(edited.id).unwrap().summary, "Kort");
        assert!(
            store.task(own.id).unwrap().dirty,
            "other lists are untouched"
        );
    }

    #[test]
    fn version_three_with_a_stuck_item_upgrades_and_can_be_recovered() {
        // A 0.4.0 database: an item added to a read-only share is still queued.
        let dir = std::env::temp_dir().join(format!("tikk-migrate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tikk.db");
        {
            let store = Store::open(&path).unwrap();
            let account = store
                .create_account(
                    AccountKind::Manual,
                    None,
                    Some("https://x"),
                    Some("k"),
                    None,
                )
                .unwrap();
            let list = store
                .upsert_remote_list(
                    account,
                    "/cal/juleliste_shared_by_martine/",
                    "Juleliste",
                    None,
                )
                .unwrap();
            store.create_task(list, "Gaver", None, Some(0)).unwrap();
            drop(store);
            let conn = rusqlite::Connection::open(&path).unwrap();
            // Put the file back at schema 3, without the new column.
            conn.execute_batch(
                "ALTER TABLE lists DROP COLUMN read_only;
                 ALTER TABLE lists DROP COLUMN owned;
                 PRAGMA user_version = 3;",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
        let list = store.lists().unwrap().remove(0);
        assert!(!list.read_only, "existing lists start out writable");
        assert!(list.owned, "existing lists start out as the user's own");
        assert_eq!(store.tasks(list.id).unwrap().len(), 1);
        assert_eq!(
            store.dirty_tasks_all().unwrap().len(),
            1,
            "the poisoned entry"
        );
        // The next sync learns the list is read-only and takes the item back.
        store.set_list_read_only(list.id, true).unwrap();
        let undone = store.roll_back_list(list.id).unwrap();
        assert_eq!(undone.len(), 1);
        assert_eq!(undone[0].summary, "Gaver");
        assert!(
            store
                .tasks_including_tombstones(list.id)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sort_list_by_store_orders_aisles_and_leaves_subtasks() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Handleliste", None).unwrap();
        store.create_task(list, "2 l melk", None, Some(0)).unwrap();
        store.create_task(list, "Banan", None, Some(1)).unwrap();
        store
            .create_task(list, "Toalettpapir", None, Some(2))
            .unwrap();
        let cheese = store.create_task(list, "Ost", None, Some(3)).unwrap();
        let gulost = store
            .create_task(list, "Gulost", Some(&cheese.uid), Some(4))
            .unwrap();
        let moved = store.sort_list_by_store(list, "Coop Mega").unwrap();
        assert!(moved >= 2);
        let tasks = store.tasks(list).unwrap();
        let order_of = |name: &str| {
            tasks
                .iter()
                .find(|task| task.summary == name)
                .and_then(|task| task.sort_order)
                .unwrap()
        };
        assert!(order_of("Banan") < order_of("2 l melk"));
        assert!(order_of("2 l melk") < order_of("Toalettpapir"));
        assert_eq!(store.task(gulost.id).unwrap().sort_order, Some(4));
        assert_eq!(
            store.list(list).unwrap().store_name.as_deref(),
            Some("Coop Mega")
        );
        assert_eq!(store.sort_list_by_store(list, "Coop Mega").unwrap(), 0);
        assert!(store.sort_list_by_store(list, "No such shop").is_err());
    }

    #[test]
    fn apply_remote_round_trip_and_due_date() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Inbox", None).unwrap();
        let raw = ics::new_todo("remote@tikk", "From server", "20260101T000000Z");
        let id = store
            .apply_remote(list, "/inbox/remote.ics", "\"e\"", &raw)
            .unwrap();
        let task = store.task(id).unwrap();
        assert!(!task.dirty);
        assert_eq!(task.base_ics.as_deref(), Some(task.raw_ics.as_str()));
        store.set_due_date(id, "20261224").unwrap();
        let task = store.task(id).unwrap();
        assert!(task.dirty);
        assert_eq!(task.due.as_deref(), Some("20261224"));
        assert!(task.raw_ics.contains("DUE;VALUE=DATE:20261224"));
    }

    #[test]
    fn last_list_is_stored_locally_and_only_while_the_list_exists() {
        let store = Store::open_memory().unwrap();
        assert_eq!(store.last_list_id().unwrap(), None);
        let shop = store.create_list("Handleliste", None).unwrap();
        let work = store.create_list("Work", None).unwrap();
        store.set_last_list_id(shop).unwrap();
        assert_eq!(store.last_list_id().unwrap(), Some(shop));
        store.set_last_list_id(work).unwrap();
        assert_eq!(store.last_list_id().unwrap(), Some(work));
        store.delete_list(work).unwrap();
        assert_eq!(store.last_list_id().unwrap(), None);
        // A value that names no list, or is not a number, is ignored.
        store.set_setting("last_list_id", "9999").unwrap();
        assert_eq!(store.last_list_id().unwrap(), None);
        store.set_setting("last_list_id", "x").unwrap();
        assert_eq!(store.last_list_id().unwrap(), None);
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn list_view_is_per_list_local_and_forgotten_with_the_list() {
        use crate::view::{ListView, SortMode};
        let store = Store::open_memory().unwrap();
        let shop = store.create_list("Handleliste", None).unwrap();
        let work = store.create_list("Work", None).unwrap();
        assert_eq!(store.list_view(shop).unwrap(), None);
        let view = ListView {
            group: false,
            sort: SortMode::Alphabetical,
        };
        store.set_list_view(shop, view).unwrap();
        assert_eq!(store.list_view(shop).unwrap(), Some(view));
        assert_eq!(store.list_view(work).unwrap(), None);
        store.set_setting("list_view_2", "nonsense").unwrap();
        assert_eq!(store.list_view(work).unwrap(), None);
        store.delete_list(shop).unwrap();
        assert_eq!(store.list_view(shop).unwrap(), None);
        assert_eq!(store.user_version().unwrap(), SCHEMA_VERSION);
    }

    #[test]
    fn categories_are_written_as_a_tag_and_marked_for_sync() {
        let store = Store::open_memory().unwrap();
        let list = store.create_list("Handleliste", None).unwrap();
        let task = store.create_task(list, "Melk", None, Some(0)).unwrap();
        assert!(task.categories().is_empty());
        store.mark_synced(task.id, "/x.ics", "e1").unwrap();
        store
            .set_categories(task.id, &["Meieri".to_string()])
            .unwrap();
        let task = store.task(task.id).unwrap();
        assert!(task.dirty);
        assert_eq!(task.categories(), vec!["Meieri".to_string()]);
        assert!(task.raw_ics.contains("CATEGORIES:Meieri"));
        store.set_categories(task.id, &[]).unwrap();
        let task = store.task(task.id).unwrap();
        assert!(task.categories().is_empty());
        assert!(!task.raw_ics.contains("CATEGORIES"));
    }
}
