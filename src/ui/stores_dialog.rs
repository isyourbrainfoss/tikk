// SPDX-License-Identifier: GPL-3.0-or-later
//! Edit store layouts: rename, add, remove, and reorder aisles.
//! Built-in Coop Mega and Rema 1000 layouts can be restored.

use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;

use crate::store::Store;
use crate::ui::text;

pub fn present(parent: &gtk::Widget, store: Arc<Mutex<Store>>) {
    let dialog = adw::Dialog::new();
    dialog.set_title(text::STORES);
    dialog.set_content_width(440);
    dialog.set_content_height(640);
    let toolbar = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&gtk::Label::new(Some(text::STORES))));
    toolbar.add_top_bar(&header);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(12);
    content.set_margin_bottom(18);
    content.set_margin_start(12);
    content.set_margin_end(12);
    scroll.set_child(Some(&content));
    toolbar.set_content(Some(&scroll));
    dialog.set_child(Some(&toolbar));
    rebuild(&content, &store, dialog.upcast_ref());
    dialog.present(Some(parent));
}

fn rebuild(content: &gtk::Box, store: &Arc<Mutex<Store>>, parent: &gtk::Widget) {
    while let Some(child) = content.first_child() {
        content.remove(&child);
    }
    let layouts = with_store(store, |db| db.layouts().unwrap_or_default());
    for layout in layouts {
        let group = adw::PreferencesGroup::new();
        group.set_title(&layout.name);
        let name = layout.name.clone();
        let rename = gtk::Button::from_icon_name("document-edit-symbolic");
        rename.set_tooltip_text(Some(text::RENAME));
        rename.add_css_class("flat");
        let store_rename = store.clone();
        let content_rename = content.clone();
        let parent_rename = parent.clone();
        let current_name = name.clone();
        rename.connect_clicked(move |_| {
            let store_rename = store_rename.clone();
            let content_rename = content_rename.clone();
            let parent_done = parent_rename.clone();
            let name_done = current_name.clone();
            let parent_for_ask = parent_done.clone();
            let name_for_ask = name_done.clone();
            ask_name(
                &parent_for_ask,
                "Rename store",
                &name_for_ask,
                move |new_name| {
                    with_store(&store_rename, |db| {
                        let _ = db.rename_layout(&name_done, &new_name);
                    });
                    rebuild(&content_rename, &store_rename, &parent_done);
                },
            );
        });
        group.set_header_suffix(Some(&rename));

        let slugs: Vec<String> = layout
            .categories
            .iter()
            .map(|aisle| aisle.slug.clone())
            .collect();
        for (index, aisle) in layout.categories.iter().enumerate() {
            let row = adw::ActionRow::new();
            row.set_title(&aisle.name);
            row.set_use_markup(false);
            row.set_subtitle(&aisle.slug);

            if index > 0 {
                let up = gtk::Button::from_icon_name("go-up-symbolic");
                up.add_css_class("flat");
                up.set_tooltip_text(Some(text::MOVE_UP));
                let store_up = store.clone();
                let content_up = content.clone();
                let parent_up = parent.clone();
                let layout_name = name.clone();
                let slugs_up = slugs.clone();
                let index_up = index;
                up.connect_clicked(move |_| {
                    let mut next = slugs_up.clone();
                    next.swap(index_up, index_up - 1);
                    with_store(&store_up, |db| {
                        let _ = db.reorder_aisles(&layout_name, &next);
                    });
                    rebuild_later(&content_up, &store_up, &parent_up);
                });
                row.add_suffix(&up);
            }
            if index + 1 < slugs.len() {
                let down = gtk::Button::from_icon_name("go-down-symbolic");
                down.add_css_class("flat");
                down.set_tooltip_text(Some(text::MOVE_DOWN));
                let store_down = store.clone();
                let content_down = content.clone();
                let parent_down = parent.clone();
                let layout_name = name.clone();
                let slugs_down = slugs.clone();
                let index_down = index;
                down.connect_clicked(move |_| {
                    let mut next = slugs_down.clone();
                    next.swap(index_down, index_down + 1);
                    with_store(&store_down, |db| {
                        let _ = db.reorder_aisles(&layout_name, &next);
                    });
                    rebuild_later(&content_down, &store_down, &parent_down);
                });
                row.add_suffix(&down);
            }

            let edit = gtk::Button::from_icon_name("document-edit-symbolic");
            edit.add_css_class("flat");
            edit.set_tooltip_text(Some(text::RENAME));
            let store_edit = store.clone();
            let content_edit = content.clone();
            let parent_edit = parent.clone();
            let layout_name = name.clone();
            let slug = aisle.slug.clone();
            let aisle_name = aisle.name.clone();
            edit.connect_clicked(move |_| {
                let store_edit = store_edit.clone();
                let content_edit = content_edit.clone();
                let parent_done = parent_edit.clone();
                let layout_done = layout_name.clone();
                let slug_done = slug.clone();
                let aisle_for_ask = aisle_name.clone();
                let parent_for_ask = parent_done.clone();
                ask_name(
                    &parent_for_ask,
                    "Rename aisle",
                    &aisle_for_ask,
                    move |new_name| {
                        with_store(&store_edit, |db| {
                            let _ = db.rename_aisle(&layout_done, &slug_done, &new_name);
                        });
                        rebuild(&content_edit, &store_edit, &parent_done);
                    },
                );
            });
            row.add_suffix(&edit);

            let remove = gtk::Button::from_icon_name("user-trash-symbolic");
            remove.add_css_class("flat");
            remove.set_tooltip_text(Some(text::DELETE));
            let store_remove = store.clone();
            let content_remove = content.clone();
            let parent_remove = parent.clone();
            let layout_name = name.clone();
            let slug = aisle.slug.clone();
            remove.connect_clicked(move |_| {
                with_store(&store_remove, |db| {
                    let _ = db.remove_aisle(&layout_name, &slug);
                });
                rebuild_later(&content_remove, &store_remove, &parent_remove);
            });
            row.add_suffix(&remove);

            let drag = gtk::DragSource::new();
            drag.set_actions(gtk::gdk::DragAction::MOVE);
            let slug_drag = aisle.slug.clone();
            drag.connect_prepare(move |_, _, _| {
                Some(gtk::gdk::ContentProvider::for_value(&slug_drag.to_value()))
            });
            row.add_controller(drag);
            let drop = gtk::DropTarget::new(glib::Type::STRING, gtk::gdk::DragAction::MOVE);
            let store_drop = store.clone();
            let content_drop = content.clone();
            let parent_drop = parent.clone();
            let layout_name = name.clone();
            let slugs_drop = slugs.clone();
            let index_drop = index;
            drop.connect_drop(move |_target, value, _x, _y| {
                let Ok(source) = value.get::<String>() else {
                    return false;
                };
                let Some(from) = slugs_drop.iter().position(|slug| slug == &source) else {
                    return false;
                };
                if from == index_drop {
                    return false;
                }
                let mut next = slugs_drop.clone();
                let moved = next.remove(from);
                let insert_at = if from < index_drop {
                    index_drop - 1
                } else {
                    index_drop
                };
                next.insert(insert_at, moved);
                with_store(&store_drop, |db| {
                    let _ = db.reorder_aisles(&layout_name, &next);
                });
                rebuild_later(&content_drop, &store_drop, &parent_drop);
                true
            });
            row.add_controller(drop);
            group.add(&row);
        }

        let add_aisle = gtk::Button::with_label(text::ADD_AISLE);
        add_aisle.add_css_class("flat");
        let store_add = store.clone();
        let content_add = content.clone();
        let parent_add = parent.clone();
        let layout_name = name.clone();
        add_aisle.connect_clicked(move |_| {
            let store_add = store_add.clone();
            let content_add = content_add.clone();
            let parent_done = parent_add.clone();
            let layout_done = layout_name.clone();
            let parent_for_ask = parent_done.clone();
            ask_name(&parent_for_ask, text::ADD_AISLE, "", move |aisle_name| {
                with_store(&store_add, |db| {
                    let _ = db.add_aisle(&layout_done, &aisle_name);
                });
                rebuild(&content_add, &store_add, &parent_done);
            });
        });
        group.add(&add_aisle);

        let delete_store = gtk::Button::with_label("Delete store");
        delete_store.add_css_class("destructive-action");
        delete_store.set_margin_top(6);
        let store_delete = store.clone();
        let content_delete = content.clone();
        let parent_delete = parent.clone();
        let layout_name = name.clone();
        delete_store.connect_clicked(move |_| {
            with_store(&store_delete, |db| {
                let _ = db.delete_layout(&layout_name);
            });
            rebuild_later(&content_delete, &store_delete, &parent_delete);
        });
        group.add(&delete_store);
        content.append(&group);
    }

    let add_store = gtk::Button::with_label(text::ADD_STORE);
    add_store.add_css_class("suggested-action");
    let store_new = store.clone();
    let content_new = content.clone();
    let parent_new = parent.clone();
    add_store.connect_clicked(move |_| {
        let store_new = store_new.clone();
        let content_new = content_new.clone();
        let parent_done = parent_new.clone();
        let parent_for_ask = parent_done.clone();
        ask_name(&parent_for_ask, text::ADD_STORE, "", move |name| {
            with_store(&store_new, |db| {
                let _ = db.create_layout(&name);
            });
            rebuild(&content_new, &store_new, &parent_done);
        });
    });
    content.append(&add_store);

    let restore = gtk::Button::with_label(text::RESTORE_STORES);
    let store_restore = store.clone();
    let content_restore = content.clone();
    let parent_restore = parent.clone();
    restore.connect_clicked(move |_| {
        with_store(&store_restore, |db| {
            let _ = db.restore_builtin_layouts();
        });
        rebuild_later(&content_restore, &store_restore, &parent_restore);
    });
    content.append(&restore);

    let note = gtk::Label::new(Some(
        "Coop Mega and Rema 1000 are editable guesses, not official floor plans.",
    ));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("dim-label");
    content.append(&note);
}

fn rebuild_later(content: &gtk::Box, store: &Arc<Mutex<Store>>, parent: &gtk::Widget) {
    let content = content.clone();
    let store = store.clone();
    let parent = parent.clone();
    glib::idle_add_local_once(move || rebuild(&content, &store, &parent));
}

fn ask_name(parent: &gtk::Widget, title: &str, current: &str, done: impl FnOnce(String) + 'static) {
    let done = std::rc::Rc::new(std::cell::RefCell::new(Some(done)));
    let entry = gtk::Entry::new();
    entry.set_text(current);
    let dialog = adw::AlertDialog::new(Some(title), None);
    dialog.set_extra_child(Some(&entry));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("ok", "Save");
    dialog.set_default_response(Some("ok"));
    let entry_for = entry.clone();
    dialog.connect_response(None, move |dialog, response| {
        if response == "ok" {
            let name = entry_for.text().trim().to_string();
            if !name.is_empty()
                && let Some(done) = done.borrow_mut().take()
            {
                done(name);
            }
        }
        dialog.close();
    });
    dialog.present(Some(parent));
    entry.grab_focus();
}

fn with_store<T>(store: &Mutex<Store>, body: impl FnOnce(&Store) -> T) -> T {
    let guard = store.lock().unwrap_or_else(|err| err.into_inner());
    body(&guard)
}
