// SPDX-License-Identifier: GPL-3.0-or-later
//! «Del liste…»: who a list is shared with, and what each may do.
//!
//! The dialog talks to the server for every change and shows what the server
//! says afterwards. Nothing is queued. Offline, it says the change was not
//! made. The password is fetched once per dialog (secret service or GOA) and
//! kept in memory until the dialog closes.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;

use crate::accounts;
use crate::store::{Account, Store};
use crate::sync::sharing::{Access, Candidate, Invite, Sharee};
use crate::sync::{self, Connection, ShareFailure, ShareFailureKind};
use crate::ui::text;
use crate::ui::window::prepare_account;

struct Ctx {
    page: adw::PreferencesPage,
    banner: adw::Banner,
    shared: adw::PreferencesGroup,
    shared_rows: RefCell<Vec<gtk::Widget>>,
    results: adw::PreferencesGroup,
    result_rows: RefCell<Vec<gtk::Widget>>,
    search: gtk::SearchEntry,
    href: String,
    account: Account,
    connection: RefCell<Option<Connection>>,
    sharees: RefCell<Vec<Sharee>>,
    busy: Cell<bool>,
    generation: Cell<u32>,
}

pub fn present(parent: &gtk::Widget, store: Arc<Mutex<Store>>, list_id: i64) {
    let found = {
        let Ok(db) = store.lock() else {
            return;
        };
        db.list(list_id).ok().and_then(|list| {
            let account = list.account_id.and_then(|id| db.account(id).ok())?;
            Some((list.display_name, list.href?, account))
        })
    };
    let Some((name, href, account)) = found else {
        return;
    };

    let dialog = adw::Dialog::new();
    dialog.set_title(&text::share_title(&name));
    dialog.set_content_width(440);
    dialog.set_content_height(620);

    let page = adw::PreferencesPage::new();
    page.set_description(text::SHARE_INTRO);
    let shared = adw::PreferencesGroup::new();
    shared.set_title(text::SHARE_SHARED_WITH);
    page.add(&shared);

    let add = adw::PreferencesGroup::new();
    add.set_title(text::SHARE_ADD_GROUP);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some(text::SHARE_SEARCH));
    add.add(&search);
    page.add(&add);
    let results = adw::PreferencesGroup::new();
    page.add(&results);

    let banner = adw::Banner::new("");
    banner.set_revealed(false);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.add_top_bar(&banner);
    toolbar.set_content(Some(&page));
    dialog.set_child(Some(&toolbar));

    let ctx = Rc::new(Ctx {
        page,
        banner,
        shared,
        shared_rows: RefCell::new(Vec::new()),
        results,
        result_rows: RefCell::new(Vec::new()),
        search: search.clone(),
        href,
        account,
        connection: RefCell::new(None),
        sharees: RefCell::new(Vec::new()),
        busy: Cell::new(false),
        generation: Cell::new(0),
    });

    let handler = ctx.clone();
    search.connect_search_changed(move |entry| handler.on_search(entry.text().trim()));

    ctx.set_info(text::SHARE_LOADING);
    let href = ctx.href.clone();
    ctx.run(
        true,
        move |connection| async move { sync::load_shares(&connection, &href).await },
        |ctx, result| ctx.show(result),
    );
    dialog.present(Some(parent));
}

impl Ctx {
    /// Run one server step off the GTK thread. The first call fetches the
    /// password. `busy` greys the dialog while it runs (a search must not, or
    /// the entry loses focus). `done` runs on the GTK thread.
    fn run<T, Fut>(
        self: &Rc<Self>,
        busy: bool,
        op: impl FnOnce(Connection) -> Fut + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Result<T, ShareFailure>) + 'static,
    ) where
        T: Send + 'static,
        Fut: Future<Output = Result<T, ShareFailure>> + Send + 'static,
    {
        let cached = self.connection.borrow().clone();
        let account = self.account.clone();
        let ctx = self.clone();
        if busy {
            self.set_busy(true);
        }
        accounts::spawn_off_main(
            async move {
                let connection = match cached {
                    Some(connection) => connection,
                    None => {
                        let (server_url, username, password) = prepare_account(account).await?;
                        Connection {
                            server_url,
                            username,
                            password,
                        }
                    }
                };
                let outcome = op(connection.clone()).await;
                Ok((connection, outcome))
            },
            move |result| {
                if busy {
                    ctx.set_busy(false);
                }
                match result {
                    Ok((connection, outcome)) => {
                        *ctx.connection.borrow_mut() = Some(connection);
                        done(&ctx, outcome);
                    }
                    Err(detail) => done(
                        &ctx,
                        Err(ShareFailure {
                            kind: ShareFailureKind::Other,
                            detail,
                        }),
                    ),
                }
            },
        );
    }

    fn set_busy(&self, busy: bool) {
        self.busy.set(busy);
        self.page.set_sensitive(!busy);
    }

    fn set_info(&self, message: &str) {
        self.banner.set_title(message);
        self.banner.set_revealed(true);
    }

    fn clear_message(&self) {
        self.banner.set_revealed(false);
    }

    fn fail(&self, failure: &ShareFailure) {
        self.set_info(&text::share_failure(failure));
    }

    /// Show the shares the server reported, or why it could not.
    fn show(self: &Rc<Self>, result: Result<Invite, ShareFailure>) {
        match result {
            Ok(invite) => {
                self.clear_message();
                self.render_shares(invite.sharees);
            }
            Err(failure) => self.fail(&failure),
        }
    }

    fn render_shares(self: &Rc<Self>, sharees: Vec<Sharee>) {
        for row in self.shared_rows.borrow_mut().drain(..) {
            self.shared.remove(&row);
        }
        let mut rows = Vec::new();
        if sharees.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title(text::SHARE_NOBODY);
            row.add_css_class("dim-label");
            self.shared.add(&row);
            rows.push(row.upcast::<gtk::Widget>());
        }
        for sharee in &sharees {
            let row = self.sharee_row(sharee);
            self.shared.add(&row);
            rows.push(row.upcast::<gtk::Widget>());
        }
        *self.shared_rows.borrow_mut() = rows;
        *self.sharees.borrow_mut() = sharees;
        // Someone who was just added is no longer a search hit.
        self.on_search(self.search.text().trim());
    }

    fn sharee_row(self: &Rc<Self>, sharee: &Sharee) -> adw::ActionRow {
        let row = adw::ActionRow::new();
        row.set_title(&glib_escape(&sharee.name));
        row.set_subtitle(text::share_kind(sharee.kind));
        row.set_title_lines(2);

        let access = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        access.add_css_class("linked");
        access.set_valign(gtk::Align::Center);
        let read = gtk::ToggleButton::with_label(text::SHARE_READ);
        let write = gtk::ToggleButton::with_label(text::SHARE_WRITE);
        write.set_group(Some(&read));
        match sharee.access {
            Access::Read => read.set_active(true),
            Access::ReadWrite => write.set_active(true),
        }
        for (button, wanted) in [(&read, Access::Read), (&write, Access::ReadWrite)] {
            let ctx = self.clone();
            let href = sharee.href.clone();
            let current = sharee.access;
            button.connect_toggled(move |button| {
                if button.is_active() && current != wanted {
                    ctx.change(&href, wanted);
                }
            });
            access.append(button);
        }
        row.add_suffix(&access);

        let remove = gtk::Button::from_icon_name("user-trash-symbolic");
        remove.add_css_class("flat");
        remove.set_valign(gtk::Align::Center);
        remove.set_tooltip_text(Some(text::SHARE_REMOVE));
        let ctx = self.clone();
        let href = sharee.href.clone();
        remove.connect_clicked(move |_| ctx.remove(&href));
        row.add_suffix(&remove);
        row
    }

    fn change(self: &Rc<Self>, principal: &str, access: Access) {
        let list = self.href.clone();
        let principal = principal.to_string();
        self.run(
            true,
            move |connection| async move {
                sync::grant(&connection, &list, &principal, access).await
            },
            |ctx, result| ctx.show(result),
        );
    }

    fn remove(self: &Rc<Self>, principal: &str) {
        let list = self.href.clone();
        let principal = principal.to_string();
        self.run(
            true,
            move |connection| async move { sync::revoke(&connection, &list, &principal).await },
            |ctx, result| ctx.show(result),
        );
    }

    fn on_search(self: &Rc<Self>, query: &str) {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.clear_results();
        if query.is_empty() {
            return;
        }
        self.results.set_description(Some(text::SHARE_SEARCHING));
        let list = self.href.clone();
        let query = query.to_string();
        self.run(
            false,
            move |connection| async move { sync::search_sharees(&connection, &list, &query).await },
            move |ctx, result| {
                // A newer keystroke has already replaced this search.
                if ctx.generation.get() != generation {
                    return;
                }
                ctx.results.set_description(None);
                match result {
                    Ok(found) => ctx.render_results(found),
                    Err(failure) => ctx.fail(&failure),
                }
            },
        );
    }

    fn clear_results(&self) {
        self.results.set_description(None);
        for row in self.result_rows.borrow_mut().drain(..) {
            self.results.remove(&row);
        }
    }

    fn render_results(self: &Rc<Self>, found: Vec<Candidate>) {
        self.clear_results();
        let shared = self.sharees.borrow().clone();
        let fresh: Vec<Candidate> = found
            .into_iter()
            .filter(|candidate| {
                !shared
                    .iter()
                    .any(|sharee| same_principal(&sharee.href, &candidate.href()))
            })
            .collect();
        let mut rows = Vec::new();
        if fresh.is_empty() {
            let row = adw::ActionRow::new();
            row.set_title(text::SHARE_NO_RESULTS);
            row.add_css_class("dim-label");
            self.results.add(&row);
            rows.push(row.upcast::<gtk::Widget>());
        }
        for candidate in fresh {
            let row = adw::ActionRow::new();
            row.set_title(&glib_escape(&candidate.label));
            row.set_subtitle(&format!(
                "{} · {}",
                text::share_kind(candidate.kind),
                text::SHARE_TAP_TO_ADD
            ));
            row.set_activatable(true);
            row.add_suffix(&gtk::Image::from_icon_name("list-add-symbolic"));
            let ctx = self.clone();
            let principal = candidate.href();
            row.connect_activated(move |_| {
                // The search box is for the next person.
                ctx.search.set_text("");
                ctx.change(&principal, Access::Read);
            });
            self.results.add(&row);
            rows.push(row.upcast::<gtk::Widget>());
        }
        *self.result_rows.borrow_mut() = rows;
    }
}

/// `principal:principals/users/bob` and the same with a different percent
/// encoding are one person.
fn same_principal(a: &str, b: &str) -> bool {
    sync::sharing::same_principal(a, b)
}

/// AdwActionRow reads its title as Pango markup.
fn glib_escape(text: &str) -> String {
    gtk::glib::markup_escape_text(text).to_string()
}
