// SPDX-License-Identifier: GPL-3.0-or-later
//! One task row.
//!
//! The checkbox is the only control that checks the item, and its hit area is
//! at least 48 px. Tapping the title expands a parent or renames a leaf, so a
//! scroll does not check anything. A drag handle reorders the row. The
//! expander slot is always reserved, so checkboxes line up at the same depth.
//! Depth indents by 26 px, which still leaves a wrapping title at 360 px.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;

use super::text;

pub struct RowSpec {
    pub id: i64,
    pub depth: u32,
    pub summary: String,
    pub strike: bool,
    pub checked: bool,
    pub has_children: bool,
    pub expanded: bool,
    /// Drag handle and Flytt opp/ned only make sense in the manual order.
    pub reorder: bool,
    /// A list shared read-only: nothing on the row can change the task.
    pub read_only: bool,
}

pub struct RowActions {
    pub toggle: Rc<dyn Fn(bool)>,
    pub expand: Rc<dyn Fn()>,
    pub subtask: Rc<dyn Fn(String)>,
    pub delete: Rc<dyn Fn()>,
    pub rename: Rc<dyn Fn()>,
    pub move_by: Rc<dyn Fn(isize)>,
    pub category: Rc<dyn Fn()>,
}

pub struct TaskRow {
    pub row: gtk::ListBoxRow,
    pub revealer: gtk::Revealer,
    pub check: gtk::CheckButton,
    pub title: gtk::Label,
    guard: Rc<Cell<bool>>,
}

impl TaskRow {
    pub fn new(spec: &RowSpec, actions: RowActions) -> Self {
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);

        let revealer = gtk::Revealer::new();
        revealer.set_transition_type(gtk::RevealerTransitionType::SlideUp);
        revealer.set_transition_duration(200);
        revealer.set_reveal_child(true);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        body.add_css_class("task-body");
        body.set_margin_end(4);

        let indent = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        indent.set_size_request((spec.depth.min(6) as i32) * 26, 1);
        body.append(&indent);

        let expand_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        expand_slot.set_size_request(36, 1);
        expand_slot.set_halign(gtk::Align::Center);
        let expand = gtk::Button::from_icon_name(if spec.expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        });
        expand.add_css_class("flat");
        expand.set_visible(spec.has_children);
        expand.set_can_focus(spec.has_children);
        let on_expand = actions.expand.clone();
        expand.connect_clicked(move |_| on_expand());
        expand_slot.append(&expand);
        body.append(&expand_slot);

        let check = gtk::CheckButton::new();
        check.add_css_class("task-check");
        check.set_active(spec.checked);
        check.set_tooltip_text(Some(if spec.read_only {
            text::READ_ONLY_TOOLTIP
        } else {
            text::CHECK
        }));
        check.set_sensitive(!spec.read_only);
        let guard = Rc::new(Cell::new(false));
        let guard_toggle = guard.clone();
        let on_toggle = actions.toggle;
        check.connect_toggled(move |check| {
            if guard_toggle.get() {
                return;
            }
            on_toggle(check.is_active());
        });
        body.append(&check);

        let title = gtk::Label::new(Some(&spec.summary));
        title.add_css_class("task-title");
        title.set_halign(gtk::Align::Fill);
        title.set_hexpand(true);
        title.set_wrap(true);
        title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        title.set_xalign(0.0);
        title.set_can_target(true);
        if spec.strike {
            title.add_css_class("struck");
            title.add_css_class("dim-label");
        }
        let click = gtk::GestureClick::new();
        click.set_button(1);
        let on_rename = actions.rename.clone();
        let expands = spec.has_children;
        let renames = !spec.read_only;
        let on_expand = actions.expand.clone();
        click.connect_released(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            if expands {
                on_expand();
            } else if renames {
                on_rename();
            }
        });
        title.add_controller(click);
        body.append(&title);

        let handle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        handle.add_css_class("drag-handle");
        handle.set_size_request(40, 48);
        handle.set_tooltip_text(Some(text::DRAG_REORDER));
        let icon = gtk::Image::from_icon_name("list-drag-handle-symbolic");
        icon.set_halign(gtk::Align::Center);
        icon.set_valign(gtk::Align::Center);
        handle.append(&icon);
        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::MOVE);
        let drag_id = spec.id;
        drag.connect_prepare(move |_, _, _| {
            Some(gtk::gdk::ContentProvider::for_value(&drag_id.to_value()))
        });
        let drag_body = body.clone();
        drag.connect_drag_begin(move |source, _| {
            // Show the row itself under the finger instead of a generic icon.
            let paintable = gtk::WidgetPaintable::new(Some(&drag_body));
            source.set_icon(Some(&paintable), drag_body.width() - 60, 24);
        });
        handle.add_controller(drag);
        if spec.reorder && !spec.read_only {
            body.append(&handle);
        }

        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("view-more-symbolic");
        menu_button.add_css_class("flat");
        menu_button.set_tooltip_text(Some(text::TASK_MENU));
        let popover = gtk::Popover::new();
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 6);
        menu.set_margin_top(8);
        menu.set_margin_bottom(8);
        menu.set_margin_start(8);
        menu.set_margin_end(8);

        let rename = gtk::Button::with_label(text::RENAME);
        let popover_hide = popover.clone();
        let on_rename = actions.rename.clone();
        rename.connect_clicked(move |_| {
            popover_hide.popdown();
            on_rename();
        });
        menu.append(&rename);

        let up = gtk::Button::with_label(text::MOVE_UP);
        let popover_hide = popover.clone();
        let on_move = actions.move_by.clone();
        up.connect_clicked(move |_| {
            popover_hide.popdown();
            on_move(-1);
        });
        up.set_visible(spec.reorder);
        menu.append(&up);

        let down = gtk::Button::with_label(text::MOVE_DOWN);
        let popover_hide = popover.clone();
        let on_move = actions.move_by.clone();
        down.connect_clicked(move |_| {
            popover_hide.popdown();
            on_move(1);
        });
        down.set_visible(spec.reorder);
        menu.append(&down);

        let category = gtk::Button::with_label(text::SET_CATEGORY);
        let popover_hide = popover.clone();
        let on_category = actions.category;
        category.connect_clicked(move |_| {
            popover_hide.popdown();
            on_category();
        });
        menu.append(&category);

        let sub_entry = gtk::Entry::new();
        sub_entry.set_placeholder_text(Some(text::ADD_SUBTASK));
        let popover_hide = popover.clone();
        let on_subtask = actions.subtask;
        sub_entry.connect_activate(move |entry| {
            let text = entry.text().trim().to_string();
            entry.set_text("");
            popover_hide.popdown();
            if !text.is_empty() {
                on_subtask(text);
            }
        });
        menu.append(&sub_entry);

        let delete = gtk::Button::with_label(text::DELETE);
        delete.add_css_class("destructive-action");
        let popover_hide = popover.clone();
        let on_delete = actions.delete;
        delete.connect_clicked(move |_| {
            popover_hide.popdown();
            on_delete();
        });
        menu.append(&delete);

        popover.set_child(Some(&menu));
        menu_button.set_popover(Some(&popover));
        // Every entry in this menu writes to the task.
        if !spec.read_only {
            body.append(&menu_button);
        }

        revealer.set_child(Some(&body));
        row.set_child(Some(&revealer));

        Self {
            row,
            revealer,
            check,
            title,
            guard,
        }
    }

    pub fn set_checked_silently(&self, checked: bool) {
        self.guard.set(true);
        self.check.set_active(checked);
        self.guard.set(false);
    }

    pub fn set_summary(&self, summary: &str, strike: bool) {
        self.title.set_label(summary);
        if strike {
            self.title.add_css_class("struck");
            self.title.add_css_class("dim-label");
        } else {
            self.title.remove_css_class("struck");
            self.title.remove_css_class("dim-label");
        }
    }
}
