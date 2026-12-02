// SPDX-License-Identifier: GPL-3.0-or-later
//! One task row. At least 56px tall, with a large checkbox.

use gtk::prelude::*;

pub struct RowSpec {
    pub id: i64,
    pub depth: u32,
    pub summary: String,
    pub strike: bool,
    pub checked: bool,
    pub has_children: bool,
    pub expanded: bool,
}

pub fn row<F, G, H, I>(
    spec: &RowSpec,
    on_toggle: F,
    on_expand: G,
    on_subtask: H,
    on_delete: I,
) -> gtk::ListBoxRow
where
    F: Fn(bool) + 'static,
    G: Fn() + 'static,
    H: Fn(String) + 'static,
    I: Fn() + 'static,
{
    let row = gtk::ListBoxRow::new();
    row.set_activatable(false);
    row.set_selectable(false);
    row.add_css_class("task-row");

    let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    box_.set_margin_start((spec.depth.min(4) as i32) * 16 + 4);
    box_.set_margin_end(4);

    let expand = gtk::Button::from_icon_name(if spec.expanded {
        "pan-down-symbolic"
    } else {
        "pan-end-symbolic"
    });
    expand.add_css_class("flat");
    expand.set_visible(spec.has_children);
    expand.connect_clicked(move |_| on_expand());
    box_.append(&expand);

    let check = gtk::CheckButton::new();
    check.add_css_class("task-check");
    check.set_active(spec.checked);
    check.connect_toggled(move |check| on_toggle(check.is_active()));
    box_.append(&check);

    let title = gtk::Label::new(Some(&spec.summary));
    title.add_css_class("task-title");
    // Fill, not start: a wrapping label aligned to the start stays one
    // character wide and the rest of the row is empty.
    title.set_halign(gtk::Align::Fill);
    title.set_hexpand(true);
    title.set_wrap(true);
    title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    title.set_xalign(0.0);
    if spec.strike {
        title.add_css_class("struck");
        title.add_css_class("dim-label");
    }
    box_.append(&title);

    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("view-more-symbolic");
    menu_button.add_css_class("flat");
    let popover = gtk::Popover::new();
    let menu = gtk::Box::new(gtk::Orientation::Vertical, 6);
    menu.set_margin_top(8);
    menu.set_margin_bottom(8);
    menu.set_margin_start(8);
    menu.set_margin_end(8);
    let sub_entry = gtk::Entry::new();
    sub_entry.set_placeholder_text(Some("Add a subtask"));
    let popover_hide = popover.clone();
    sub_entry.connect_activate(move |entry| {
        let text = entry.text().trim().to_string();
        entry.set_text("");
        popover_hide.popdown();
        if !text.is_empty() {
            on_subtask(text);
        }
    });
    menu.append(&sub_entry);
    let delete = gtk::Button::with_label("Delete");
    delete.add_css_class("destructive-action");
    let popover_hide = popover.clone();
    delete.connect_clicked(move |_| {
        popover_hide.popdown();
        on_delete();
    });
    menu.append(&delete);
    popover.set_child(Some(&menu));
    menu_button.set_popover(Some(&popover));
    box_.append(&menu_button);

    row.set_child(Some(&box_));
    row
}
