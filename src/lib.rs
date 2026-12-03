// SPDX-License-Identifier: GPL-3.0-or-later
//! Tasks and shopping lists.
//!
//! The GTK shell lives behind the `ui` feature. ICS patching, the task tree,
//! the three-way merge, the SQLite store, and the sync planner run without it.

pub mod demo;
pub mod ics;
pub mod merge;
pub mod model;
pub mod order;
pub mod paths;
pub mod scroll_anchor;
pub mod store;
pub mod stores;
pub mod sync;
pub mod view;

#[cfg(feature = "ui")]
pub mod accounts;
#[cfg(feature = "ui")]
pub mod app;
#[cfg(feature = "ui")]
pub mod ui;

/// Application id shared by the desktop file, Flatpak manifest, and GTK.
pub const APP_ID: &str = "io.github.isyourbrainfoss.Tikk";
