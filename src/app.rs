// SPDX-License-Identifier: GPL-3.0-or-later
//! Application object. The window lives in `ui`.

use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;

use crate::demo;
use crate::paths;
use crate::store::Store;
use crate::ui::{self, Window};

pub fn run() -> glib::ExitCode {
    if let Some(code) = sort_cli() {
        return code;
    }
    if std::env::var("TIKK_SCROLL_TEST").ok().as_deref() == Some("1") {
        return match ui::run_scroll_self_test() {
            Ok(()) => glib::ExitCode::from(0),
            Err(err) => {
                eprintln!("tikk: scroll test failed: {err}");
                glib::ExitCode::from(1)
            }
        };
    }

    let store = match open_store() {
        Ok(store) => store,
        Err(err) => {
            eprintln!("tikk: cannot open the task database: {err}");
            return glib::ExitCode::from(1);
        }
    };
    if std::env::var("TIKK_SEED_DEMO").ok().as_deref() == Some("1") {
        if let Err(err) = demo::seed_demo_if_empty(&store) {
            eprintln!("tikk: could not seed the demo: {err}");
        }
    }
    let store = Arc::new(Mutex::new(store));
    let app = adw::Application::builder()
        .application_id(crate::APP_ID)
        .build();
    let store_for_window = store.clone();
    app.connect_activate(move |app| {
        apply_color_scheme();
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        ui::add_icon_search_path();
        gtk::Window::set_default_icon_name(crate::APP_ID);
        ui::load_css();
        let window = Window::new(app, store_for_window.clone());
        window.present();
    });
    app.run()
}

/// `tikk --sort-by-store "Handleliste" "Coop Mega"` sorts that list in the
/// local database and marks the moved tasks dirty. It does not open a window.
fn sort_cli() -> Option<glib::ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let position = args.iter().position(|arg| arg == "--sort-by-store")?;
    let Some(list_name) = args.get(position + 1) else {
        eprintln!("tikk: --sort-by-store needs a list name and a store name");
        return Some(glib::ExitCode::from(1));
    };
    let Some(store_name) = args.get(position + 2) else {
        eprintln!("tikk: --sort-by-store needs a list name and a store name");
        return Some(glib::ExitCode::from(1));
    };
    let store = match open_store() {
        Ok(store) => store,
        Err(err) => {
            eprintln!("tikk: cannot open the task database: {err}");
            return Some(glib::ExitCode::from(1));
        }
    };
    let lists = match store.lists() {
        Ok(lists) => lists,
        Err(err) => {
            eprintln!("tikk: {err}");
            return Some(glib::ExitCode::from(1));
        }
    };
    let Some(list) = lists
        .iter()
        .find(|list| list.display_name.eq_ignore_ascii_case(list_name))
    else {
        eprintln!("tikk: no list named {list_name}");
        return Some(glib::ExitCode::from(1));
    };
    match store.sort_list_by_store(list.id, store_name) {
        Ok(moved) => {
            println!("tikk: sorted {list_name} by {store_name} ({moved} tasks moved)");
            Some(glib::ExitCode::from(0))
        }
        Err(err) => {
            eprintln!("tikk: {err}");
            Some(glib::ExitCode::from(1))
        }
    }
}

fn open_store() -> Result<Store, String> {
    Store::open(&paths::db_path()).map_err(|err| err.to_string())
}

fn apply_color_scheme() {
    let scheme = match std::env::var("TIKK_COLOR_SCHEME").ok().as_deref() {
        Some("dark") => adw::ColorScheme::ForceDark,
        Some("light") => adw::ColorScheme::ForceLight,
        _ => return,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}
