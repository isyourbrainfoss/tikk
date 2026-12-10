// SPDX-License-Identifier: GPL-3.0-or-later
//! GTK shell.

mod accounts;
mod list_page;
mod nav;
mod quick_add;
mod settings;
mod share_dialog;
mod stores_dialog;
mod task_row;
mod text;
mod window;

pub use nav::{SelectionSource, opens_content};

pub use list_page::run_scroll_self_test;
pub use window::Window;

pub fn load_css() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("../style.css"));
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

pub fn add_icon_search_path() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/icons");
    gtk::IconTheme::for_display(&display).add_search_path(path);
}
