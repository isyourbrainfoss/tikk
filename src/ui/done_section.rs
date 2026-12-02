// SPDX-License-Identifier: GPL-3.0-or-later
//! Collapsed "Done (N)" block under the open tasks.

use std::cell::Cell;
use std::rc::Rc;

use gtk::prelude::*;

#[derive(Clone)]
pub struct DoneSection {
    pub root: gtk::Box,
    pub list: gtk::ListBox,
    button: gtk::Button,
    open: Rc<Cell<bool>>,
}

impl DoneSection {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let button = gtk::Button::with_label("Done (0)");
        button.add_css_class("done-toggle");
        button.add_css_class("flat");
        button.set_halign(gtk::Align::Fill);
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.set_visible(false);
        root.append(&button);
        root.append(&list);
        let open = Rc::new(Cell::new(false));
        let list_toggle = list.clone();
        let open_flag = open.clone();
        button.connect_clicked(move |_| {
            let next = !open_flag.get();
            open_flag.set(next);
            list_toggle.set_visible(next);
        });
        Self {
            root,
            list,
            button,
            open,
        }
    }

    pub fn set_count(&self, count: usize) {
        self.button.set_label(&format!("Done ({count})"));
        if count == 0 {
            self.open.set(false);
            self.list.set_visible(false);
        }
    }

    pub fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
    }
}
