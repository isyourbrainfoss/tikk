// SPDX-License-Identifier: GPL-3.0-or-later
//! Where Tikk keeps its database.
//! `TIKK_DATA_DIR` overrides the XDG data directory so tests and screenshots
//! never touch a real library.

use std::path::PathBuf;

pub const APP_DIR_NAME: &str = "tikk";
pub const DB_FILE: &str = "tikk.db";

/// `TIKK_DATA_DIR` is set and non-empty.
pub fn data_override_set() -> bool {
    std::env::var("TIKK_DATA_DIR")
        .ok()
        .is_some_and(|dir| !dir.is_empty())
}

pub fn data_dir() -> PathBuf {
    if let Ok(override_dir) = std::env::var("TIKK_DATA_DIR") {
        if !override_dir.is_empty() {
            return PathBuf::from(override_dir);
        }
    }
    data_base().join(APP_DIR_NAME)
}

fn data_base() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            home.join(".local").join("share")
        })
}

pub fn db_path() -> PathBuf {
    data_dir().join(DB_FILE)
}
