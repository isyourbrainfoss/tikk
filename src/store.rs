// SPDX-License-Identifier: GPL-3.0-or-later
//! Offline SQLite store. Passwords are never a column.
//! Schema changes go through `PRAGMA user_version`.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};

use crate::ics;

const SCHEMA_VERSION: i64 = 1;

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
                "SELECT id, account_id, href, display_name, color, sync_token, ctag, deleted
                 FROM lists WHERE id = ?1",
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

    pub fn set_summary(&self, id: i64, summary: &str) -> Result<(), StoreError> {
        let task = self.task(id)?;
        let raw = ics::set_summary(&task.raw_ics, summary, &ics::stamp_now())?;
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
            "SELECT id, account_id, href, display_name, color, sync_token, ctag, deleted
             FROM lists ORDER BY id"
        } else {
            "SELECT id, account_id, href, display_name, color, sync_token, ctag, deleted
             FROM lists WHERE deleted = 0 ORDER BY id"
        };
        let mut stmt = self.conn.prepare(sql).map_err(db_err)?;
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
        if version == SCHEMA_VERSION {
            return Ok(());
        }
        if version != 0 {
            return Err(StoreError(format!(
                "database version {version} is newer than this Tikk"
            )));
        }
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
        Ok(())
    }
}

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
    Ok(List {
        id: row.get(0)?,
        account_id: row.get(1)?,
        href: row.get(2)?,
        display_name: row.get(3)?,
        color: row.get(4)?,
        sync_token: row.get(5)?,
        ctag: row.get(6)?,
        deleted: deleted != 0,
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
        assert_eq!(store.user_version().unwrap(), 1);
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
}
