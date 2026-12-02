// SPDX-License-Identifier: GPL-3.0-or-later
//! Local preferences. The sync interval is the only setting. Passwords are
//! not written here.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;

use crate::store::{self, Store};
use crate::ui::text;

const CHOICES: [(u64, &str); 6] = [
    (0, text::INTERVAL_MANUAL),
    (60, text::INTERVAL_1_MIN),
    (300, text::INTERVAL_5_MIN),
    (900, text::INTERVAL_15_MIN),
    (1800, text::INTERVAL_30_MIN),
    (3600, text::INTERVAL_1_HOUR),
];

pub fn present(parent: &gtk::Widget, store: Arc<Mutex<Store>>, on_change: Rc<dyn Fn()>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(text::SETTINGS);
    let page = adw::PreferencesPage::new();
    page.set_title(text::SETTINGS);
    let group = adw::PreferencesGroup::new();
    group.set_title(text::SYNC);
    group.set_description(Some(text::SYNC_INTERVAL_BODY));

    let labels: Vec<&str> = CHOICES.iter().map(|(_, label)| *label).collect();
    let row = adw::ComboRow::new();
    row.set_title(text::SYNC_INTERVAL);
    row.set_use_subtitle(false);
    row.set_model(Some(&gtk::StringList::new(&labels)));
    let current = with_store(&store, |db| {
        db.sync_interval_secs()
            .unwrap_or(store::DEFAULT_SYNC_INTERVAL_SECS)
    });
    let selected = CHOICES
        .iter()
        .position(|(secs, _)| *secs == current)
        .unwrap_or(2);
    row.set_selected(selected as u32);

    let store = store.clone();
    row.connect_selected_notify(move |row| {
        let Some((secs, _)) = CHOICES.get(row.selected() as usize) else {
            return;
        };
        let changed = with_store(&store, |db| {
            db.sync_interval_secs().ok() != Some(*secs) && db.set_sync_interval_secs(*secs).is_ok()
        });
        if changed {
            on_change();
        }
    });

    group.add(&row);
    page.add(&group);
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn with_store<T>(store: &Mutex<Store>, body: impl FnOnce(&Store) -> T) -> T {
    let guard = store.lock().unwrap_or_else(|err| err.into_inner());
    body(&guard)
}
