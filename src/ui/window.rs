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
use crate::store::{AccountKind, Store};
use crate::sync::{self, Command, Event};

use super::accounts as accounts_ui;
use super::list_page::ListPage;

pub struct Window {
    window: adw::ApplicationWindow,
    split: adw::NavigationSplitView,
    content_page: adw::NavigationPage,
    list_page: ListPage,
    lists: gtk::ListBox,
    banner: adw::Banner,
    store: Arc<Mutex<Store>>,
    sync: sync::Handle,
    sync_again: Rc<Cell<bool>>,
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

        let banner = adw::Banner::new("");
        banner.set_revealed(false);
        banner.set_button_label(Some("Dismiss"));
        banner.connect_button_clicked(|banner| banner.set_revealed(false));

        let overlay = adw::ToastOverlay::new();
        let sync = sync::Handle::spawn();
        let sync_again = Rc::new(Cell::new(false));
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
                        parts.request_sync();
                    }
                }
                glib::ControlFlow::Break
            });
        });

        let list_page = ListPage::new(store.clone(), &overlay, on_edit);
        let lists = gtk::ListBox::new();
        lists.set_selection_mode(gtk::SelectionMode::Single);
        lists.add_css_class("navigation-sidebar");

        let sidebar_header = adw::HeaderBar::new();
        let new_list = gtk::Button::from_icon_name("list-add-symbolic");
        new_list.set_tooltip_text(Some("New list"));
        sidebar_header.pack_start(&new_list);
        let menu = app_menu();
        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");
        menu_button.set_menu_model(Some(&menu));
        menu_button.set_primary(true);
        sidebar_header.pack_end(&menu_button);

        let lists_scroll = gtk::ScrolledWindow::new();
        lists_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        lists_scroll.set_vexpand(true);
        lists_scroll.set_child(Some(&lists));
        let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar_box.append(&lists_scroll);
        let sidebar_toolbar = adw::ToolbarView::new();
        sidebar_toolbar.add_top_bar(&sidebar_header);
        sidebar_toolbar.set_content(Some(&sidebar_box));
        let sidebar_page = adw::NavigationPage::new(&sidebar_toolbar, "Lists");

        let content_header = adw::HeaderBar::new();
        let sync_button = gtk::Button::from_icon_name("view-refresh-symbolic");
        sync_button.set_tooltip_text(Some("Sync"));
        content_header.pack_start(&sync_button);
        let content_menu = gtk::MenuButton::new();
        content_menu.set_icon_name("open-menu-symbolic");
        content_menu.set_menu_model(Some(&menu));
        content_header.pack_end(&content_menu);

        let content_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content_box.append(&banner);
        content_box.append(&list_page.top_bar);
        content_box.append(&list_page.scrolled);
        let content_toolbar = adw::ToolbarView::new();
        content_toolbar.add_top_bar(&content_header);
        content_toolbar.add_bottom_bar(&list_page.bottom_bar);
        content_toolbar.set_content(Some(&content_box));
        let content_page = adw::NavigationPage::new(&content_toolbar, "Tasks");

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

        overlay.set_child(Some(&split));
        window.set_content(Some(&overlay));

        let parts = Window {
            window: window.clone(),
            split: split.clone(),
            content_page: content_page.clone(),
            list_page: list_page.clone(),
            lists: lists.clone(),
            banner: banner.clone(),
            store: store.clone(),
            sync,
            sync_again: sync_again.clone(),
        };

        let holder = parts.clone_handle();
        *shell.borrow_mut() = Some(holder);

        let ui = parts.clone_handle();
        lists.connect_row_selected(move |_, row| {
            let Some(row) = row else {
                return;
            };
            let index = row.index();
            if index < 0 {
                return;
            }
            ui.select_index(index as usize);
        });

        let ui = parts.clone_handle();
        new_list.connect_clicked(move |_| ui.prompt_new_list());
        let ui = parts.clone_handle();
        sync_button.connect_clicked(move |_| ui.request_sync());

        let phone_page = list_page.clone();
        split.connect_collapsed_notify(move |split| {
            phone_page.set_phone(split.is_collapsed());
        });
        list_page.set_phone(split.is_collapsed());

        install_actions(&parts);
        parts.reload_lists(None);
        parts.start_sync_timer();
        glib::timeout_add_local_once(Duration::from_secs(1), {
            let ui = parts.clone_handle();
            move || ui.request_sync()
        });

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
            banner: self.banner.clone(),
            store: self.store.clone(),
            sync_commands: self.sync.command_sender(),
            sync_events: self.sync.event_receiver(),
            sync_again: self.sync_again.clone(),
        }
    }

    fn reload_lists(&self, select: Option<i64>) {
        self.clone_handle().reload_lists(select);
    }

    fn start_sync_timer(&self) {
        let ui = self.clone_handle();
        glib::timeout_add_local(Duration::from_secs(240), move || {
            ui.poll_sync();
            ui.request_sync();
            glib::ControlFlow::Continue
        });
        let ui = self.clone_handle();
        glib::timeout_add_local(Duration::from_millis(400), move || {
            ui.poll_sync();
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
    banner: adw::Banner,
    store: Arc<Mutex<Store>>,
    sync_commands: async_channel::Sender<Command>,
    sync_events: async_channel::Receiver<Event>,
    sync_again: Rc<Cell<bool>>,
}

impl WindowParts {
    fn reload_lists(&self, select: Option<i64>) {
        while let Some(child) = self.lists.first_child() {
            self.lists.remove(&child);
        }
        let lists = with_store(&self.store, |db| db.lists().unwrap_or_default());
        if lists.is_empty() {
            self.content_page.set_title("Tasks");
            self.list_page.show_list(None);
            return;
        }
        let mut selected = select.unwrap_or(lists[0].id);
        if !lists.iter().any(|list| list.id == selected) {
            selected = lists[0].id;
        }
        for list in &lists {
            let row = gtk::ListBoxRow::new();
            row.add_css_class("list-row");
            let label = gtk::Label::new(Some(&list.display_name));
            label.set_halign(gtk::Align::Start);
            label.set_hexpand(true);
            label.add_css_class("sidebar-title");
            row.set_child(Some(&label));
            self.lists.append(&row);
            if list.id == selected {
                self.lists.select_row(Some(&row));
            }
        }
    }

    fn select_index(&self, index: usize) {
        let lists = with_store(&self.store, |db| db.lists().unwrap_or_default());
        let Some(list) = lists.get(index) else {
            return;
        };
        self.content_page.set_title(&list.display_name);
        self.list_page.show_list(Some(list.id));
        if self.split.is_collapsed() {
            self.split.set_show_content(true);
        }
    }

    fn prompt_new_list(&self) {
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Name"));
        let dialog = adw::AlertDialog::new(Some("New list"), Some("Name the list."));
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("add", "Add");
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        let ui = self.clone();
        let entry_for_dialog = entry.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "add" {
                let name = entry_for_dialog.text().trim().to_string();
                if !name.is_empty() {
                    ui.create_list(&name);
                }
            }
            dialog.close();
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    fn create_list(&self, name: &str) {
        let id = with_store(&self.store, |db| {
            let account = db
                .accounts()
                .ok()
                .and_then(|accounts| accounts.first().map(|account| account.id));
            db.create_list(name, account).ok()
        });
        if let Some(id) = id {
            self.reload_lists(Some(id));
            self.request_sync();
        }
    }

    fn prompt_rename(&self) {
        let Some(id) = self.current_list() else {
            return;
        };
        let current = with_store(&self.store, |db| {
            db.list(id).ok().map(|list| list.display_name)
        });
        let Some(current) = current else {
            return;
        };
        let entry = gtk::Entry::new();
        entry.set_text(&current);
        let dialog = adw::AlertDialog::new(Some("Rename list"), None);
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("rename", "Rename");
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

    fn prompt_delete(&self) {
        let Some(id) = self.current_list() else {
            return;
        };
        let synced = with_store(&self.store, |db| {
            db.list(id).ok().and_then(|list| list.href).is_some()
        });
        let body = if synced {
            "The list is removed from Tikk. The calendar stays on the server."
        } else {
            "This deletes the list and its tasks from this device."
        };
        let dialog = adw::AlertDialog::new(Some("Delete list?"), Some(body));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("delete", "Delete");
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let ui = self.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "delete" {
                with_store(&ui.store, |db| {
                    let _ = db.delete_list(id);
                });
                ui.reload_lists(None);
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
            Rc::new(move || ui.reload_lists(None)),
        );
    }

    fn request_sync(&self) {
        if !self.sync_commands.is_empty() {
            self.sync_again.set(true);
            return;
        }
        let accounts = with_store(&self.store, |db| db.accounts().unwrap_or_default());
        if accounts.is_empty() {
            return;
        }
        for account in accounts {
            match prepare_account(&account) {
                Ok((url, username, password)) => {
                    let command = Command::Sync {
                        store: self.store.clone(),
                        account_id: account.id,
                        server_url: url,
                        username,
                        password,
                    };
                    if self.sync_commands.try_send(command).is_err() {
                        self.sync_again.set(true);
                    }
                }
                Err(err) => self.show_error(&err),
            }
        }
    }

    fn poll_sync(&self) {
        while let Ok(event) = self.sync_events.try_recv() {
            match event {
                Event::Finished { warnings } => {
                    if warnings.is_empty() {
                        self.banner.set_revealed(false);
                    } else {
                        self.show_error(&warnings.join(" "));
                    }
                    let selected = self.current_list();
                    self.reload_lists(selected);
                }
                Event::Failed { message } => self.show_error(&message),
            }
        }
        if self.sync_again.take() && self.sync_commands.is_empty() {
            self.request_sync();
        }
    }

    fn show_error(&self, message: &str) {
        self.banner.set_title(message);
        self.banner.set_revealed(true);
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
}

fn prepare_account(account: &crate::store::Account) -> Result<(String, String, String), String> {
    match account.kind {
        AccountKind::Manual => {
            let url = account
                .server_url
                .clone()
                .ok_or_else(|| "account has no server".to_string())?;
            let username = account
                .username
                .clone()
                .ok_or_else(|| "account has no username".to_string())?;
            let password = accounts::block_on(accounts::load_password(account.id))?;
            Ok((url, username, password))
        }
        AccountKind::Goa => {
            let path = account
                .goa_account_id
                .clone()
                .ok_or_else(|| "account has no Online Accounts id".to_string())?;
            let listed = accounts::block_on(accounts::list_nextcloud())?;
            let GoaList::Accounts(found) = listed else {
                return Err("Online Accounts is not available".into());
            };
            let goa = found
                .into_iter()
                .find(|item| item.path == path)
                .ok_or_else(|| {
                    "That Nextcloud account is no longer in Online Accounts".to_string()
                })?;
            let password =
                accounts::block_on(accounts::password_for(&goa.path, goa.attention_needed))?;
            let url = sync::server_base(&goa.uri)
                .map_err(|err| err.to_string())?
                .to_string();
            let username = if goa.identity.is_empty() {
                account.username.clone().unwrap_or_default()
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
    rename.connect_activate(move |_, _| ui.prompt_rename());
    window.window.add_action(&rename);

    let ui = window.clone_handle();
    let delete = gio::SimpleAction::new("delete-list", None);
    delete.connect_activate(move |_, _| ui.prompt_delete());
    window.window.add_action(&delete);

    let ui = window.clone_handle();
    let accounts = gio::SimpleAction::new("accounts", None);
    accounts.connect_activate(move |_, _| ui.open_accounts());
    window.window.add_action(&accounts);

    let ui = window.clone_handle();
    let sync_action = gio::SimpleAction::new("sync", None);
    sync_action.connect_activate(move |_, _| ui.request_sync());
    window.window.add_action(&sync_action);
}

fn app_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("New list"), Some("win.new-list"));
    menu.append(Some("Rename list"), Some("win.rename-list"));
    menu.append(Some("Delete list"), Some("win.delete-list"));
    menu.append(Some("Accounts"), Some("win.accounts"));
    menu.append(Some("Sync"), Some("win.sync"));
    menu
}

fn capture_size() -> Option<(i32, i32)> {
    let raw = std::env::var("TIKK_SIZE").ok()?;
    let (width, height) = raw.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn schedule_capture(window: &Window) {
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
            let path = std::env::var("TIKK_CAPTURE").unwrap_or_default();
            if let Err(err) = ui.capture(std::path::Path::new(&path)) {
                eprintln!("tikk: capture failed: {err}");
                std::process::exit(1);
            }
            ui.window.close();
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
