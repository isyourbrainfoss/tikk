// SPDX-License-Identifier: GPL-3.0-or-later
//! Adaptive shell. Under 600px the sidebar collapses into a navigation page.
//! Quick add stays at the bottom on a phone and above the list on a desktop.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::accounts::{self, GoaList};
use crate::store::{Account, AccountKind, Store};
use crate::sync::{self, Command, Event, SyncFailure, SyncReport, SyncScope};

use super::accounts as accounts_ui;
use super::list_page::{self, ListPage};
use super::nav::{SelectionSource, opens_content};
use super::settings;
use super::share_dialog;
use super::stores_dialog;
use super::text;
use crate::view::{ListView, SortMode};

pub struct Window {
    window: adw::ApplicationWindow,
    split: adw::NavigationSplitView,
    content_page: adw::NavigationPage,
    list_page: ListPage,
    lists: gtk::ListBox,
    store: Arc<Mutex<Store>>,
    sync: sync::Handle,
    sync_again: Rc<Cell<bool>>,
    reloading: Rc<Cell<bool>>,
    stack: gtk::Stack,
    chrome: SyncChrome,
    sync_timer: Rc<RefCell<Option<glib::SourceId>>>,
    content_menu: gtk::MenuButton,
}

impl Window {
    pub fn new(app: &adw::Application, store: Arc<Mutex<Store>>) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Tikk")
            .default_width(800)
            .default_height(600)
            .build();
        if let Some((width, height)) = capture_size() {
            window.set_default_size(width, height);
        }

        let chrome = SyncChrome::new();

        let overlay = adw::ToastOverlay::new();
        let sync = sync::Handle::spawn();
        let sync_again = Rc::new(Cell::new(false));
        let reloading = Rc::new(Cell::new(false));
        let sync_timer = Rc::new(RefCell::new(None));
        let sync_generation = Rc::new(Cell::new(0u32));

        let shell = Rc::new(RefCell::new(None::<WindowParts>));
        let shell_for_edit = shell.clone();
        let on_edit: Rc<dyn Fn()> = Rc::new(move || {
            let generation = sync_generation.get().wrapping_add(1);
            sync_generation.set(generation);
            let shell = shell_for_edit.clone();
            let generation_slot = sync_generation.clone();
            glib::timeout_add_local(Duration::from_secs(3), move || {
                if generation_slot.get() == generation {
                    if let Some(parts) = shell.borrow().as_ref() {
                        parts.sync_if(sync::SyncReason::Edit);
                    }
                }
                glib::ControlFlow::Break
            });
        });

        let list_page = ListPage::new(store.clone(), &overlay, on_edit);
        let lists = gtk::ListBox::new();
        lists.set_selection_mode(gtk::SelectionMode::Single);
        lists.set_activate_on_single_click(false);
        lists.add_css_class("navigation-sidebar");

        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.set_title_widget(Some(&chrome.sidebar_heading));
        let new_list = gtk::Button::from_icon_name("list-add-symbolic");
        new_list.set_tooltip_text(Some(text::NEW_LIST));
        sidebar_header.pack_start(&new_list);
        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("view-more-symbolic");
        menu_button.set_menu_model(Some(&app_menu()));
        menu_button.set_primary(true);
        menu_button.set_tooltip_text(Some(text::MENU));
        sidebar_header.pack_end(&menu_button);

        let lists_scroll = gtk::ScrolledWindow::new();
        lists_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        lists_scroll.set_vexpand(true);
        lists_scroll.set_child(Some(&lists));
        let sidebar_overlay = gtk::Overlay::new();
        sidebar_overlay.set_child(Some(&lists_scroll));
        let sidebar_toolbar = adw::ToolbarView::new();
        sidebar_toolbar.add_top_bar(&sidebar_header);
        sidebar_toolbar.set_content(Some(&sidebar_overlay));
        let sidebar_page = adw::NavigationPage::new(&sidebar_toolbar, text::LISTS);

        let content_header = adw::HeaderBar::new();
        content_header.set_title_widget(Some(&chrome.content_heading));
        let content_menu = gtk::MenuButton::new();
        content_menu.set_icon_name("view-more-symbolic");
        content_menu.set_tooltip_text(Some(text::MENU));
        content_menu.set_primary(true);
        let content_popover = gtk::Popover::new();
        content_menu.set_popover(Some(&content_popover));
        content_header.pack_end(&content_menu);

        let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content_box.append(&list_page.top_bar);
        content_box.append(&list_page.scrolled);
        let content_overlay = gtk::Overlay::new();
        content_overlay.set_child(Some(&content_box));
        chrome.content_banner.set_valign(gtk::Align::Start);
        content_overlay.add_overlay(&chrome.content_banner);
        let content_toolbar = adw::ToolbarView::new();
        content_toolbar.add_top_bar(&content_header);
        content_toolbar.add_bottom_bar(&list_page.bottom_bar);
        content_toolbar.set_content(Some(&content_overlay));
        let content_page = adw::NavigationPage::new(&content_toolbar, text::TASKS);

        let split = adw::NavigationSplitView::new();
        split.set_sidebar(Some(&sidebar_page));
        split.set_content(Some(&content_page));
        split.set_vexpand(true);

        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
            adw::BreakpointConditionLengthType::MaxWidth,
            600.0,
            adw::LengthUnit::Sp,
        ));
        breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(breakpoint);

        let (empty, empty_new_list, empty_add_account) = empty_page();
        let stack = gtk::Stack::new();
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&split, Some("main"));
        stack.set_visible_child_name("main");
        overlay.set_child(Some(&stack));
        window.set_content(Some(&overlay));

        let parts = Window {
            window: window.clone(),
            split: split.clone(),
            content_page: content_page.clone(),
            list_page: list_page.clone(),
            lists: lists.clone(),
            store: store.clone(),
            sync,
            sync_again: sync_again.clone(),
            reloading: reloading.clone(),
            stack: stack.clone(),
            chrome: chrome.clone(),
            sync_timer: sync_timer.clone(),
            content_menu: content_menu.clone(),
        };

        let holder = parts.clone_handle();
        *shell.borrow_mut() = Some(holder);

        let ui = parts.clone_handle();
        chrome
            .content_banner
            .connect_button_clicked(move |_| ui.show_issue_details());

        let ui = parts.clone_handle();
        lists.connect_row_selected(move |_, row| {
            let Some(row) = row else {
                return;
            };
            let index = row.index();
            if index < 0 {
                return;
            }
            ui.apply_index(index as usize);
        });
        let ui = parts.clone_handle();
        lists.connect_row_activated(move |_, _| {
            ui.reveal_tasks(SelectionSource::UserActivate);
        });

        let ui = parts.clone_handle();
        new_list.connect_clicked(move |_| ui.prompt_new_list());
        let ui = parts.clone_handle();
        content_menu.connect_notify_local(Some("active"), move |button, _| {
            if button.is_active() {
                ui.fill_content_menu(&content_popover);
            }
        });
        let empty_ui = parts.clone_handle();
        empty_new_list.connect_clicked(move |_| empty_ui.prompt_new_list());
        let empty_ui = parts.clone_handle();
        empty_add_account.connect_clicked(move |_| empty_ui.open_accounts());

        let phone_page = list_page.clone();
        split.connect_collapsed_notify(move |split| {
            phone_page.set_phone(split.is_collapsed());
        });
        list_page.set_phone(split.is_collapsed());

        install_actions(&parts);
        // Open the list that was open last. The lists are local rows, so they
        // are there before the first frame and nothing flashes. A list that is
        // gone gives None, and the app starts on the list overview as before.
        let last = with_store(&store, |db| db.last_list_id().ok().flatten());
        parts.reload_lists(last);
        if last.is_some() {
            parts.split.set_show_content(true);
        }
        parts.start_sync_timer();
        // A capture forces the status line itself. The startup sync would
        // replace that a second later, and with no account it clears it.
        if std::env::var_os("TIKK_CAPTURE").is_none() {
            glib::timeout_add_local_once(Duration::from_secs(1), {
                let ui = parts.clone_handle();
                move || ui.sync_if(sync::SyncReason::Startup)
            });
        }

        if std::env::var("TIKK_CAPTURE").is_ok() {
            schedule_capture(&parts);
        }
        parts
    }

    pub fn present(&self) {
        self.window.present();
    }

    fn clone_handle(&self) -> WindowParts {
        WindowParts {
            window: self.window.clone(),
            split: self.split.clone(),
            content_page: self.content_page.clone(),
            list_page: self.list_page.clone(),
            lists: self.lists.clone(),
            store: self.store.clone(),
            sync_commands: self.sync.command_sender(),
            sync_events: self.sync.event_receiver(),
            sync_again: self.sync_again.clone(),
            reloading: self.reloading.clone(),
            stack: self.stack.clone(),
            chrome: self.chrome.clone(),
            sync_timer: self.sync_timer.clone(),
            content_menu: self.content_menu.clone(),
        }
    }

    fn reload_lists(&self, select: Option<i64>) {
        self.clone_handle().reload_lists(select);
    }

    fn start_sync_timer(&self) {
        self.clone_handle().restart_sync_timer();
        let ui = self.clone_handle();
        glib::timeout_add_local(Duration::from_millis(400), move || {
            ui.poll_sync();
            glib::ControlFlow::Continue
        });
        let ui = self.clone_handle();
        glib::timeout_add_local(Duration::from_secs(60), move || {
            ui.refresh_sync_age();
            glib::ControlFlow::Continue
        });
    }
}

/// Widgets the callbacks share. The sync handle's channels are cloned so this
/// stays `Clone` without sharing the worker thread.
#[derive(Clone)]
struct WindowParts {
    window: adw::ApplicationWindow,
    split: adw::NavigationSplitView,
    content_page: adw::NavigationPage,
    list_page: ListPage,
    lists: gtk::ListBox,
    store: Arc<Mutex<Store>>,
    sync_commands: async_channel::Sender<Command>,
    sync_events: async_channel::Receiver<Event>,
    sync_again: Rc<Cell<bool>>,
    reloading: Rc<Cell<bool>>,
    stack: gtk::Stack,
    chrome: SyncChrome,
    sync_timer: Rc<RefCell<Option<glib::SourceId>>>,
    content_menu: gtk::MenuButton,
}

impl WindowParts {
    fn reload_lists(&self, select: Option<i64>) {
        // The sidebar is rebuilt here. Re-selecting a row is not the user
        // opening a list, so it must not change the remembered list.
        self.reloading.set(true);
        self.rebuild_sidebar(select);
        self.reloading.set(false);
    }

    fn rebuild_sidebar(&self, select: Option<i64>) {
        while let Some(child) = self.lists.first_child() {
            self.lists.remove(&child);
        }
        let lists = with_store(&self.store, |db| db.lists().unwrap_or_default());
        if lists.is_empty() {
            self.stack.set_visible_child_name("empty");
            self.set_content_heading(text::TASKS);
            self.list_page.show_list(None);
            self.chrome.open_list.set(None);
            self.chrome.render();
            return;
        }
        self.stack.set_visible_child_name("main");
        let mut selected = select.unwrap_or(lists[0].id);
        if !lists.iter().any(|list| list.id == selected) {
            selected = lists[0].id;
        }
        for list in &lists {
            let count = with_store(&self.store, |db| db.open_count(list.id).unwrap_or(0));
            let failed = self
                .chrome
                .scope
                .borrow()
                .issue(list.id)
                .map(|issue| issue.kind);
            let row = self.sidebar_row(list, count, failed);
            self.lists.append(&row);
            if list.id == selected {
                self.lists.select_row(Some(&row));
            }
        }
    }

    fn sidebar_row(
        &self,
        list: &crate::store::List,
        count: i64,
        failed: Option<sync::FailureKind>,
    ) -> gtk::ListBoxRow {
        let list_id = list.id;
        let name = list.display_name.as_str();
        let row = gtk::ListBoxRow::new();
        row.add_css_class("list-row");
        let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let labels = gtk::Box::new(gtk::Orientation::Vertical, 0);
        labels.set_hexpand(true);
        let title = gtk::Label::new(Some(name));
        title.set_halign(gtk::Align::Start);
        title.add_css_class("sidebar-title");
        let subtitle_text = if list.read_only {
            format!("{} · {}", text::open_count(count), text::READ_ONLY_BADGE)
        } else {
            text::open_count(count)
        };
        let subtitle = gtk::Label::new(Some(&subtitle_text));
        subtitle.set_halign(gtk::Align::Start);
        subtitle.add_css_class("dim-label");
        let title_line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        title_line.append(&title);
        if list.read_only {
            let lock = gtk::Image::from_icon_name("changes-prevent-symbolic");
            lock.add_css_class("dim-label");
            lock.set_tooltip_text(Some(text::READ_ONLY_BADGE));
            title_line.append(&lock);
        }
        if let Some(kind) = failed {
            let warn = gtk::Image::from_icon_name("dialog-warning-symbolic");
            warn.add_css_class("warning");
            warn.set_tooltip_text(Some(text::issue_short(kind)));
            title_line.append(&warn);
        }
        labels.append(&title_line);
        labels.append(&subtitle);
        let menu = gtk::Button::from_icon_name("view-more-symbolic");
        menu.add_css_class("flat");
        menu.set_tooltip_text(Some(text::LIST_MENU));
        let ui = self.clone();
        menu.connect_clicked(move |button| ui.popup_list_menu(button.upcast_ref(), list_id));
        let click = gtk::GestureClick::new();
        click.set_button(1);
        let ui = self.clone();
        let row_for_click = row.clone();
        click.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            ui.lists.select_row(Some(&row_for_click));
            ui.reveal_tasks(SelectionSource::UserActivate);
        });
        labels.add_controller(click);
        box_.append(&labels);
        box_.append(&menu);
        row.set_child(Some(&box_));
        row
    }

    fn apply_index(&self, index: usize) {
        let lists = with_store(&self.store, |db| db.lists().unwrap_or_default());
        let Some(list) = lists.get(index) else {
            return;
        };
        self.set_content_heading(&list.display_name);
        self.list_page.show_list(Some(list.id));
        self.chrome.open_list.set(Some(list.id));
        self.chrome.render();
        if !self.reloading.get() {
            self.remember_list(list.id);
        }
    }

    /// Local only: the `settings` table, never CalDAV.
    fn remember_list(&self, id: i64) {
        with_store(&self.store, |db| {
            let _ = db.set_last_list_id(id);
        });
    }

    fn set_content_heading(&self, title: &str) {
        self.content_page.set_title(title);
        self.chrome.content_title.set_label(title);
    }

    fn reveal_tasks(&self, source: SelectionSource) {
        if opens_content(self.split.is_collapsed(), source) {
            self.split.set_show_content(true);
        }
        if source == SelectionSource::UserActivate {
            if let Some(id) = self.current_list() {
                self.remember_list(id);
            }
        }
    }

    fn popup_list_menu(&self, parent: &gtk::Widget, list_id: i64) {
        let popover = gtk::Popover::new();
        popover.set_parent(parent);
        self.fill_list_menu(&popover, list_id, false);
        popover.connect_closed(|popover| {
            popover.unparent();
        });
        popover.popup();
    }

    /// List actions, then the app actions, in the single content-header menu.
    /// Rebuilt each time the menu opens so Show completed and Move to account
    /// match the list that is on screen.
    fn fill_content_menu(&self, popover: &gtk::Popover) {
        if let Some(id) = self.current_list() {
            self.fill_list_menu(popover, id, true);
        } else {
            let box_ = menu_box();
            self.append_app_actions(&box_, popover);
            popover.set_child(Some(&box_));
        }
    }

    fn fill_list_menu(&self, popover: &gtk::Popover, list_id: i64, include_app: bool) {
        let Some(list) = with_store(&self.store, |db| db.list(list_id).ok()) else {
            return;
        };
        let box_ = menu_box();

        if !list.read_only {
            let ui = self.clone();
            let pop = popover.clone();
            box_.append(&menu_button(text::RENAME, move |_| {
                pop.popdown();
                ui.prompt_rename(list_id);
            }));
        }

        let show = gtk::CheckButton::with_label(text::SHOW_COMPLETED);
        let showing = if self.list_page.list_id() == Some(list_id) {
            self.list_page.show_completed()
        } else {
            list.show_completed
        };
        show.set_active(showing);
        let ui = self.clone();
        show.connect_toggled(move |check| {
            if ui.list_page.list_id() == Some(list_id) {
                ui.list_page.set_show_completed(check.is_active());
            } else {
                with_store(&ui.store, |db| {
                    let _ = db.set_show_completed(list_id, check.is_active());
                });
            }
        });
        box_.append(&show);

        if !list.read_only {
            let ui = self.clone();
            let pop = popover.clone();
            box_.append(&menu_button(text::SORT_BY_STORE, move |_| {
                pop.popdown();
                ui.prompt_sort(list_id);
            }));
        }

        let ui = self.clone();
        let pop = popover.clone();
        box_.append(&menu_button(text::VIEW, move |_| {
            pop.popdown();
            ui.prompt_view(list_id);
        }));

        // Only the owner can share. A list shared with you, read-only or not,
        // belongs to someone else and has no share item.
        if list.owned && !list.read_only {
            let ui = self.clone();
            let pop = popover.clone();
            box_.append(&menu_button(text::SHARE_LIST, move |_| {
                pop.popdown();
                ui.prompt_share(list_id);
            }));
        }

        if list.href.is_none() {
            let ui = self.clone();
            let pop = popover.clone();
            box_.append(&menu_button(text::MOVE_TO_ACCOUNT, move |_| {
                pop.popdown();
                ui.prompt_move(list_id);
            }));
        } else {
            let note = gtk::Label::new(Some(text::ALREADY_ON_SERVER));
            note.set_wrap(true);
            note.add_css_class("dim-label");
            note.set_margin_top(6);
            note.set_margin_bottom(6);
            box_.append(&note);
        }

        let ui = self.clone();
        let pop = popover.clone();
        let delete = menu_button(text::DELETE, move |_| {
            pop.popdown();
            ui.prompt_delete(list_id);
        });
        delete.add_css_class("destructive-action");
        box_.append(&delete);

        if include_app {
            let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
            sep.set_margin_top(4);
            sep.set_margin_bottom(4);
            box_.append(&sep);
            self.append_app_actions(&box_, popover);
        }

        popover.set_child(Some(&box_));
    }

    fn append_app_actions(&self, box_: &gtk::Box, popover: &gtk::Popover) {
        box_.append(&app_item(self, popover, text::NEW_LIST, |ui| {
            ui.prompt_new_list();
        }));
        box_.append(&app_item(self, popover, text::ACCOUNTS, |ui| {
            ui.open_accounts();
        }));
        box_.append(&app_item(self, popover, text::STORES, |ui| {
            stores_dialog::present(ui.window.upcast_ref(), ui.store.clone());
        }));
        box_.append(&app_item(self, popover, text::SYNC, |ui| {
            ui.sync_if(sync::SyncReason::Button);
        }));
        box_.append(&app_item(self, popover, text::SETTINGS, |ui| {
            ui.open_settings();
        }));
    }

    fn prompt_new_list(&self) {
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some(text::NAME));
        let accounts = with_store(&self.store, |db| db.accounts().unwrap_or_default());
        let dialog = adw::AlertDialog::new(Some(text::NEW_LIST), Some(text::NEW_LIST_BODY));
        // With an account, ask where the list goes. The first account is the
        // default, as before. A list on an account is created on the server
        // by the next sync (a queued MKCALENDAR), so it works offline.
        let mut choice = None;
        if accounts.is_empty() {
            dialog.set_extra_child(Some(&entry));
        } else {
            let mut labels: Vec<String> = accounts.iter().map(account_label).collect();
            labels.push(text::NEW_LIST_LOCAL.to_string());
            let (choices, index) = choice_list(&labels, 0);
            let column = gtk::Box::new(gtk::Orientation::Vertical, 12);
            column.append(&entry);
            let where_ = gtk::Label::new(Some(text::NEW_LIST_WHERE));
            where_.set_halign(gtk::Align::Start);
            where_.add_css_class("dim-label");
            column.append(&where_);
            column.append(&choices);
            dialog.set_extra_child(Some(&column));
            choice = Some(index);
        }
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("add", text::ADD);
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        let ui = self.clone();
        let entry_for_dialog = entry.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "add" {
                let name = entry_for_dialog.text().trim().to_string();
                if !name.is_empty() {
                    let account = choice
                        .as_ref()
                        .and_then(|index| accounts.get(index.get() as usize))
                        .map(|account| account.id);
                    ui.create_list(&name, account);
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    fn create_list(&self, name: &str, account: Option<i64>) {
        let id = with_store(&self.store, |db| db.create_list(name, account).ok());
        if let Some(id) = id {
            self.reload_lists(Some(id));
            self.sync_if(sync::SyncReason::Edit);
        }
    }

    /// «Del liste…». A list that is not on a server yet cannot be shared, and
    /// says what to do first.
    fn prompt_share(&self, list_id: i64) {
        let Some(list) = with_store(&self.store, |db| db.list(list_id).ok()) else {
            return;
        };
        if list.account_id.is_none() {
            let dialog =
                adw::AlertDialog::new(Some(text::SHARE_LOCAL_TITLE), Some(text::SHARE_LOCAL_BODY));
            dialog.add_response("cancel", text::CANCEL);
            dialog.add_response("move", text::MOVE_TO_ACCOUNT);
            dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
            let ui = self.clone();
            dialog.connect_response(None, move |dialog, response| {
                if response == "move" {
                    ui.prompt_move(list_id);
                }
                dialog.close();
            });
            dialog.present(Some(&self.window));
            return;
        }
        if list.href.is_none() {
            let dialog = adw::AlertDialog::new(
                Some(text::SHARE_NOT_ON_SERVER_TITLE),
                Some(text::SHARE_NOT_ON_SERVER_BODY),
            );
            dialog.add_response("cancel", text::CANCEL);
            dialog.add_response("sync", text::SYNC);
            dialog.set_response_appearance("sync", adw::ResponseAppearance::Suggested);
            let ui = self.clone();
            dialog.connect_response(None, move |dialog, response| {
                if response == "sync" {
                    ui.sync_if(sync::SyncReason::Button);
                }
                dialog.close();
            });
            dialog.present(Some(&self.window));
            return;
        }
        share_dialog::present(self.window.upcast_ref(), self.store.clone(), list_id);
    }

    fn prompt_rename(&self, id: i64) {
        let current = with_store(&self.store, |db| {
            db.list(id).ok().map(|list| list.display_name)
        });
        let Some(current) = current else {
            return;
        };
        let entry = gtk::Entry::new();
        entry.set_text(&current);
        let dialog = adw::AlertDialog::new(Some(text::RENAME_LIST), None);
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("rename", text::RENAME);
        dialog.set_default_response(Some("rename"));
        let ui = self.clone();
        let entry_for_dialog = entry.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "rename" {
                let name = entry_for_dialog.text().trim().to_string();
                if !name.is_empty() {
                    with_store(&ui.store, |db| {
                        let _ = db.rename_list(id, &name);
                    });
                    ui.reload_lists(Some(id));
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    fn prompt_delete(&self, id: i64) {
        let synced = with_store(&self.store, |db| {
            db.list(id).ok().and_then(|list| list.href).is_some()
        });
        let body = if synced {
            text::DELETE_LIST_SYNCED
        } else {
            text::DELETE_LIST_LOCAL
        };
        let dialog = adw::AlertDialog::new(Some(text::DELETE_LIST_TITLE), Some(body));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("delete", text::DELETE);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let ui = self.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "delete" {
                with_store(&ui.store, |db| {
                    let _ = db.delete_list(id);
                });
                ui.chrome.scope.borrow_mut().forget(id);
                ui.reload_lists(None);
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    /// Grouping on or off, and the sort mode, for one list.
    fn prompt_view(&self, list_id: i64) {
        let open_here = self.list_page.list_id() == Some(list_id);
        let current = if open_here {
            self.list_page.view()
        } else {
            with_store(&self.store, |db| list_page::saved_view(db, list_id))
        };
        let group = gtk::Switch::new();
        group.set_active(current.group);
        group.set_valign(gtk::Align::Center);
        let group_label = gtk::Label::new(Some(text::GROUP_BY_CATEGORY));
        group_label.set_hexpand(true);
        group_label.set_halign(gtk::Align::Start);
        let group_row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        group_row.append(&group_label);
        group_row.append(&group);
        let labels: Vec<String> = SortMode::ALL
            .iter()
            .map(|mode| sort_mode_label(*mode).to_string())
            .collect();
        let selected = SortMode::ALL
            .iter()
            .position(|mode| *mode == current.sort)
            .unwrap_or(0);
        let (choices, index) = choice_list(&labels, selected);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.append(&group_row);
        body.append(&choices);
        let dialog = adw::AlertDialog::new(Some(text::VIEW_TITLE), Some(text::VIEW_BODY));
        dialog.set_extra_child(Some(&body));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("apply", text::APPLY);
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("apply"));
        let ui = self.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "apply" {
                let sort = SortMode::ALL
                    .get(index.get() as usize)
                    .copied()
                    .unwrap_or(SortMode::Manual);
                let view = ListView {
                    group: group.is_active(),
                    sort,
                };
                if ui.list_page.list_id() == Some(list_id) {
                    ui.list_page.set_view(view);
                } else {
                    with_store(&ui.store, |db| {
                        let _ = db.set_list_view(list_id, view);
                    });
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    fn prompt_sort(&self, list_id: i64) {
        let (names, current) = with_store(&self.store, |db| {
            let names: Vec<String> = db
                .layouts()
                .unwrap_or_default()
                .into_iter()
                .map(|layout| layout.name)
                .collect();
            let current = db.list(list_id).ok().and_then(|list| list.store_name);
            (names, current)
        });
        if names.is_empty() {
            return;
        }
        let selected = current
            .as_ref()
            .and_then(|name| names.iter().position(|item| item == name))
            .unwrap_or(0);
        let (choices, index) = choice_list(&names, selected);
        let dialog = adw::AlertDialog::new(Some(text::SORT_BY_STORE), Some(text::SORT_BODY));
        dialog.set_extra_child(Some(&choices));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("sort", text::SORT);
        dialog.set_response_appearance("sort", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("sort"));
        let ui = self.clone();
        let names_for_dialog = names.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "sort" {
                let index = index.get() as usize;
                if let Some(name) = names_for_dialog.get(index) {
                    if ui.list_page.list_id() != Some(list_id) {
                        ui.list_page.show_list(Some(list_id));
                    }
                    ui.list_page.sort_by_store(name);
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    fn prompt_move(&self, list_id: i64) {
        let accounts = with_store(&self.store, |db| db.accounts().unwrap_or_default());
        if accounts.is_empty() {
            self.show_error(text::NO_ACCOUNT_YET);
            self.open_accounts();
            return;
        }
        let labels: Vec<String> = accounts.iter().map(account_label).collect();
        let (choices, index) = choice_list(&labels, 0);
        let dialog = adw::AlertDialog::new(Some(text::MOVE_TO_ACCOUNT), Some(text::PICK_ACCOUNT));
        dialog.set_extra_child(Some(&choices));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("move", text::MOVE);
        dialog.set_response_appearance("move", adw::ResponseAppearance::Suggested);
        let ui = self.clone();
        let ids: Vec<i64> = accounts.iter().map(|account| account.id).collect();
        dialog.connect_response(None, move |dialog, response| {
            if response == "move" {
                let index = index.get() as usize;
                if let Some(account_id) = ids.get(index) {
                    let attached =
                        with_store(&ui.store, |db| db.attach_account(list_id, *account_id));
                    match attached {
                        Ok(()) => ui.sync_if(sync::SyncReason::ListAttached),
                        Err(err) => ui.show_error(&err.to_string()),
                    }
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    fn current_list(&self) -> Option<i64> {
        let row = self.lists.selected_row()?;
        let index = row.index();
        if index < 0 {
            return None;
        }
        with_store(&self.store, |db| {
            db.lists()
                .ok()
                .and_then(|lists| lists.get(index as usize).map(|list| list.id))
        })
    }

    fn open_accounts(&self) {
        let ui = self.clone();
        accounts_ui::present(
            self.window.upcast_ref(),
            self.store.clone(),
            Rc::new(move |reason| {
                let selected = ui.current_list().or(ui.list_page.list_id());
                ui.reload_lists(selected);
                ui.sync_if(reason);
            }),
        );
    }

    fn interval_secs(&self) -> u64 {
        with_store(&self.store, |db| {
            db.sync_interval_secs()
                .unwrap_or(crate::store::DEFAULT_SYNC_INTERVAL_SECS)
        })
    }

    fn sync_if(&self, reason: sync::SyncReason) {
        if sync::should_sync(reason, self.interval_secs()) {
            self.request_sync();
        }
    }

    fn restart_sync_timer(&self) {
        if let Some(id) = self.sync_timer.borrow_mut().take() {
            id.remove();
        }
        let secs = self.interval_secs();
        if !sync::should_sync(sync::SyncReason::Interval, secs) {
            return;
        }
        let ui = self.clone();
        let id = glib::timeout_add_local(Duration::from_secs(secs), move || {
            ui.poll_sync();
            ui.sync_if(sync::SyncReason::Interval);
            glib::ControlFlow::Continue
        });
        *self.sync_timer.borrow_mut() = Some(id);
    }

    fn open_settings(&self) {
        let ui = self.clone();
        settings::present(
            self.window.upcast_ref(),
            self.store.clone(),
            Rc::new(move || ui.restart_sync_timer()),
        );
    }

    fn request_sync(&self) {
        if self.chrome.preparing.get()
            || self.chrome.pending.get() > 0
            || !self.sync_commands.is_empty()
        {
            self.sync_again.set(true);
            return;
        }
        let accounts = with_store(&self.store, |db| db.accounts().unwrap_or_default());
        if accounts.is_empty() {
            self.chrome.set_syncing(false);
            return;
        }
        self.chrome.preparing.set(true);
        self.chrome.set_syncing(true);
        let ui = self.clone();
        accounts::spawn_off_main(
            async move {
                let mut prepared = Vec::with_capacity(accounts.len());
                for account in accounts {
                    let id = account.id;
                    prepared.push((id, prepare_account(account).await));
                }
                Ok(prepared)
            },
            move |result| {
                ui.chrome.preparing.set(false);
                match result {
                    Err(err) => {
                        ui.chrome.set_syncing(false);
                        ui.show_error(&err);
                    }
                    Ok(prepared) => ui.send_sync_commands(prepared),
                }
            },
        );
    }

    fn send_sync_commands(&self, prepared: Vec<(i64, Result<PreparedAccount, String>)>) {
        let mut started = 0u32;
        for (account_id, item) in prepared {
            match item {
                Ok((url, username, password)) => {
                    let command = Command::Sync {
                        store: self.store.clone(),
                        account_id,
                        server_url: url,
                        username,
                        password,
                    };
                    if self.sync_commands.try_send(command).is_ok() {
                        started += 1;
                    } else {
                        self.sync_again.set(true);
                    }
                }
                Err(err) => {
                    // Only this account's lists show it. The rest sync on.
                    let ids = self.account_list_ids(Some(account_id));
                    self.chrome
                        .scope
                        .borrow_mut()
                        .apply_failure(&ids, &SyncFailure::other(err));
                }
            }
        }
        self.chrome.pending.set(started);
        if started == 0 && !self.chrome.preparing.get() {
            self.chrome.set_syncing(false);
        }
    }

    fn poll_sync(&self) {
        let mut handled = false;
        while let Ok(event) = self.sync_events.try_recv() {
            handled = true;
            let selected = self.current_list().or(self.list_page.list_id());
            match event {
                Event::Finished { account_id, report } => {
                    let ids = self.account_list_ids(Some(account_id));
                    let now = std::time::Instant::now();
                    self.chrome
                        .scope
                        .borrow_mut()
                        .apply_report(&ids, &report, now);
                    if report.issues.is_empty() {
                        self.chrome.last_ok.set(Some(now));
                    }
                    self.announce_rejections(&report);
                    self.reload_lists(selected);
                }
                Event::Failed {
                    account_id,
                    failure,
                } => {
                    let ids = self.account_list_ids(account_id);
                    self.chrome.scope.borrow_mut().apply_failure(&ids, &failure);
                    self.reload_lists(selected);
                }
            }
            self.chrome.settle_one();
        }
        if handled {
            self.chrome.render();
        }
        if self.sync_again.take()
            && self.sync_commands.is_empty()
            && !self.chrome.preparing.get()
            && self.chrome.pending.get() == 0
        {
            self.request_sync();
        }
    }

    /// The ids of an account's visible lists. `None` means every list.
    fn account_list_ids(&self, account_id: Option<i64>) -> Vec<i64> {
        with_store(&self.store, |db| {
            db.lists()
                .unwrap_or_default()
                .into_iter()
                .filter(|list| account_id.is_none() || list.account_id == account_id)
                .map(|list| list.id)
                .collect()
        })
    }

    /// One toast for each change the server would not take and Tikk undid.
    /// Past a few, one summary, so a long queue does not bury the screen.
    fn announce_rejections(&self, report: &SyncReport) {
        const MAX_TOASTS: usize = 4;
        for rejection in report.rejections.iter().take(MAX_TOASTS) {
            let list = with_store(&self.store, |db| {
                db.list(rejection.list_id)
                    .map(|list| list.display_name)
                    .unwrap_or_default()
            });
            self.list_page.notify(&text::rejected(
                &list,
                &rejection.summary,
                rejection.change,
                rejection.reason,
            ));
        }
        let more = report.rejections.len().saturating_sub(MAX_TOASTS);
        if more > 0 {
            self.list_page.notify(&text::more_rejected(more));
        }
    }

    /// Non-sync messages. Sync problems belong to a list and use the scope.
    fn show_error(&self, message: &str) {
        self.list_page.notify(message);
    }

    fn show_issue_details(&self) {
        let Some(list_id) = self.chrome.open_list.get() else {
            return;
        };
        let Some(issue) = self.chrome.scope.borrow().issue(list_id).cloned() else {
            return;
        };
        let name = with_store(&self.store, |db| {
            db.list(list_id)
                .map(|list| list.display_name)
                .unwrap_or_default()
        });
        let body = format!("{name}\n\n{}", issue.details_text());
        let dialog = adw::AlertDialog::new(Some(text::SYNC_DETAILS_TITLE), Some(&body));
        dialog.add_response("close", text::DISMISS);
        dialog.set_default_response(Some("close"));
        let ui = self.clone();
        dialog.connect_response(None, move |dialog, _| {
            ui.chrome.scope.borrow_mut().dismiss(list_id);
            ui.chrome.render();
            dialog.close();
        });
        dialog.present(Some(&self.window));
    }

    fn refresh_sync_age(&self) {
        self.chrome.render();
    }

    fn select_named(&self, name: &str) {
        let lists = with_store(&self.store, |db| db.lists().unwrap_or_default());
        if let Some(list) = lists
            .iter()
            .find(|list| list.display_name.eq_ignore_ascii_case(name))
        {
            self.reload_lists(Some(list.id));
            if self.window.default_width() < 600 || self.split.is_collapsed() {
                self.split.set_collapsed(true);
                self.split.set_show_content(true);
                self.list_page.set_phone(true);
            }
        }
    }

    fn capture(&self, path: &std::path::Path) -> Result<(), String> {
        let width = self.window.width().max(1);
        let height = self.window.height().max(1);
        let paintable = gtk::WidgetPaintable::new(Some(&self.window));
        let snapshot = gtk::Snapshot::new();
        gtk::gdk::prelude::PaintableExt::snapshot(
            &paintable,
            &snapshot,
            width as f64,
            height as f64,
        );
        self.composite_menu(&snapshot)?;
        let node = snapshot
            .to_node()
            .ok_or_else(|| "empty snapshot".to_string())?;
        let renderer = self
            .window
            .renderer()
            .ok_or_else(|| "window has no renderer".to_string())?;
        let texture = renderer.render_texture(&node, None);
        texture.save_to_png(path).map_err(|err| err.to_string())?;
        Ok(())
    }

    /// A menu popover is its own surface, so a snapshot of the window leaves
    /// it out. Draw it on top when it is open.
    fn composite_menu(&self, snapshot: &gtk::Snapshot) -> Result<(), String> {
        let want = std::env::var("TIKK_CAPTURE_VIEW").ok().as_deref() == Some("menu");
        let Some(popover) = self.content_menu.popover() else {
            if want {
                return Err("content menu has no popover".to_string());
            }
            return Ok(());
        };
        if !popover.is_visible() {
            if want {
                return Err("content menu did not open".to_string());
            }
            return Ok(());
        }
        // On some GTK builds the popover is its own native, so it has no
        // bounds inside the window. Fall back to the menu button, which is.
        let bounds = match popover.compute_bounds(&self.window) {
            Some(bounds) if bounds.width() >= 2.0 && bounds.height() >= 2.0 => bounds,
            _ => self.menu_fallback_bounds(&popover)?,
        };
        let paintable = gtk::WidgetPaintable::new(Some(&popover));
        snapshot.save();
        snapshot.translate(&gtk::graphene::Point::new(bounds.x(), bounds.y()));
        gtk::gdk::prelude::PaintableExt::snapshot(
            &paintable,
            snapshot,
            f64::from(bounds.width()),
            f64::from(bounds.height()),
        );
        snapshot.restore();
        Ok(())
    }

    fn menu_fallback_bounds(&self, popover: &gtk::Popover) -> Result<gtk::graphene::Rect, String> {
        let Some(button) = self.content_menu.compute_bounds(&self.window) else {
            return Err("content menu button has no bounds".to_string());
        };
        let (mut width, mut height) = (popover.width(), popover.height());
        if width < 2 || height < 2 {
            let (_, natural_w, _, _) = popover.measure(gtk::Orientation::Horizontal, -1);
            let (_, natural_h, _, _) =
                popover.measure(gtk::Orientation::Vertical, natural_w.max(1));
            width = natural_w;
            height = natural_h;
        }
        if width < 2 || height < 2 {
            return Err(format!("content menu size is {width}x{height}"));
        }
        let width = width as f32;
        let height = height as f32;
        let x = (button.x() + button.width() - width).max(0.0);
        let mut y = button.y() + button.height();
        let window_h = self.window.height() as f32;
        if y + height > window_h {
            y = (button.y() - height).max(0.0);
        }
        Ok(gtk::graphene::Rect::new(x, y, width, height))
    }

    fn apply_capture_view(&self) {
        let Ok(view) = std::env::var("TIKK_CAPTURE_VIEW") else {
            return;
        };
        match view.as_str() {
            "lists" => {
                self.split.set_show_content(false);
            }
            "lists-synced" => {
                self.split.set_show_content(false);
                self.chrome.mark_synced();
            }
            "syncing" => self.chrome.set_syncing(true),
            "synced" => self.chrome.mark_synced(),
            "error" => {
                // One list failing. The other lists keep their own state.
                if let Some(id) = self.list_page.list_id() {
                    self.chrome.scope.borrow_mut().apply_failure(
                        &[id],
                        &SyncFailure {
                            kind: sync::FailureKind::Unreachable,
                            detail: "error trying to connect: no route to host".into(),
                        },
                    );
                    self.reload_lists(Some(id));
                }
                self.chrome.render();
            }
            "menu" => self.content_menu.popup(),
            "settings" => self.open_settings(),
            "" => {}
            other => {
                eprintln!("tikk: unknown TIKK_CAPTURE_VIEW {other}");
                std::process::exit(1);
            }
        }
    }

    fn ensure_title_fits(&self) {
        let phone = self.window.width() < 600;
        let showing_list = !self.split.is_collapsed() || self.split.shows_content();
        if phone
            && showing_list
            && self.chrome.content_title.text().as_str() == "Handleliste"
            && self.chrome.content_title.layout().is_ellipsized()
        {
            eprintln!("tikk: Handleliste is ellipsized at phone width");
            std::process::exit(1);
        }
    }
}

type PreparedAccount = (String, String, String);

pub(super) async fn prepare_account(account: Account) -> Result<PreparedAccount, String> {
    match account.kind {
        AccountKind::Manual => {
            let url = account
                .server_url
                .clone()
                .ok_or_else(|| text::ACCOUNT_NO_SERVER.to_string())?;
            let username = account
                .username
                .clone()
                .ok_or_else(|| text::ACCOUNT_NO_USERNAME.to_string())?;
            let password = accounts::load_password(account.id).await?;
            Ok((url, username, password))
        }
        AccountKind::Goa => {
            let path = account
                .goa_account_id
                .clone()
                .ok_or_else(|| text::ACCOUNT_NO_GOA.to_string())?;
            let listed = accounts::list_nextcloud().await?;
            let GoaList::Accounts(found) = listed else {
                return Err(text::GOA_MISSING.into());
            };
            let goa = found
                .into_iter()
                .find(|item| item.path == path)
                .ok_or_else(|| text::GOA_GONE.to_string())?;
            let password = accounts::password_for(&goa.path, goa.attention_needed).await?;
            let url = sync::server_base(&goa.uri)
                .map_err(|err| err.to_string())?
                .to_string();
            let username = if goa.identity.is_empty() {
                account.username.unwrap_or_default()
            } else {
                goa.identity
            };
            Ok((url, username, password))
        }
    }
}

fn install_actions(window: &Window) {
    let ui = window.clone_handle();
    let new_list = gio::SimpleAction::new("new-list", None);
    new_list.connect_activate(move |_, _| ui.prompt_new_list());
    window.window.add_action(&new_list);

    let ui = window.clone_handle();
    let rename = gio::SimpleAction::new("rename-list", None);
    rename.connect_activate(move |_, _| {
        if let Some(id) = ui.current_list() {
            ui.prompt_rename(id);
        }
    });
    window.window.add_action(&rename);

    let ui = window.clone_handle();
    let delete = gio::SimpleAction::new("delete-list", None);
    delete.connect_activate(move |_, _| {
        if let Some(id) = ui.current_list() {
            ui.prompt_delete(id);
        }
    });
    window.window.add_action(&delete);

    let ui = window.clone_handle();
    let accounts = gio::SimpleAction::new("accounts", None);
    accounts.connect_activate(move |_, _| ui.open_accounts());
    window.window.add_action(&accounts);

    let ui = window.clone_handle();
    let stores = gio::SimpleAction::new("stores", None);
    stores.connect_activate(move |_, _| {
        stores_dialog::present(ui.window.upcast_ref(), ui.store.clone());
    });
    window.window.add_action(&stores);

    let ui = window.clone_handle();
    let sync_action = gio::SimpleAction::new("sync", None);
    sync_action.connect_activate(move |_, _| ui.sync_if(sync::SyncReason::Button));
    window.window.add_action(&sync_action);

    let ui = window.clone_handle();
    let settings_action = gio::SimpleAction::new("settings", None);
    settings_action.connect_activate(move |_, _| ui.open_settings());
    window.window.add_action(&settings_action);
}

fn app_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some(text::NEW_LIST), Some("win.new-list"));
    menu.append(Some(text::ACCOUNTS), Some("win.accounts"));
    menu.append(Some(text::STORES), Some("win.stores"));
    menu.append(Some(text::SYNC), Some("win.sync"));
    menu.append(Some(text::SETTINGS), Some("win.settings"));
    menu
}

fn empty_page() -> (adw::StatusPage, gtk::Button, gtk::Button) {
    let page = adw::StatusPage::new();
    page.set_title(text::EMPTY_TITLE);
    page.set_description(Some(text::EMPTY_BODY));
    page.set_icon_name(Some("view-list-symbolic"));
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    actions.set_halign(gtk::Align::Center);
    let new_list = gtk::Button::with_label(text::NEW_LIST);
    let add_account = gtk::Button::with_label(text::ADD_ACCOUNT);
    add_account.add_css_class("suggested-action");
    actions.append(&new_list);
    actions.append(&add_account);
    page.set_child(Some(&actions));
    (page, new_list, add_account)
}

/// Radio rows inside the dialog. A `GtkDropDown` popup is clipped on a phone.
fn sort_mode_label(mode: SortMode) -> &'static str {
    match mode {
        SortMode::Manual => text::SORT_MANUAL,
        SortMode::Store => text::SORT_STORE,
        SortMode::Category => text::SORT_CATEGORY,
        SortMode::LastAdded => text::SORT_LAST_ADDED,
        SortMode::Alphabetical => text::SORT_ALPHABETICAL,
    }
}

fn account_label(account: &Account) -> String {
    account
        .username
        .clone()
        .or_else(|| account.server_url.clone())
        .unwrap_or_else(|| text::ACCOUNT.into())
}

fn choice_list(labels: &[String], selected: usize) -> (gtk::ScrolledWindow, Rc<Cell<u32>>) {
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let chosen = Rc::new(Cell::new(
        selected.min(labels.len().saturating_sub(1)) as u32
    ));
    let mut group: Option<gtk::CheckButton> = None;
    for (index, label) in labels.iter().enumerate() {
        let radio = gtk::CheckButton::with_label(label);
        if let Some(first) = &group {
            radio.set_group(Some(first));
        } else {
            group = Some(radio.clone());
        }
        if index == chosen.get() as usize {
            radio.set_active(true);
        }
        let chosen = chosen.clone();
        let index = index as u32;
        radio.connect_toggled(move |radio| {
            if radio.is_active() {
                chosen.set(index);
            }
        });
        box_.append(&radio);
    }
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    scroll.set_max_content_height(280);
    scroll.set_child(Some(&box_));
    (scroll, chosen)
}

fn menu_box() -> gtk::Box {
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 4);
    box_.set_margin_top(6);
    box_.set_margin_bottom(6);
    box_.set_margin_start(6);
    box_.set_margin_end(6);
    box_
}

fn menu_button(label: &str, on_click: impl Fn(&gtk::Button) + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_hexpand(true);
    button.set_halign(gtk::Align::Fill);
    if let Some(label) = button
        .child()
        .and_then(|child| child.downcast::<gtk::Label>().ok())
    {
        label.set_halign(gtk::Align::Start);
        label.set_hexpand(true);
    }
    button.add_css_class("flat");
    button.connect_clicked(on_click);
    button
}

fn app_item(
    ui: &WindowParts,
    popover: &gtk::Popover,
    label: &str,
    run: impl Fn(&WindowParts) + 'static,
) -> gtk::Button {
    let ui = ui.clone();
    let pop = popover.clone();
    menu_button(label, move |_| {
        pop.popdown();
        run(&ui);
    })
}

#[derive(Clone)]
struct SyncChrome {
    sidebar_heading: gtk::Box,
    content_heading: gtk::Box,
    content_title: gtk::Label,
    sidebar_status: gtk::Label,
    content_status: gtk::Label,
    sidebar_spinner: gtk::DrawingArea,
    content_spinner: gtk::DrawingArea,
    sidebar_angle: Rc<Cell<f32>>,
    content_angle: Rc<Cell<f32>>,
    spin_timer: Rc<RefCell<Option<glib::SourceId>>>,
    content_banner: adw::Banner,
    pending: Rc<Cell<u32>>,
    preparing: Rc<Cell<bool>>,
    syncing: Rc<Cell<bool>>,
    last_ok: Rc<Cell<Option<std::time::Instant>>>,
    /// What went wrong, per list.
    scope: Rc<RefCell<SyncScope>>,
    /// The list on screen. The content header shows only this list's state.
    open_list: Rc<Cell<Option<i64>>>,
}

impl SyncChrome {
    fn new() -> Self {
        let (sidebar_heading, _, sidebar_status, sidebar_spinner, sidebar_angle) =
            heading(text::LISTS);
        let (content_heading, content_title, content_status, content_spinner, content_angle) =
            heading(text::TASKS);
        Self {
            sidebar_heading,
            content_heading,
            content_title,
            sidebar_status,
            content_status,
            sidebar_spinner,
            content_spinner,
            sidebar_angle,
            content_angle,
            spin_timer: Rc::new(RefCell::new(None)),
            content_banner: status_banner(),
            pending: Rc::new(Cell::new(0)),
            preparing: Rc::new(Cell::new(false)),
            syncing: Rc::new(Cell::new(false)),
            last_ok: Rc::new(Cell::new(None)),
            scope: Rc::new(RefCell::new(SyncScope::default())),
            open_list: Rc::new(Cell::new(None)),
        }
    }

    fn set_syncing(&self, active: bool) {
        self.syncing.set(active);
        for spinner in [&self.sidebar_spinner, &self.content_spinner] {
            spinner.set_visible(active);
            spinner.queue_draw();
        }
        if active {
            self.set_status(text::SYNCING, false);
            self.spin();
        } else {
            if let Some(id) = self.spin_timer.borrow_mut().take() {
                id.remove();
            }
            self.render();
        }
    }

    fn spin(&self) {
        if self.spin_timer.borrow().is_some() {
            return;
        }
        let ui = self.clone();
        let id = glib::timeout_add_local(Duration::from_millis(80), move || {
            if !ui.syncing.get() {
                return glib::ControlFlow::Break;
            }
            for angle in [&ui.sidebar_angle, &ui.content_angle] {
                angle.set((angle.get() + 0.7) % std::f32::consts::TAU);
            }
            ui.sidebar_spinner.queue_draw();
            ui.content_spinner.queue_draw();
            glib::ControlFlow::Continue
        });
        *self.spin_timer.borrow_mut() = Some(id);
    }

    /// Draw the status lines from the per-list state. The list overview shows
    /// how many lists failed. The open list's header shows that list's own
    /// state, and a failure in another list never reaches it.
    fn render(&self) {
        if self.syncing.get() {
            return;
        }
        let scope = self.scope.borrow();
        let failing = scope.failing();
        if failing > 0 {
            set_label(&self.sidebar_status, &text::lists_failed(failing), true);
        } else if let Some(at) = self.last_ok.get() {
            set_label(
                &self.sidebar_status,
                &text::synced_ago(at.elapsed().as_secs()),
                false,
            );
        } else {
            set_label(&self.sidebar_status, "", false);
        }

        let open = self.open_list.get();
        if let Some(id) = open
            && let Some(issue) = scope.issue(id)
        {
            let short = text::issue_short(issue.kind);
            set_label(&self.content_status, short, true);
            self.content_banner.set_title(short);
            self.content_banner
                .set_revealed(scope.banner_issue(id).is_some());
            return;
        }
        self.content_banner.set_revealed(false);
        let own = open
            .and_then(|id| scope.synced_at(id))
            .or(self.last_ok.get());
        match own {
            Some(at) => set_label(
                &self.content_status,
                &text::synced_ago(at.elapsed().as_secs()),
                false,
            ),
            None => set_label(&self.content_status, "", false),
        }
    }

    fn mark_synced(&self) {
        self.last_ok.set(Some(std::time::Instant::now()));
        self.render();
    }

    fn set_status(&self, message: &str, error: bool) {
        for label in [&self.sidebar_status, &self.content_status] {
            set_label(label, message, error);
        }
    }

    fn settle_one(&self) {
        let left = self.pending.get().saturating_sub(1);
        self.pending.set(left);
        if left == 0 && !self.preparing.get() {
            self.set_syncing(false);
        }
    }
}

fn heading(
    initial: &str,
) -> (
    gtk::Box,
    gtk::Label,
    gtk::Label,
    gtk::DrawingArea,
    Rc<Cell<f32>>,
) {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_css_class("tikk-heading");
    root.set_valign(gtk::Align::Center);
    root.set_hexpand(true);
    let title = gtk::Label::new(Some(initial));
    title.add_css_class("title");
    title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    title.set_halign(gtk::Align::Center);
    title.set_hexpand(true);
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    line.add_css_class("sync-line");
    line.set_halign(gtk::Align::Center);
    line.set_hexpand(true);
    // The line is always this tall, empty or not, so the header does not grow
    // when a sync starts or finishes.
    line.set_size_request(-1, 18);
    // GtkSpinner is a CSS animation. A window snapshot (how the screenshots
    // are taken, and how a still frame is saved) leaves that animation blank.
    // This arc is drawn into the snapshot, and the timer above turns it.
    let angle = Rc::new(Cell::new(0.8f32));
    let spinner = gtk::DrawingArea::new();
    spinner.set_size_request(16, 16);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_visible(false);
    spinner.set_tooltip_text(Some(text::SYNCING));
    let angle_for_draw = angle.clone();
    spinner.set_draw_func(move |area, cr, width, height| {
        let cx = f64::from(width) / 2.0;
        let cy = f64::from(height) / 2.0;
        let radius = (f64::from(width.min(height)) / 2.0) - 1.5;
        if radius <= 0.0 {
            return;
        }
        let fg = area.color();
        cr.set_line_width(2.0);
        cr.set_line_cap(gtk::cairo::LineCap::Round);
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            0.28,
        );
        cr.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        let _ = cr.stroke();
        cr.set_source_rgba(
            f64::from(fg.red()),
            f64::from(fg.green()),
            f64::from(fg.blue()),
            0.95,
        );
        let start = f64::from(angle_for_draw.get());
        cr.arc(cx, cy, radius, start, start + 1.9);
        let _ = cr.stroke();
    });
    let status = gtk::Label::new(None);
    status.add_css_class("dim-label");
    status.set_ellipsize(gtk::pango::EllipsizeMode::End);
    status.set_halign(gtk::Align::Center);
    status.set_hexpand(true);
    line.append(&spinner);
    line.append(&status);
    root.append(&title);
    root.append(&line);
    (root, title, status, spinner, angle)
}

fn set_label(label: &gtk::Label, message: &str, error: bool) {
    label.set_text(message);
    label.set_tooltip_text(Some(message));
    if error {
        label.add_css_class("error");
        label.remove_css_class("dim-label");
    } else {
        label.remove_css_class("error");
        label.add_css_class("dim-label");
    }
}

/// The short line for the open list. The button opens the full text.
fn status_banner() -> adw::Banner {
    let banner = adw::Banner::new("");
    banner.set_use_markup(false);
    banner.set_revealed(false);
    banner.set_button_label(Some(text::DETAILS));
    banner
}

fn capture_size() -> Option<(i32, i32)> {
    let raw = std::env::var("TIKK_SIZE").ok()?;
    let (width, height) = raw.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn schedule_capture(window: &Window) {
    // No animations while capturing: on a fast machine the PNG was written
    // in the middle of the phone's slide from Lists to the list.
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    let ui = window.clone_handle();
    glib::timeout_add_local_once(Duration::from_millis(300), move || {
        if let Ok(name) = std::env::var("TIKK_CAPTURE_LIST") {
            let lowered = name.to_ascii_lowercase();
            let wanted = match lowered.as_str() {
                "handleliste" => "Handleliste",
                "work" => "Work",
                _ => name.as_str(),
            };
            ui.select_named(wanted);
        }
        if let Some((width, _)) = capture_size() {
            if width < 600 {
                ui.split.set_collapsed(true);
                ui.split.set_show_content(true);
                ui.list_page.set_phone(true);
            }
        }
        // A tiling compositor ignores the default size. Nudge it, then wait
        // until the window actually matches TIKK_SIZE before writing the PNG.
        nudge_tiling_wm();
        let tries = Rc::new(Cell::new(0u8));
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let attempt = tries.get();
            tries.set(attempt.saturating_add(1));
            if let Some((want_w, want_h)) = capture_size() {
                let width = ui.window.width();
                let height = ui.window.height();
                // Xvfb realizes the window about 10px under the request (a
                // 360×720 default came back 350×710). A tiled Sway window is
                // hundreds of pixels off, which this still rejects.
                if (width - want_w).abs() > 16 || (height - want_h).abs() > 16 {
                    if attempt < 40 {
                        if attempt % 5 == 0 {
                            nudge_tiling_wm();
                        }
                        return glib::ControlFlow::Continue;
                    }
                    eprintln!("tikk: capture size {width}x{height}, wanted {want_w}x{want_h}");
                    std::process::exit(1);
                }
            }
            ui.apply_capture_view();
            // The menu and the settings dialog need a frame before they have
            // a size. Four ticks is enough with animations off.
            let ui = ui.clone();
            let ticks = Rc::new(Cell::new(0u8));
            glib::timeout_add_local(Duration::from_millis(50), move || {
                let tick = ticks.get();
                ticks.set(tick.saturating_add(1));
                if tick < 4 {
                    return glib::ControlFlow::Continue;
                }
                ui.ensure_title_fits();
                let path = std::env::var("TIKK_CAPTURE").unwrap_or_default();
                if let Err(err) = ui.capture(std::path::Path::new(&path)) {
                    eprintln!("tikk: capture failed: {err}");
                    std::process::exit(1);
                }
                // A settings dialog keeps the window alive after close().
                std::process::exit(0);
            });
            glib::ControlFlow::Break
        });
    });
}

/// Sway tiles every client onto one rectangle, so `TIKK_SIZE` never appears.
/// When `SWAYSOCK` is set, float this window and resize it. CI has no socket;
/// Xvfb uses the default size and this is a no-op.
fn nudge_tiling_wm() {
    if std::env::var_os("SWAYSOCK").is_none() {
        return;
    }
    let Some((width, height)) = capture_size() else {
        return;
    };
    let _ = std::process::Command::new("swaymsg")
        .arg(format!(
            "[class=\"tikk\"] floating enable, border none, resize set {width} {height}"
        ))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn with_store<T>(store: &Mutex<Store>, body: impl FnOnce(&Store) -> T) -> T {
    let guard = store.lock().unwrap_or_else(|err| err.into_inner());
    body(&guard)
}
