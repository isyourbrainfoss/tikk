// SPDX-License-Identifier: GPL-3.0-or-later
//! Application object. The window lives in `ui`.

use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;
use gtk::prelude::*;

use crate::demo;
use crate::paths;
use crate::store::Store;
use crate::ui::{self, Window};

pub fn run() -> glib::ExitCode {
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
    apply_color_scheme();
    let store = Arc::new(Mutex::new(store));
    let app = adw::Application::builder()
        .application_id(crate::APP_ID)
        .build();
    let store_for_window = store.clone();
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }
        ui::add_icon_search_path();
        ui::load_css();
        let window = Window::new(app, store_for_window.clone());
        window.present();
    });
    app.run()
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
