// SPDX-License-Identifier: GPL-3.0-or-later
//! User-visible strings. English, in one place. Item names are quoted so a
//! title that looks like the rest of the sentence stays distinct.

pub const UNDO: &str = "Undo";
pub const ADD_TASK: &str = "Add a task";
pub const ADD_SUBTASK: &str = "Add a subtask";
pub const DELETE: &str = "Delete";
pub const RENAME: &str = "Rename";
pub const MOVE_UP: &str = "Move up";
pub const MOVE_DOWN: &str = "Move down";
pub const SET_CATEGORY: &str = "Set category";
pub const SHOW_COMPLETED: &str = "Show completed";
pub const SORT_BY_STORE: &str = "Sort by store…";
pub const MOVE_TO_ACCOUNT: &str = "Move to account…";
pub const COMPLETED_SECTION: &str = "Completed";
pub const NEW_LIST: &str = "New list";
pub const ADD_ACCOUNT: &str = "Add account";
pub const EMPTY_TITLE: &str = "No lists yet";
pub const EMPTY_BODY: &str = "Add a Nextcloud account, or start a list that stays on this device.";
pub const STORES: &str = "Stores";
pub const ADD_STORE: &str = "Add store";
pub const ADD_AISLE: &str = "Add aisle";
pub const RESTORE_STORES: &str = "Restore default stores";
pub const ANNET: &str = "Annet";
pub const ALREADY_ON_SERVER: &str = "This list is already on the server.";
pub const PICK_ACCOUNT: &str =
    "The next sync creates the calendar on this account and uploads the tasks.";
pub const NO_ACCOUNT_YET: &str = "Add an account first.";
pub const CLEARTEXT_BANNER: &str =
    "http:// sends the app password without encryption. Confirm before adding it.";
pub const CLEARTEXT_TITLE: &str = "Send the password in clear text?";
pub const CLEARTEXT_BODY: &str = "This server URL uses http://. Basic authentication sends the app password on the network without encryption.";
pub const ADD_ANYWAY: &str = "Add anyway";
pub const LIST_MENU: &str = "List";

pub fn open_count(count: i64) -> String {
    if count == 1 {
        "1 open".to_string()
    } else {
        format!("{count} open")
    }
}

pub fn done(name: &str) -> String {
    format!("«{name}» done")
}

pub fn deleted(name: &str) -> String {
    format!("«{name}» deleted")
}

pub fn next_occurrence(name: &str, when: &str) -> String {
    format!("«{name}» next {when}")
}

pub fn done_repeat_kept(name: &str) -> String {
    format!("«{name}» done. The repeat rule was not moved.")
}

pub fn sorted(store: &str) -> String {
    format!("Sorted by {store}")
}

pub fn already_sorted(store: &str) -> String {
    format!("Already in {store} order")
}

pub fn category_set(name: &str, aisle: &str) -> String {
    format!("«{name}» → {aisle}")
}
