// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences page for GNOME Online Accounts and a manual Nextcloud login.
//! The app password goes to the secret service. It is not written to SQLite.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;

use crate::accounts::{self, GoaList};
use crate::store::{AccountKind, Store};
use crate::sync::server_base;

pub fn present(parent: &gtk::Widget, store: Arc<Mutex<Store>>, on_change: Rc<dyn Fn()>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Accounts");
    let page = adw::PreferencesPage::new();
    page.set_title("Accounts");
    page.set_description(
        "Use a Nextcloud app password. Tikk stores it in the system keyring, not in its database.",
    );

    let goa_group = adw::PreferencesGroup::new();
    goa_group.set_title("GNOME Online Accounts");
    match accounts::block_on(accounts::list_nextcloud()) {
        Ok(GoaList::Unavailable) => {
            let row = adw::ActionRow::new();
            row.set_title("Online Accounts is not available");
            row.set_subtitle("The option is hidden when the service is not on the session bus.");
            goa_group.add(&row);
        }
        Ok(GoaList::Accounts(found)) if found.is_empty() => {
            let row = adw::ActionRow::new();
            row.set_title("No Nextcloud account");
            row.set_subtitle("Add one in Settings → Online Accounts.");
            goa_group.add(&row);
        }
        Ok(GoaList::Accounts(found)) => {
            let existing = with_store(&store, |db| db.accounts().unwrap_or_default());
            for account in found {
                let row = adw::ActionRow::new();
                row.set_title(&account.identity);
                row.set_subtitle(&account.uri);
                let already = existing.iter().any(|saved| {
                    saved.kind == AccountKind::Goa
                        && saved.goa_account_id.as_deref() == Some(account.path.as_str())
                });
                if already {
                    row.set_subtitle("Already added");
                } else {
                    let button = gtk::Button::with_label("Use");
                    button.add_css_class("suggested-action");
                    let store = store.clone();
                    let on_change = on_change.clone();
                    let dialog = dialog.clone();
                    let path = account.path.clone();
                    let identity = account.identity.clone();
                    let uri = account.uri.clone();
                    button.connect_clicked(move |_| {
                        let Ok(base) = server_base(&uri) else {
                            return;
                        };
                        let added = with_store(&store, |db| {
                            db.create_account(
                                AccountKind::Goa,
                                Some(&path),
                                Some(&base.to_string()),
                                Some(&identity),
                                None,
                            )
                        });
                        if added.is_ok() {
                            on_change();
                            dialog.close();
                        }
                    });
                    row.add_suffix(&button);
                }
                goa_group.add(&row);
            }
        }
        Err(err) => {
            let row = adw::ActionRow::new();
            row.set_title("Could not read Online Accounts");
            row.set_subtitle(&err);
            goa_group.add(&row);
        }
    }
    page.add(&goa_group);

    let manual = adw::PreferencesGroup::new();
    manual.set_title("App password");
    manual.set_description(Some(
        "In Nextcloud: Settings → Security → Devices & sessions → Create new app password.",
    ));
    let server = adw::EntryRow::new();
    server.set_title("Server URL");
    let username = adw::EntryRow::new();
    username.set_title("Username");
    let password = adw::PasswordEntryRow::new();
    password.set_title("App password");
    manual.add(&server);
    manual.add(&username);
    manual.add(&password);
    let add = gtk::Button::with_label("Add account");
    add.add_css_class("suggested-action");
    add.set_margin_top(12);
    add.set_margin_bottom(6);
    add.set_margin_start(12);
    add.set_margin_end(12);
    let store_add = store.clone();
    let on_change_add = on_change.clone();
    let dialog_add = dialog.clone();
    let parent_window = parent.clone();
    add.connect_clicked(move |_| {
        let server_text = server.text().trim().to_string();
        let user_text = username.text().trim().to_string();
        let password_text = password.text().to_string();
        if server_text.is_empty() || user_text.is_empty() || password_text.is_empty() {
            complain(
                &parent_window,
                "Server, username, and app password are required.",
            );
            return;
        }
        let Ok(base) = server_base(&server_text) else {
            complain(
                &parent_window,
                "The server URL needs http or https and a host.",
            );
            return;
        };
        let created = with_store(&store_add, |db| {
            db.create_account(
                AccountKind::Manual,
                None,
                Some(&base.to_string()),
                Some(&user_text),
                None,
            )
        });
        let Ok(id) = created else {
            complain(&parent_window, "Could not save the account.");
            return;
        };
        if let Err(err) = accounts::block_on(accounts::store_password(id, &password_text)) {
            with_store(&store_add, |db| {
                let _ = db.delete_account(id);
            });
            complain(
                &parent_window,
                &format!("Could not store the app password in the keyring: {err}"),
            );
            return;
        }
        on_change_add();
        dialog_add.close();
    });
    manual.add(&add);
    page.add(&manual);

    let current = adw::PreferencesGroup::new();
    current.set_title("Saved accounts");
    let saved = with_store(&store, |db| db.accounts().unwrap_or_default());
    if saved.is_empty() {
        let row = adw::ActionRow::new();
        row.set_title("No accounts yet");
        current.add(&row);
    }
    for account in saved {
        let row = adw::ActionRow::new();
        let title = account.username.clone().unwrap_or_else(|| "Account".into());
        row.set_title(&title);
        row.set_subtitle(match account.kind {
            AccountKind::Goa => "GNOME Online Accounts",
            AccountKind::Manual => "App password",
        });
        let remove = gtk::Button::with_label("Remove");
        remove.add_css_class("destructive-action");
        let store = store.clone();
        let on_change = on_change.clone();
        let dialog = dialog.clone();
        let id = account.id;
        let kind = account.kind;
        remove.connect_clicked(move |_| {
            if kind == AccountKind::Manual {
                let _ = accounts::block_on(accounts::delete_password(id));
            }
            with_store(&store, |db| {
                let _ = db.delete_account(id);
            });
            on_change();
            dialog.close();
        });
        row.add_suffix(&remove);
        current.add(&row);
    }
    page.add(&current);
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn complain(parent: &gtk::Widget, message: &str) {
    let alert = adw::AlertDialog::new(Some("Account"), Some(message));
    alert.add_response("ok", "OK");
    alert.present(Some(parent));
}

fn with_store<T>(store: &Mutex<Store>, body: impl FnOnce(&Store) -> T) -> T {
    let guard = store.lock().unwrap_or_else(|err| err.into_inner());
    body(&guard)
}
