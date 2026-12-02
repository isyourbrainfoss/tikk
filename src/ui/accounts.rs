// SPDX-License-Identifier: GPL-3.0-or-later
//! Preferences page for GNOME Online Accounts and a manual Nextcloud login.
//! The app password goes to the secret service. It is not written to SQLite.
//! Keyring and D-Bus work runs off the GTK thread.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;

use crate::accounts::{self, GoaAccount, GoaList};
use crate::store::{AccountKind, Store};
use crate::sync::server_base;
use crate::ui::text;

pub fn present(parent: &gtk::Widget, store: Arc<Mutex<Store>>, on_change: Rc<dyn Fn()>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title("Accounts");
    let page = adw::PreferencesPage::new();
    page.set_title("Accounts");
    page.set_description(
        "Use a Nextcloud app password. Tikk stores it in the system keyring, not in its database.",
    );

    let cleartext = adw::PreferencesGroup::new();
    cleartext.set_title("Clear text");
    cleartext.set_description(Some(text::CLEARTEXT_BANNER));
    cleartext.set_visible(false);
    page.add(&cleartext);

    let goa_group = adw::PreferencesGroup::new();
    goa_group.set_title("GNOME Online Accounts");
    let placeholder = plain_row("Looking up Online Accounts…");
    placeholder.set_subtitle("This does not block the window.");
    goa_group.add(&placeholder);
    page.add(&goa_group);

    let store_for_goa = store.clone();
    let on_change_goa = on_change.clone();
    let dialog_goa = dialog.clone();
    let goa_group_fill = goa_group.clone();
    accounts::spawn_off_main(accounts::list_nextcloud(), move |result| {
        goa_group_fill.remove(&placeholder);
        match result {
            Ok(GoaList::Unavailable) => {
                let row = plain_row("Online Accounts is not available");
                row.set_subtitle(
                    "The option is hidden when the service is not on the session bus.",
                );
                goa_group_fill.add(&row);
            }
            Ok(GoaList::Accounts(found)) if found.is_empty() => {
                let row = plain_row("No Nextcloud account");
                row.set_subtitle("Add one in Settings → Online Accounts.");
                goa_group_fill.add(&row);
            }
            Ok(GoaList::Accounts(found)) => {
                for account in found {
                    goa_group_fill.add(&goa_row(
                        &account,
                        &store_for_goa,
                        &on_change_goa,
                        &dialog_goa,
                    ));
                }
            }
            Err(err) => {
                let row = plain_row("Could not read Online Accounts");
                row.set_subtitle(&err);
                goa_group_fill.add(&row);
            }
        }
    });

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
    let cleartext_for_entry = cleartext.clone();
    server.connect_changed(move |entry| {
        let raw = entry.text().trim().to_ascii_lowercase();
        cleartext_for_entry.set_visible(raw.starts_with("http://"));
    });

    let add = gtk::Button::with_label("Add account");
    add.add_css_class("suggested-action");
    add.set_margin_top(12);
    add.set_margin_bottom(6);
    add.set_margin_start(12);
    add.set_margin_end(12);
    let parent_window = parent.clone();
    let store_for_add = store.clone();
    let on_change_for_add = on_change.clone();
    let dialog_for_add = dialog.clone();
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
        let store_add = store_for_add.clone();
        let on_change_add = on_change_for_add.clone();
        let dialog_add = dialog_for_add.clone();
        let parent_add = parent_window.clone();
        let cleartext_url = base.scheme_str() == Some("http");
        let base_text = base.to_string();
        let save = move || {
            save_manual_account(
                &store_add,
                &on_change_add,
                &dialog_add,
                &parent_add,
                base_text,
                user_text,
                password_text,
            );
        };
        if cleartext_url {
            confirm_cleartext(&parent_window, save);
        } else {
            save();
        }
    });
    manual.add(&add);
    page.add(&manual);

    let current = adw::PreferencesGroup::new();
    current.set_title("Saved accounts");
    let saved = with_store(&store, |db| db.accounts().unwrap_or_default());
    if saved.is_empty() {
        current.add(&plain_row("No accounts yet"));
    }
    for account in saved {
        let row = plain_row(&account.username.clone().unwrap_or_else(|| "Account".into()));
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
            let finish = {
                let store = store.clone();
                let on_change = on_change.clone();
                let dialog = dialog.clone();
                move || {
                    with_store(&store, |db| {
                        let _ = db.delete_account(id);
                    });
                    on_change();
                    dialog.close();
                }
            };
            if kind == AccountKind::Manual {
                accounts::spawn_off_main(accounts::delete_password(id), move |result| {
                    let _ = result;
                    finish();
                });
            } else {
                finish();
            }
        });
        row.add_suffix(&remove);
        current.add(&row);
    }
    page.add(&current);
    dialog.add(&page);
    dialog.present(Some(parent));
}

fn goa_row(
    account: &GoaAccount,
    store: &Arc<Mutex<Store>>,
    on_change: &Rc<dyn Fn()>,
    dialog: &adw::PreferencesDialog,
) -> adw::ActionRow {
    let row = plain_row(&account.identity);
    row.set_subtitle(&account.uri);
    let existing = with_store(store, |db| db.accounts().unwrap_or_default());
    let already = existing.iter().any(|saved| {
        saved.kind == AccountKind::Goa
            && saved.goa_account_id.as_deref() == Some(account.path.as_str())
    });
    if already {
        row.set_subtitle("Already added");
        return row;
    }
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
    row
}

fn save_manual_account(
    store: &Arc<Mutex<Store>>,
    on_change: &Rc<dyn Fn()>,
    dialog: &adw::PreferencesDialog,
    parent: &gtk::Widget,
    base: String,
    user_text: String,
    password_text: String,
) {
    let created = with_store(store, |db| {
        db.create_account(
            AccountKind::Manual,
            None,
            Some(&base),
            Some(&user_text),
            None,
        )
    });
    let Ok(id) = created else {
        complain(parent, "Could not save the account.");
        return;
    };
    let store = store.clone();
    let on_change = on_change.clone();
    let dialog = dialog.clone();
    let parent = parent.clone();
    accounts::spawn_off_main(
        async move { accounts::store_password(id, &password_text).await },
        move |result| match result {
            Ok(()) => {
                on_change();
                dialog.close();
            }
            Err(err) => {
                with_store(&store, |db| {
                    let _ = db.delete_account(id);
                });
                complain(
                    &parent,
                    &format!("Could not store the app password in the keyring: {err}"),
                );
            }
        },
    );
}

fn confirm_cleartext(parent: &gtk::Widget, save: impl FnOnce() + 'static) {
    let save = Rc::new(std::cell::RefCell::new(Some(save)));
    let confirm = adw::AlertDialog::new(Some(text::CLEARTEXT_TITLE), Some(text::CLEARTEXT_BODY));
    confirm.add_response("cancel", "Cancel");
    confirm.add_response("add", text::ADD_ANYWAY);
    confirm.set_response_appearance("add", adw::ResponseAppearance::Destructive);
    confirm.connect_response(None, move |dialog, response| {
        if response == "add"
            && let Some(save) = save.borrow_mut().take()
        {
            save();
        }
        dialog.close();
    });
    confirm.present(Some(parent));
}

fn plain_row(title: &str) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(title);
    row.set_use_markup(false);
    row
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
