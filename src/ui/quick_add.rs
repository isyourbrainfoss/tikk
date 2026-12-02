// SPDX-License-Identifier: GPL-3.0-or-later
//! The entry that is always on screen. Enter adds a task and keeps focus.
//! On a phone (split view collapsed) it sits in the bottom bar. On a wide
//! window it sits above the list, outside the scrolled region.

use gtk::prelude::*;

pub fn entry(placeholder: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(placeholder));
    entry.add_css_class("quick-add");
    entry.set_hexpand(true);
    entry
}
