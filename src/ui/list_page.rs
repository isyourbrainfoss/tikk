// SPDX-License-Identifier: GPL-3.0-or-later
//! Open tasks, quick add, and the optional completed section.
//!
//! Checking a task hides it at once. The database write waits until the undo
//! toast ends, so a reload cannot commit or cancel that undo. The viewport
//! does not follow focus, and the scroll value is restored only after layout
//! has settled. The bottom spacer is not used to freeze an old upper bound.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;

use crate::model::{self, FlatTask};
use crate::order;
use crate::scroll_anchor;
use crate::store::{Store, Task};
use crate::stores::{self, Categorizer, SortInput};
use crate::view::{self, ListView};

use super::quick_add;
use super::task_row::{self, RowActions, TaskRow};
use super::text;

struct Provisional {
    generation: u64,
    kind: PendingKind,
    undo: Rc<Cell<bool>>,
}

enum PendingKind {
    Complete { ids: Vec<i64> },
    Advance { id: i64 },
    Delete { ids: Vec<i64> },
    Sort { previous: Vec<(i64, Option<i64>)> },
}

struct LiveRow {
    id: i64,
    widgets: TaskRow,
}

struct State {
    store: Arc<Mutex<Store>>,
    list_id: Option<i64>,
    collapsed: HashSet<i64>,
    provisional: Option<Provisional>,
    generation: u64,
    overlay: adw::ToastOverlay,
    toast: Option<adw::Toast>,
    on_edit: Rc<dyn Fn()>,
    rows: Vec<LiveRow>,
    show_completed: bool,
    view: ListView,
    /// The server lets this user read the list but not write it.
    read_only: bool,
}

#[derive(Clone)]
pub struct ListPage {
    pub scrolled: gtk::ScrolledWindow,
    pub top_bar: gtk::Box,
    pub bottom_bar: gtk::Box,
    content: gtk::Box,
    open_list: gtk::ListBox,
    done_title: gtk::Label,
    done_list: gtk::ListBox,
    spacer: gtk::Box,
    quick_top: gtk::Entry,
    quick_bottom: gtk::Entry,
    note_top: gtk::Box,
    note_bottom: gtk::Box,
    state: Rc<RefCell<State>>,
}

impl ListPage {
    pub fn new(
        store: Arc<Mutex<Store>>,
        overlay: &adw::ToastOverlay,
        on_edit: Rc<dyn Fn()>,
    ) -> Self {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let open_list = gtk::ListBox::new();
        open_list.set_selection_mode(gtk::SelectionMode::None);
        open_list.add_css_class("boxed-list");
        open_list.set_can_focus(true);
        let done_title = gtk::Label::new(Some(text::COMPLETED_SECTION));
        done_title.add_css_class("heading");
        done_title.set_halign(gtk::Align::Start);
        done_title.set_margin_top(18);
        done_title.set_margin_bottom(6);
        done_title.set_margin_start(12);
        done_title.set_visible(false);
        let done_list = gtk::ListBox::new();
        done_list.set_selection_mode(gtk::SelectionMode::None);
        done_list.add_css_class("boxed-list");
        done_list.set_visible(false);
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        spacer.set_height_request(0);
        content.append(&open_list);
        content.append(&done_title);
        content.append(&done_list);
        content.append(&spacer);

        let viewport = gtk::Viewport::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        viewport.set_scroll_to_focus(false);
        viewport.set_child(Some(&content));
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.set_child(Some(&viewport));

        let quick_top = quick_add::entry(text::ADD_TASK);
        let quick_bottom = quick_add::entry(text::ADD_TASK);
        let note_top = read_only_note();
        let note_bottom = read_only_note();
        let top_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        top_bar.append(&quick_top);
        top_bar.append(&note_top);
        let bottom_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bottom_bar.append(&quick_bottom);
        bottom_bar.append(&note_bottom);
        bottom_bar.set_visible(false);

        let page = Self {
            scrolled,
            top_bar,
            bottom_bar,
            content,
            open_list,
            done_title,
            done_list,
            spacer,
            quick_top,
            quick_bottom,
            note_top,
            note_bottom,
            state: Rc::new(RefCell::new(State {
                store,
                list_id: None,
                collapsed: HashSet::new(),
                provisional: None,
                generation: 0,
                overlay: overlay.clone(),
                toast: None,
                on_edit,
                rows: Vec::new(),
                show_completed: false,
                view: ListView::manual(false),
                read_only: false,
            })),
        };
        let created = page.clone();
        page.quick_top
            .connect_activate(move |entry| created.add_from(entry));
        let created = page.clone();
        page.quick_bottom
            .connect_activate(move |entry| created.add_from(entry));
        page
    }

    pub fn set_phone(&self, phone: bool) {
        self.top_bar.set_visible(!phone);
        self.bottom_bar.set_visible(phone);
    }

    pub fn list_id(&self) -> Option<i64> {
        self.state.borrow().list_id
    }

    pub fn view(&self) -> ListView {
        self.state.borrow().view
    }

    pub fn is_read_only(&self) -> bool {
        self.state.borrow().read_only
    }

    /// A toast that does not touch a pending undo.
    pub fn notify(&self, title: &str) {
        let overlay = self.state.borrow().overlay.clone();
        // A custom title wraps. The plain title is cut at one line, and these
        // messages carry an item name and the reason.
        let label = gtk::Label::builder()
            .label(title)
            .wrap(true)
            .max_width_chars(34)
            .build();
        let toast = adw::Toast::new("");
        toast.set_custom_title(Some(&label));
        overlay.add_toast(toast);
    }

    /// Writes are blocked on a read-only list. UI hides the controls, so this
    /// only catches a path that was missed, and says why.
    fn blocked(&self) -> bool {
        if !self.is_read_only() {
            return false;
        }
        self.notify(text::READ_ONLY_NOTE);
        true
    }

    fn apply_read_only(&self) {
        let read_only = self.is_read_only();
        for entry in [&self.quick_top, &self.quick_bottom] {
            entry.set_visible(!read_only);
        }
        for note in [&self.note_top, &self.note_bottom] {
            note.set_visible(read_only);
        }
    }

    /// Show the open list another way. The choice is saved for this list
    /// only, on this device. Nothing is rewritten in the tasks, and the
    /// scroll position is held the same way a check-off holds it.
    pub fn set_view(&self, new_view: ListView) {
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let _ = with_store(&store, |db| db.set_list_view(list_id, new_view));
        self.state.borrow_mut().view = new_view;
        self.rebuild_preserving();
    }

    pub fn show_completed(&self) -> bool {
        self.state.borrow().show_completed
    }

    /// Same list keeps a pending undo. A different list commits it.
    pub fn show_list(&self, list_id: Option<i64>) {
        let same = self.state.borrow().list_id == list_id;
        if !same {
            self.finish_pending(false);
            self.state.borrow_mut().list_id = list_id;
            self.load_flags();
            self.rebuild();
            return;
        }
        self.refresh_keeping_pending();
    }

    /// Sync and other background reloads. Does not commit or cancel an undo.
    pub fn refresh_keeping_pending(&self) {
        self.load_flags();
        self.rebuild_preserving();
    }

    pub fn set_show_completed(&self, show: bool) {
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let _ = with_store(&store, |db| db.set_show_completed(list_id, show));
        self.state.borrow_mut().show_completed = show;
        self.rebuild_preserving();
    }

    pub fn sort_by_store(&self, store_name: &str) {
        if self.blocked() {
            return;
        }
        self.finish_pending(false);
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let planned = with_store(&store, |db| -> Result<_, String> {
            let layout = db
                .layout_by_name(store_name)
                .map_err(|err| err.to_string())?
                .ok_or_else(|| format!("no store named {store_name}"))?;
            let tasks = db.tasks(list_id).map_err(|err| err.to_string())?;
            let learned = db.learned_categories().map_err(|err| err.to_string())?;
            let inputs = top_level_inputs(&tasks);
            let previous: Vec<(i64, Option<i64>)> = inputs
                .iter()
                .map(|item| (item.id, item.sort_order))
                .collect();
            let changes = stores::plan_store_sort(&inputs, &layout, &learned);
            for (id, order) in &changes {
                db.set_sort_order(*id, *order)
                    .map_err(|err| err.to_string())?;
            }
            db.set_store_name(list_id, Some(layout.name.as_str()))
                .map_err(|err| err.to_string())?;
            Ok((changes.len(), previous, layout.name))
        });
        let Ok((count, previous, name)) = planned else {
            return;
        };
        self.rebuild_preserving();
        if count == 0 {
            self.toast_note(&text::already_sorted(&name));
            return;
        }
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        self.state.borrow_mut().provisional = Some(Provisional {
            generation,
            kind: PendingKind::Sort { previous },
            undo: undo.clone(),
        });
        self.toast(&text::sorted(&name), undo, generation);
    }

    pub fn testing_value(&self) -> f64 {
        self.scrolled.vadjustment().value()
    }

    pub fn testing_upper(&self) -> f64 {
        self.scrolled.vadjustment().upper()
    }

    pub fn testing_scroll_to(&self, value: f64) {
        self.scrolled.vadjustment().set_value(value);
    }

    pub fn testing_first_visible(&self) -> Option<i64> {
        let adj = self.scrolled.vadjustment();
        let geoms = self.geoms();
        scroll_anchor::capture(&geoms, adj.value(), adj.upper(), adj.page_size(), &[])
            .map(|anchor| anchor.row_id)
    }

    pub fn testing_title_width(&self, id: i64) -> i32 {
        self.state
            .borrow()
            .rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.widgets.title.width())
            .unwrap_or(0)
    }

    /// Keyboard focus on the checkbox, then activate it the way a click does.
    pub fn testing_focus_and_activate(&self, id: i64) -> Result<(), String> {
        let check = self
            .state
            .borrow()
            .rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.widgets.check.clone())
            .ok_or_else(|| format!("no row {id}"))?;
        if !check.grab_focus() {
            return Err("checkbox did not take keyboard focus".into());
        }
        if !check.activate() {
            return Err("checkbox did not activate".into());
        }
        Ok(())
    }

    pub fn testing_child_revealed(&self, id: i64) -> Option<bool> {
        self.state
            .borrow()
            .rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| {
                row.widgets.revealer.reveals_child() && row.widgets.revealer.is_child_revealed()
            })
    }

    pub fn testing_undo(&self) {
        let toast = self.state.borrow().toast.clone();
        if let Some(provisional) = self.state.borrow().provisional.as_ref() {
            provisional.undo.set(true);
        }
        if let Some(toast) = toast {
            toast.dismiss();
        } else {
            self.finish_pending(true);
        }
    }

    pub fn testing_commit(&self) {
        let toast = self.state.borrow().toast.clone();
        if let Some(toast) = toast {
            toast.dismiss();
        } else {
            self.finish_pending(false);
        }
    }

    /// A sync reload: keep the pending undo and the scroll position.
    pub fn testing_external_refresh(&self) {
        self.refresh_keeping_pending();
    }

    pub fn testing_task_completed(&self, id: i64) -> bool {
        let store = self.state.borrow().store.clone();
        with_store(&store, |db| {
            db.task(id).ok().is_some_and(|task| task_closed(&task))
        })
    }

    fn add_from(&self, entry: &gtk::Entry) {
        let text = entry.text().trim().to_string();
        if text.is_empty() || self.blocked() {
            return;
        }
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        // The phone entry sits under the list, so a new item goes to the end,
        // next to where it was typed. The desktop entry sits on top, so a new
        // item goes first (as in Nextcloud Tasks).
        let at_end = self.bottom_bar.is_visible();
        let order = with_store(&store, |db| {
            db.tasks(list_id).ok().map(|tasks| {
                let orders = tasks
                    .iter()
                    .filter(|task| task.parent_uid.is_none())
                    .filter_map(|task| task.sort_order);
                if at_end {
                    orders.max().map(|order| order + 1).unwrap_or(0)
                } else {
                    orders.min().map(|order| order - 1).unwrap_or(0)
                }
            })
        });
        let Some(order) = order else {
            return;
        };
        if with_store(&store, |db| {
            db.create_task(list_id, &text, None, Some(order))
        })
        .is_err()
        {
            return;
        }
        entry.set_text("");
        if at_end {
            self.rebuild();
        } else {
            self.rebuild_preserving();
        }
        let on_edit = self.state.borrow().on_edit.clone();
        on_edit();
        // Keep typing: the rebuild and the list reload can move focus, so take
        // it back once they are done. On the phone, show the new last item.
        let entry = entry.clone();
        let page = self.clone();
        gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
            entry.grab_focus();
            if at_end {
                let adj = page.scrolled.vadjustment();
                adj.set_value(adj.upper() - adj.page_size());
            }
        });
    }

    fn begin_check(&self, id: i64) {
        if self.blocked() {
            self.rebuild_preserving();
            return;
        }
        self.finish_pending(false);
        let store = self.state.borrow().store.clone();
        let task = with_store(&store, |db| db.task(id).ok());
        let Some(task) = task else {
            return;
        };
        if task_closed(&task) {
            return;
        }
        let now = crate::ics::stamp_now();
        let preview = crate::ics::finish(&task.raw_ics, &now);
        if let Ok(preview) = preview.as_ref()
            && preview.advanced
        {
            let when = preview.next_label.clone().unwrap_or_default();
            self.begin_advance(id, &task.summary, &when);
            return;
        }
        let unsupported = preview.is_ok_and(|preview| preview.unsupported_repeat);
        let ids = self.closure_of(id, false);
        if ids.is_empty() {
            return;
        }
        self.focus_neighbor(&ids);
        for id in &ids {
            self.hide_row(*id, true);
        }
        self.hold_anchor(&ids);
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        self.state.borrow_mut().provisional = Some(Provisional {
            generation,
            kind: PendingKind::Complete { ids },
            undo: undo.clone(),
        });
        let title = if unsupported {
            text::done_repeat_kept(&task.summary)
        } else {
            text::done(&task.summary)
        };
        self.toast(&title, undo, generation);
    }

    fn begin_advance(&self, id: i64, name: &str, when: &str) {
        self.with_row(id, |row| row.set_checked_silently(false));
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        self.state.borrow_mut().provisional = Some(Provisional {
            generation,
            kind: PendingKind::Advance { id },
            undo: undo.clone(),
        });
        self.toast(&text::next_occurrence(name, when), undo, generation);
    }

    fn begin_delete(&self, id: i64) {
        if self.blocked() {
            return;
        }
        self.finish_pending(false);
        let name = {
            let store = self.state.borrow().store.clone();
            with_store(&store, |db| {
                db.task(id)
                    .ok()
                    .map(|task| task.summary)
                    .unwrap_or_default()
            })
        };
        let ids = self.closure_of(id, true);
        if ids.is_empty() {
            return;
        }
        self.focus_neighbor(&ids);
        for id in &ids {
            self.hide_row(*id, false);
        }
        self.hold_anchor(&ids);
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        self.state.borrow_mut().provisional = Some(Provisional {
            generation,
            kind: PendingKind::Delete { ids },
            undo: undo.clone(),
        });
        self.toast(&text::deleted(&name), undo, generation);
    }

    fn bump(&self) -> u64 {
        let mut state = self.state.borrow_mut();
        state.generation += 1;
        state.generation
    }

    fn toast(&self, title: &str, undo: Rc<Cell<bool>>, generation: u64) {
        self.dismiss_toast_widget();
        let toast = adw::Toast::new(title);
        toast.set_use_markup(false);
        toast.set_button_label(Some(text::UNDO));
        toast.set_timeout(5);
        let undo_click = undo.clone();
        toast.connect_button_clicked(move |_| undo_click.set(true));
        let page = self.clone();
        toast.connect_dismissed(move |_| {
            let undone = undo.get();
            page.finish_generation(generation, undone);
        });
        self.state.borrow().overlay.add_toast(toast.clone());
        self.state.borrow_mut().toast = Some(toast);
    }

    fn toast_note(&self, title: &str) {
        self.dismiss_toast_widget();
        let toast = adw::Toast::new(title);
        toast.set_use_markup(false);
        toast.set_timeout(3);
        self.state.borrow().overlay.add_toast(toast.clone());
        self.state.borrow_mut().toast = Some(toast);
    }

    fn dismiss_toast_widget(&self) {
        // Take the toast out before dismissing it: `dismissed` runs synchronously
        // and finishes the pending action, which borrows the state again.
        let toast = self.state.borrow_mut().toast.take();
        if let Some(toast) = toast {
            toast.dismiss();
        }
    }

    fn finish_pending(&self, undo: bool) {
        let generation = self
            .state
            .borrow()
            .provisional
            .as_ref()
            .map(|pending| pending.generation);
        if let Some(generation) = generation {
            self.finish_generation(generation, undo);
        }
    }

    fn finish_generation(&self, generation: u64, undo: bool) {
        let pending = {
            let mut state = self.state.borrow_mut();
            match state.provisional.as_ref() {
                Some(pending) if pending.generation == generation => state.provisional.take(),
                _ => None,
            }
        };
        let Some(pending) = pending else {
            return;
        };
        if undo {
            if let PendingKind::Sort { previous } = pending.kind {
                self.restore_orders(&previous);
            }
            self.rebuild_preserving();
            return;
        }
        let store = self.state.borrow().store.clone();
        let on_edit = self.state.borrow().on_edit.clone();
        match pending.kind {
            PendingKind::Complete { ids } => {
                with_store(&store, |db| {
                    for id in &ids {
                        let _ = db.set_completed(*id, true);
                    }
                });
                self.rebuild_preserving();
                on_edit();
            }
            PendingKind::Advance { id } => {
                with_store(&store, |db| {
                    let _ = db.set_completed(id, true);
                });
                self.rebuild_preserving();
                on_edit();
            }
            PendingKind::Delete { ids } => {
                with_store(&store, |db| {
                    for id in &ids {
                        let Ok(task) = db.task(*id) else {
                            continue;
                        };
                        let synced = task.href.is_some()
                            || db
                                .list(task.list_id)
                                .ok()
                                .and_then(|list| list.href)
                                .is_some();
                        if synced {
                            let _ = db.tombstone(*id);
                        } else {
                            let _ = db.remove_task(*id);
                        }
                    }
                });
                self.rebuild_preserving();
                on_edit();
            }
            PendingKind::Sort { .. } => on_edit(),
        }
    }

    fn restore_orders(&self, previous: &[(i64, Option<i64>)]) {
        let store = self.state.borrow().store.clone();
        with_store(&store, |db| {
            for (id, order) in previous {
                let Some(order) = order else {
                    continue;
                };
                let current = db.task(*id).ok().and_then(|task| task.sort_order);
                if current != Some(*order) {
                    let _ = db.set_sort_order(*id, *order);
                }
            }
        });
    }

    fn closure_of(&self, id: i64, include_done: bool) -> Vec<i64> {
        let Some(list_id) = self.list_id() else {
            return Vec::new();
        };
        let store = self.state.borrow().store.clone();
        let tasks = with_store(&store, |db| db.tasks(list_id).unwrap_or_default());
        let pool: Vec<FlatTask> = tasks
            .iter()
            .filter(|task| include_done || !task_closed(task))
            .map(flat)
            .collect();
        let tree = model::build_tree(&pool);
        let mut ids = model::completion_closure(&tree, id);
        if ids.is_empty() {
            ids.push(id);
        }
        ids
    }

    fn load_flags(&self) {
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let (show, list_view, read_only) = with_store(&store, |db| {
            let list = db.list(list_id).ok();
            let show = list.as_ref().is_some_and(|list| list.show_completed);
            let read_only = list.as_ref().is_some_and(|list| list.read_only);
            (show, saved_view(db, list_id), read_only)
        });
        {
            let mut state = self.state.borrow_mut();
            state.show_completed = show;
            state.view = list_view;
            state.read_only = read_only;
        }
        self.apply_read_only();
    }

    fn rebuild_preserving(&self) {
        self.preserve_value(&[], || {});
        self.rebuild();
    }

    fn rebuild(&self) {
        let Some(list_id) = self.list_id() else {
            self.clear_rows();
            return;
        };
        let store = self.state.borrow().store.clone();
        let tasks = with_store(&store, |db| db.tasks(list_id).unwrap_or_default());
        let show_completed = self.state.borrow().show_completed;
        let collapsed = self.state.borrow().collapsed.clone();
        let (hidden, strike) = pending_sets(&self.state.borrow().provisional);

        let open_flat: Vec<FlatTask> = tasks
            .iter()
            .filter(|task| !task_closed(task) && !hidden.contains(&task.id))
            .map(flat)
            .collect();
        let done_flat: Vec<FlatTask> = if show_completed {
            tasks
                .iter()
                .filter(|task| task_closed(task) && !hidden.contains(&task.id))
                .map(flat)
                .collect()
        } else {
            Vec::new()
        };
        let open_nodes = model::build_tree(&open_flat);
        let done_nodes = model::build_tree(&done_flat);
        let by_id: HashMap<i64, &Task> = tasks.iter().map(|task| (task.id, task)).collect();
        let list_view = self.state.borrow().view;
        let (open_nodes, headers) = with_store(&store, |db| {
            arrange_roots(db, list_id, open_nodes, &by_id, list_view)
        });
        let mut open_rows = Vec::new();
        flatten(
            &open_nodes,
            &by_id,
            &collapsed,
            &strike,
            false,
            0,
            &mut open_rows,
        );
        let mut done_rows = Vec::new();
        flatten(
            &done_nodes,
            &by_id,
            &collapsed,
            &strike,
            true,
            0,
            &mut done_rows,
        );

        self.park_focus();
        self.clear_rows();
        let mut kept = Vec::new();
        for spec in &open_rows {
            if spec.depth == 0
                && let Some(header) = headers.get(&spec.id)
            {
                self.open_list.append(&section_row(header));
            }
            let widgets = self.make_row(spec);
            self.open_list.append(&widgets.row);
            kept.push(LiveRow {
                id: spec.id,
                widgets,
            });
        }
        let show_done = !done_rows.is_empty();
        self.done_title.set_visible(show_done);
        self.done_list.set_visible(show_done);
        for spec in &done_rows {
            let widgets = self.make_row(spec);
            self.done_list.append(&widgets.row);
            kept.push(LiveRow {
                id: spec.id,
                widgets,
            });
        }
        self.state.borrow_mut().rows = kept;
    }

    fn make_row(&self, spec: &Shown) -> TaskRow {
        let page = self.clone();
        let id = spec.id;
        let toggle: Rc<dyn Fn(bool)> = Rc::new(move |active| page.on_toggle(id, active));
        let page = self.clone();
        let expand: Rc<dyn Fn()> = Rc::new(move || page.toggle_expand(id));
        let page = self.clone();
        let subtask: Rc<dyn Fn(String)> = Rc::new(move |summary| page.add_subtask(id, &summary));
        let page = self.clone();
        let delete: Rc<dyn Fn()> = Rc::new(move || page.begin_delete(id));
        let page = self.clone();
        let rename: Rc<dyn Fn()> = Rc::new(move || page.prompt_rename_task(id));
        let page = self.clone();
        let move_by: Rc<dyn Fn(isize)> = Rc::new(move |delta| page.move_task(id, delta));
        let page = self.clone();
        let category: Rc<dyn Fn()> = Rc::new(move || page.prompt_category(id));
        let widgets = task_row::TaskRow::new(
            &task_row::RowSpec {
                id: spec.id,
                depth: spec.depth,
                summary: spec.summary.clone(),
                strike: spec.strike,
                checked: spec.checked,
                has_children: spec.has_children,
                expanded: spec.expanded,
                reorder: self.state.borrow().view.sort == view::SortMode::Manual,
                read_only: self.state.borrow().read_only,
            },
            RowActions {
                toggle,
                expand,
                subtask,
                delete,
                rename,
                move_by,
                category,
            },
        );
        let page = self.clone();
        let target = spec.id;
        let row_for_height = widgets.row.clone();
        let drop = gtk::DropTarget::new(i64::static_type(), gtk::gdk::DragAction::MOVE);
        drop.connect_drop(move |_target, value, _x, y| {
            let Ok(source) = value.get::<i64>() else {
                return false;
            };
            let height = f64::from(row_for_height.height()).max(1.0);
            page.handle_drop(source, target, y, height);
            true
        });
        if !self.state.borrow().read_only {
            widgets.row.add_controller(drop);
        }
        widgets
    }

    fn on_toggle(&self, id: i64, active: bool) {
        if self.blocked() {
            self.rebuild_preserving();
            return;
        }
        let stored_closed = {
            let store = self.state.borrow().store.clone();
            with_store(&store, |db| {
                db.task(id).ok().is_some_and(|task| task_closed(&task))
            })
        };
        if stored_closed {
            if !active {
                let store = self.state.borrow().store.clone();
                with_store(&store, |db| {
                    let _ = db.set_completed(id, false);
                });
                self.rebuild_preserving();
                (self.state.borrow().on_edit)();
            }
            return;
        }
        if active {
            self.begin_check(id);
        } else if self.provisional_has(id) {
            if let Some(pending) = self.state.borrow_mut().provisional.as_mut() {
                pending.undo.set(true);
            }
            self.finish_pending(true);
        }
    }

    fn provisional_has(&self, id: i64) -> bool {
        match &self.state.borrow().provisional {
            Some(Provisional {
                kind: PendingKind::Complete { ids },
                ..
            }) => ids.contains(&id),
            Some(Provisional {
                kind: PendingKind::Advance { id: pending },
                ..
            }) => *pending == id,
            _ => false,
        }
    }

    fn toggle_expand(&self, id: i64) {
        let mut state = self.state.borrow_mut();
        if !state.collapsed.insert(id) {
            state.collapsed.remove(&id);
        }
        drop(state);
        self.rebuild_preserving();
    }

    fn add_subtask(&self, parent_id: i64, summary: &str) {
        if self.blocked() {
            return;
        }
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let created = with_store(&store, |db| {
            let parent = db.task(parent_id).ok()?;
            let order = db
                .tasks(list_id)
                .ok()?
                .iter()
                .filter(|task| task.parent_uid.as_deref() == Some(parent.uid.as_str()))
                .filter_map(|task| task.sort_order)
                .min()
                .map(|order| order - 1)
                .unwrap_or(0);
            db.create_task(list_id, summary, Some(&parent.uid), Some(order))
                .ok()
        });
        if created.is_some() {
            self.state.borrow_mut().collapsed.remove(&parent_id);
            self.rebuild_preserving();
            (self.state.borrow().on_edit)();
        }
    }

    fn move_task(&self, id: i64, delta: isize) {
        if self.blocked() {
            return;
        }
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let changed = with_store(&store, |db| -> Vec<(i64, i64)> {
            let Ok(tasks) = db.tasks(list_id) else {
                return Vec::new();
            };
            let Some(task) = tasks.iter().find(|task| task.id == id) else {
                return Vec::new();
            };
            let siblings = sibling_ids(&tasks, task.parent_uid.as_deref(), task_closed(task));
            let Some(index) = siblings.iter().position(|item| *item == id) else {
                return Vec::new();
            };
            let target = index as isize + delta;
            if target < 0 || target >= siblings.len() as isize {
                return Vec::new();
            }
            let current = orders_of(&tasks);
            order::orders_after_move(&siblings, &current, id, target as usize)
        });
        if changed.is_empty() {
            return;
        }
        self.write_orders(&changed);
        self.rebuild_preserving();
        (self.state.borrow().on_edit)();
    }

    fn handle_drop(&self, source: i64, target: i64, y: f64, height: f64) {
        if self.blocked() {
            return;
        }
        if source == target {
            return;
        }
        let zone = if y < height * 0.28 {
            DropZone::Before
        } else if y > height * 0.72 {
            DropZone::After
        } else {
            DropZone::Into
        };
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let applied = with_store(&store, |db| -> Result<(), ()> {
            let tasks = db.tasks(list_id).map_err(|_| ())?;
            let source_task = tasks
                .iter()
                .find(|task| task.id == source)
                .ok_or(())?
                .clone();
            let target_task = tasks
                .iter()
                .find(|task| task.id == target)
                .ok_or(())?
                .clone();
            if zone == DropZone::Into && is_ancestor(&tasks, source_task.uid.as_str(), &target_task)
            {
                return Err(());
            }
            let new_parent = if zone == DropZone::Into {
                Some(target_task.uid.clone())
            } else {
                target_task.parent_uid.clone()
            };
            if new_parent.as_deref() != source_task.parent_uid.as_deref() {
                db.set_parent(source, new_parent.as_deref())
                    .map_err(|_| ())?;
            }
            let tasks = db.tasks(list_id).map_err(|_| ())?;
            let source_task = tasks
                .iter()
                .find(|task| task.id == source)
                .ok_or(())?
                .clone();
            let mut siblings = sibling_ids(
                &tasks,
                source_task.parent_uid.as_deref(),
                task_closed(&source_task),
            );
            siblings.retain(|id| *id != source);
            let index = if zone == DropZone::Into {
                siblings.len()
            } else {
                let target_at = siblings
                    .iter()
                    .position(|id| *id == target)
                    .unwrap_or(siblings.len());
                if zone == DropZone::After {
                    target_at + 1
                } else {
                    target_at
                }
            };
            let current = orders_of(&tasks);
            let changes = order::orders_after_move(&siblings, &current, source, index);
            for (id, sort) in changes {
                db.set_sort_order(id, sort).map_err(|_| ())?;
            }
            Ok(())
        });
        if applied.is_ok() {
            self.rebuild_preserving();
            (self.state.borrow().on_edit)();
        }
    }

    fn write_orders(&self, changes: &[(i64, i64)]) {
        let store = self.state.borrow().store.clone();
        with_store(&store, |db| {
            for (id, order) in changes {
                let _ = db.set_sort_order(*id, *order);
            }
        });
    }

    fn prompt_rename_task(&self, id: i64) {
        if self.blocked() {
            return;
        }
        let store = self.state.borrow().store.clone();
        let Some(summary) = with_store(&store, |db| db.task(id).ok().map(|task| task.summary))
        else {
            return;
        };
        let entry = gtk::Entry::new();
        entry.set_text(&summary);
        let dialog = adw::AlertDialog::new(Some(text::RENAME), None);
        dialog.set_extra_child(Some(&entry));
        dialog.add_response("cancel", text::CANCEL);
        dialog.add_response("rename", text::RENAME);
        dialog.set_default_response(Some("rename"));
        let page = self.clone();
        let entry_for_dialog = entry.clone();
        dialog.connect_response(None, move |dialog, response| {
            if response == "rename" {
                let name = entry_for_dialog.text().trim().to_string();
                if !name.is_empty() {
                    let store = page.state.borrow().store.clone();
                    with_store(&store, |db| {
                        let _ = db.set_summary(id, &name);
                    });
                    page.rebuild_preserving();
                    (page.state.borrow().on_edit)();
                }
            }
            dialog.close();
        });
        if let Some(root) = self.scrolled.root() {
            dialog.present(Some(&root));
        }
        entry.grab_focus();
    }

    fn prompt_category(&self, id: i64) {
        if self.blocked() {
            return;
        }
        let Some(list_id) = self.list_id() else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let (summary, layouts, current) = with_store(&store, |db| {
            let summary = db
                .task(id)
                .ok()
                .map(|task| task.summary)
                .unwrap_or_default();
            let layouts = db.layouts().unwrap_or_default();
            let current = db.list(list_id).ok().and_then(|list| list.store_name);
            (summary, layouts, current)
        });
        if layouts.is_empty() {
            return;
        }
        let names: Vec<String> = layouts.iter().map(|layout| layout.name.clone()).collect();
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let dropdown = gtk::DropDown::from_strings(&name_refs);
        if let Some(current) = current.as_ref()
            && let Some(index) = names.iter().position(|name| name == current)
        {
            dropdown.set_selected(index as u32);
        }
        let aisle_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let dialog = adw::AlertDialog::new(Some(text::SET_CATEGORY), Some(&summary));
        let layouts_for_fill = layouts.clone();
        let fill = Rc::new({
            let aisle_box = aisle_box.clone();
            let dropdown = dropdown.clone();
            let page = self.clone();
            let summary = summary.clone();
            let dialog = dialog.clone();
            move || {
                while let Some(child) = aisle_box.first_child() {
                    aisle_box.remove(&child);
                }
                let index = dropdown.selected() as usize;
                let Some(layout) = layouts_for_fill.get(index) else {
                    return;
                };
                for aisle in &layout.categories {
                    let button = gtk::Button::with_label(&aisle.name);
                    button.add_css_class("flat");
                    let slug = aisle.slug.clone();
                    let aisle_name = aisle.name.clone();
                    let layout_name = layout.name.clone();
                    let task_id = id;
                    let page = page.clone();
                    let summary = summary.clone();
                    let dialog = dialog.clone();
                    button.connect_clicked(move |_| {
                        let store = page.state.borrow().store.clone();
                        let Some(list_id) = page.list_id() else {
                            return;
                        };
                        with_store(&store, |db| {
                            let _ = db.learn_category(&summary, &slug);
                            let _ = db.set_store_name(list_id, Some(&layout_name));
                            // The tag travels with the task, so Nextcloud Tasks
                            // shows it and a second device groups the same way.
                            let _ = db.set_categories(task_id, std::slice::from_ref(&aisle_name));
                        });
                        page.rebuild_preserving();
                        (page.state.borrow().on_edit)();
                        page.toast_note(&text::category_set(&summary, &aisle_name));
                        dialog.close();
                    });
                    aisle_box.append(&button);
                }
            }
        });
        fill();
        let fill_again = fill.clone();
        dropdown.connect_selected_notify(move |_| fill_again());
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
        box_.append(&dropdown);
        box_.append(&aisle_box);
        dialog.set_extra_child(Some(&box_));
        dialog.add_response("close", text::CLOSE);
        dialog.connect_response(None, |dialog, _| {
            dialog.close();
        });
        if let Some(root) = self.scrolled.root() {
            dialog.present(Some(&root));
        }
    }

    fn hide_row(&self, id: i64, strike: bool) {
        self.with_row(id, |row| {
            if strike {
                let summary = row.title.text().to_string();
                row.set_summary(&summary, true);
                row.set_checked_silently(true);
            }
            row.revealer.set_reveal_child(false);
        });
    }

    fn with_row(&self, id: i64, body: impl FnOnce(&TaskRow)) {
        if let Some(row) = self.state.borrow().rows.iter().find(|row| row.id == id) {
            body(&row.widgets);
        }
    }

    fn focus_neighbor(&self, leaving: &[i64]) {
        let next = {
            let state = self.state.borrow();
            let position = state.rows.iter().position(|row| leaving.contains(&row.id));
            position.and_then(|index| {
                state
                    .rows
                    .iter()
                    .skip(index + 1)
                    .find(|row| !leaving.contains(&row.id))
                    .map(|row| row.widgets.check.clone())
                    .or_else(|| {
                        state
                            .rows
                            .iter()
                            .take(index)
                            .rev()
                            .find(|row| !leaving.contains(&row.id))
                            .map(|row| row.widgets.check.clone())
                    })
            })
        };
        if let Some(check) = next {
            check.grab_focus();
        } else {
            self.open_list.grab_focus();
        }
    }

    fn park_focus(&self) {
        self.open_list.grab_focus();
    }

    fn clear_rows(&self) {
        while let Some(child) = self.open_list.first_child() {
            self.open_list.remove(&child);
        }
        while let Some(child) = self.done_list.first_child() {
            self.done_list.remove(&child);
        }
        self.state.borrow_mut().rows.clear();
    }

    fn geoms(&self) -> Vec<scroll_anchor::RowGeom> {
        let state = self.state.borrow();
        state
            .rows
            .iter()
            .filter_map(|row| {
                let bounds = row.widgets.row.compute_bounds(&self.content)?;
                Some(scroll_anchor::RowGeom {
                    id: row.id,
                    y: f64::from(bounds.y()),
                    height: f64::from(bounds.height()),
                })
            })
            .collect()
    }

    fn row_y(&self, id: i64) -> Option<f64> {
        let state = self.state.borrow();
        let row = state.rows.iter().find(|row| row.id == id)?;
        let bounds = row.widgets.row.compute_bounds(&self.content)?;
        Some(f64::from(bounds.y()))
    }

    /// Keep the first visible row still while a revealer changes height.
    fn hold_anchor(&self, skip: &[i64]) {
        let adj = self.scrolled.vadjustment();
        let geoms = self.geoms();
        let Some(anchor) =
            scroll_anchor::capture(&geoms, adj.value(), adj.upper(), adj.page_size(), skip)
        else {
            return;
        };
        let relative = anchor.relative_y;
        let anchor_id = anchor.row_id;
        let page = self.clone();
        let ticks = Rc::new(Cell::new(0u8));
        let last_y = Rc::new(Cell::new(f64::NAN));
        let stable_for = Rc::new(Cell::new(0u8));
        self.scrolled.add_tick_callback(move |_, _| {
            let n = ticks.get();
            ticks.set(n.saturating_add(1));
            let Some(y) = page.row_y(anchor_id) else {
                return glib::ControlFlow::Break;
            };
            let adj = page.scrolled.vadjustment();
            let max_value = (adj.upper() - adj.page_size()).max(0.0);
            let desired = (y - relative).clamp(0.0, max_value);
            if (adj.value() - desired).abs() > 0.5 {
                adj.set_value(desired);
            }
            if (y - last_y.get()).abs() < 0.5 {
                stable_for.set(stable_for.get().saturating_add(1));
            } else {
                stable_for.set(0);
            }
            last_y.set(y);
            if n > 2 && stable_for.get() >= 2 || n > 40 {
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    /// Restore `target` once `upper` has stopped changing. The spacer is left
    /// at 0 so a check/undo cycle cannot grow a blank region.
    fn preserve_value(&self, skip: &[i64], _mutate: impl FnOnce()) {
        let adj = self.scrolled.vadjustment();
        let value = adj.value();
        let geoms = self.geoms();
        let removed = scroll_anchor::removed_above(&geoms, value, skip);
        let target = (value - removed).max(0.0);
        self.spacer.set_height_request(0);
        let page = self.clone();
        let ticks = Rc::new(Cell::new(0u8));
        let last_upper = Rc::new(Cell::new(-1.0));
        let stable_for = Rc::new(Cell::new(0u8));
        self.scrolled.add_tick_callback(move |_, _| {
            let n = ticks.get();
            ticks.set(n.saturating_add(1));
            let adj = page.scrolled.vadjustment();
            let upper = adj.upper();
            if (upper - last_upper.get()).abs() < 0.5 {
                stable_for.set(stable_for.get().saturating_add(1));
            } else {
                stable_for.set(0);
            }
            last_upper.set(upper);
            if page.spacer.height_request() > 0 {
                page.spacer.set_height_request(0);
                stable_for.set(0);
                return glib::ControlFlow::Continue;
            }
            if n < 2 || stable_for.get() < 2 {
                if n > 30 {
                    // Fall through and write the value anyway.
                } else {
                    return glib::ControlFlow::Continue;
                }
            }
            let max_value = (adj.upper() - adj.page_size()).max(0.0);
            let desired = target.clamp(0.0, max_value);
            if (adj.value() - desired).abs() > 0.5 {
                adj.set_value(desired);
            }
            glib::ControlFlow::Break
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropZone {
    Before,
    After,
    Into,
}

#[derive(Clone)]
struct Shown {
    id: i64,
    depth: u32,
    summary: String,
    strike: bool,
    checked: bool,
    has_children: bool,
    expanded: bool,
}

/// The line that replaces quick add on a list shared read-only.
fn read_only_note() -> gtk::Box {
    let note = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    note.add_css_class("read-only-note");
    note.set_visible(false);
    let icon = gtk::Image::from_icon_name("changes-prevent-symbolic");
    icon.set_valign(gtk::Align::Center);
    let label = gtk::Label::new(Some(text::READ_ONLY_NOTE));
    label.set_wrap(true);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    note.append(&icon);
    note.append(&label);
    note
}

fn section_row(title: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.set_selectable(false);
    row.set_activatable(false);
    row.set_can_focus(false);
    let label = gtk::Label::new(Some(title));
    label.add_css_class("aisle-header");
    label.add_css_class("dim-label");
    label.set_halign(gtk::Align::Start);
    row.set_child(Some(&label));
    row
}

/// The view saved for a list. A list that already had a store keeps its
/// aisle headers until the user turns them off.
pub(super) fn saved_view(db: &Store, list_id: i64) -> ListView {
    if let Ok(Some(saved)) = db.list_view(list_id) {
        return saved;
    }
    let has_store = db
        .list(list_id)
        .ok()
        .is_some_and(|list| list.store_name.is_some());
    ListView::manual(has_store)
}

/// Put the top-level rows in the order the view asks for and say which row
/// starts a group. Children stay inside their parent.
fn arrange_roots(
    db: &Store,
    list_id: i64,
    roots: Vec<model::Node>,
    by_id: &HashMap<i64, &Task>,
    list_view: ListView,
) -> (Vec<model::Node>, HashMap<i64, String>) {
    let layout = db
        .list(list_id)
        .ok()
        .and_then(|list| list.store_name)
        .and_then(|name| db.layout_by_name(&name).ok().flatten());
    let aisle_of = |name: &str| -> Option<usize> {
        layout.as_ref().and_then(|layout| {
            layout
                .categories
                .iter()
                .position(|aisle| aisle.name.eq_ignore_ascii_case(name))
        })
    };
    let mut items: Vec<view::Item> = Vec::new();
    let mut untagged: Vec<usize> = Vec::new();
    for node in &roots {
        let Some(task) = by_id.get(&node.id) else {
            continue;
        };
        let tag = task.categories().into_iter().next();
        let aisle = tag.as_deref().and_then(aisle_of);
        let category = match (&tag, aisle, &layout) {
            (Some(_), Some(index), Some(layout)) => {
                layout.categories.get(index).map(|aisle| aisle.name.clone())
            }
            (Some(tag), _, _) => Some(tag.clone()),
            _ => None,
        };
        if tag.is_none() {
            untagged.push(items.len());
        }
        items.push(view::Item {
            id: task.id,
            summary: task.summary.clone(),
            created: task.created,
            category,
            aisle,
        });
    }
    // No tag: ask the store's categoriser, as Sort by store does.
    if let Some(layout) = &layout
        && !untagged.is_empty()
    {
        let texts: Vec<stores::ItemText> = untagged
            .iter()
            .map(|&index| stores::ItemText {
                text: items[index].summary.clone(),
            })
            .collect();
        let chain = stores::ChainCategorizer {
            learned: db.learned_categories().unwrap_or_default(),
            keywords: stores::KeywordCategorizer,
        };
        for (&index, found) in untagged.iter().zip(chain.categorize(&texts, layout)) {
            if let Some(id) = found
                && let Some(aisle) = layout.categories.get(id.0)
            {
                items[index].category = Some(aisle.name.clone());
                items[index].aisle = Some(id.0);
            }
        }
    }
    let placed = view::arrange(&items, list_view, text::ANNET);
    let mut by_node: HashMap<i64, model::Node> =
        roots.into_iter().map(|node| (node.id, node)).collect();
    let mut ordered = Vec::with_capacity(placed.len());
    let mut headers = HashMap::new();
    for item in placed {
        if let Some(node) = by_node.remove(&item.id) {
            ordered.push(node);
        }
        if let Some(header) = item.header {
            headers.insert(item.id, header);
        }
    }
    // A root the tasks map did not know cannot be placed; keep it last.
    ordered.extend(by_node.into_values());
    (ordered, headers)
}

fn pending_sets(provisional: &Option<Provisional>) -> (HashSet<i64>, HashSet<i64>) {
    match provisional {
        Some(Provisional {
            kind: PendingKind::Delete { ids },
            ..
        }) => (ids.iter().copied().collect(), HashSet::new()),
        Some(Provisional {
            kind: PendingKind::Complete { ids },
            ..
        }) => (ids.iter().copied().collect(), ids.iter().copied().collect()),
        _ => (HashSet::new(), HashSet::new()),
    }
}

fn flatten(
    nodes: &[model::Node],
    by_id: &HashMap<i64, &Task>,
    collapsed: &HashSet<i64>,
    strike: &HashSet<i64>,
    in_done: bool,
    depth: u32,
    out: &mut Vec<Shown>,
) {
    for node in nodes {
        let Some(task) = by_id.get(&node.id) else {
            continue;
        };
        let expanded = !collapsed.contains(&task.id);
        out.push(Shown {
            id: task.id,
            depth,
            summary: task.summary.clone(),
            strike: in_done || strike.contains(&task.id),
            checked: in_done || strike.contains(&task.id),
            has_children: !node.children.is_empty(),
            expanded,
        });
        if expanded {
            flatten(
                &node.children,
                by_id,
                collapsed,
                strike,
                in_done,
                depth + 1,
                out,
            );
        }
    }
}

fn top_level_inputs(tasks: &[Task]) -> Vec<SortInput> {
    let open: Vec<FlatTask> = tasks
        .iter()
        .filter(|task| !task_closed(task))
        .map(flat)
        .collect();
    let tree = model::build_tree(&open);
    tree.iter()
        .filter_map(|node| {
            let task = tasks.iter().find(|task| task.id == node.id)?;
            Some(SortInput {
                id: task.id,
                summary: task.summary.clone(),
                sort_order: task.sort_order,
            })
        })
        .collect()
}

fn sibling_ids(tasks: &[Task], parent: Option<&str>, closed: bool) -> Vec<i64> {
    let pool: Vec<FlatTask> = tasks
        .iter()
        .filter(|task| task_closed(task) == closed)
        .map(flat)
        .collect();
    let tree = model::build_tree(&pool);
    fn find<'a>(
        nodes: &'a [model::Node],
        parent: Option<&str>,
        tasks: &[FlatTask],
    ) -> Option<&'a [model::Node]> {
        if parent.is_none() {
            return Some(nodes);
        }
        for node in nodes {
            let uid = tasks
                .iter()
                .find(|task| task.id == node.id)
                .map(|task| task.uid.as_str());
            if uid == parent {
                return Some(&node.children);
            }
            if let Some(found) = find(&node.children, parent, tasks) {
                return Some(found);
            }
        }
        None
    }
    // `tasks` here is the filtered flat list, matched by id.
    let nodes = find(&tree, parent, &pool).unwrap_or(&[]);
    nodes.iter().map(|node| node.id).collect()
}

fn orders_of(tasks: &[Task]) -> Vec<(i64, Option<i64>)> {
    tasks
        .iter()
        .map(|task| (task.id, task.sort_order))
        .collect()
}

fn is_ancestor(tasks: &[Task], ancestor_uid: &str, task: &Task) -> bool {
    if task.uid == ancestor_uid {
        return true;
    }
    let mut current = task.parent_uid.as_deref();
    let mut guard = 0;
    while let Some(parent) = current {
        if parent == ancestor_uid {
            return true;
        }
        current = tasks
            .iter()
            .find(|item| item.uid == parent)
            .and_then(|item| item.parent_uid.as_deref());
        guard += 1;
        if guard > 64 {
            break;
        }
    }
    false
}

fn task_closed(task: &Task) -> bool {
    task.completed
        || task
            .status
            .as_deref()
            .is_some_and(|status| status.eq_ignore_ascii_case("CANCELLED"))
}

fn flat(task: &Task) -> FlatTask {
    FlatTask {
        id: task.id,
        uid: task.uid.clone(),
        parent_uid: task.parent_uid.clone(),
        sort_order: task.sort_order,
        created_unix: task.created,
        dtstamp_unix: None,
        summary: task.summary.clone(),
        completed: task_closed(task),
    }
}

fn with_store<T>(store: &Mutex<Store>, body: impl FnOnce(&Store) -> T) -> T {
    let guard = store.lock().unwrap_or_else(|err| err.into_inner());
    body(&guard)
}

pub fn run_scroll_self_test() -> Result<(), String> {
    adw::init().map_err(|err| err.to_string())?;
    super::load_css();
    let store = Arc::new(Mutex::new(
        Store::open_memory().map_err(|err| err.to_string())?,
    ));
    let list_id = with_store(&store, |db| {
        db.create_list("Scroll", None)
            .map_err(|err| err.to_string())
    })?;
    let mut ids = Vec::new();
    for index in 0..40 {
        let summary = if index == 0 {
            "Grovbrød med solsikkefrø fra bakeriet på hjørnet, nok til hele uken og litt til"
        } else {
            ""
        };
        let summary = if summary.is_empty() {
            format!("Item {index:02}")
        } else {
            summary.to_string()
        };
        let task = with_store(&store, |db| {
            db.create_task(list_id, &summary, None, Some(index))
                .map_err(|err| err.to_string())
        })?;
        ids.push(task.id);
    }
    let overlay = adw::ToastOverlay::new();
    let page = ListPage::new(store.clone(), &overlay, Rc::new(|| {}));
    page.show_list(Some(list_id));
    let window = gtk::Window::new();
    window.set_default_size(360, 720);
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 0);
    box_.append(&page.top_bar);
    box_.append(&page.scrolled);
    window.set_child(Some(&box_));
    window.present();
    pump(40);
    let title_width = page.testing_title_width(ids[0]);
    if title_width < 80 {
        return Err(format!(
            "title is {title_width}px wide at 360px; a wrapping label collapsed"
        ));
    }
    let natural = page.testing_upper();
    if natural < 400.0 {
        return Err(format!("list did not lay out (upper {natural})"));
    }
    page.testing_scroll_to(700.0);
    pump(8);
    let before = page.testing_value();
    if (before - 700.0).abs() > 1.0 {
        return Err(format!("could not scroll to 700 (value {before})"));
    }
    let anchor = page
        .testing_first_visible()
        .ok_or_else(|| "no visible row".to_string())?;
    let target = *ids.get(30).ok_or_else(|| "missing row".to_string())?;
    if target == anchor {
        return Err("the checked row is the anchor; pick a row further down".into());
    }

    page.testing_focus_and_activate(target)?;
    pump(6);
    let during = page.testing_value();
    assert_scroll("check", before, during, &page)?;
    pump(24);
    if page.testing_child_revealed(target) != Some(false) {
        return Err("checked row did not leave the list".into());
    }
    assert_scroll("row removal", before, page.testing_value(), &page)?;

    page.testing_undo();
    pump(12);
    if page.testing_task_completed(target) {
        return Err("undo wrote the completion".into());
    }
    if page.testing_child_revealed(target) == Some(false) {
        return Err("undo did not bring the row back".into());
    }
    assert_scroll("undo", before, page.testing_value(), &page)?;

    page.testing_external_refresh();
    pump(8);
    page.testing_focus_and_activate(target)?;
    pump(4);
    if page.testing_task_completed(target) {
        return Err("the check was committed before the toast ended".into());
    }
    page.testing_external_refresh();
    pump(6);
    if page.testing_task_completed(target) {
        return Err("a reload committed the pending undo".into());
    }
    assert_scroll("reload during undo", before, page.testing_value(), &page)?;
    page.testing_undo();
    pump(10);
    assert_scroll("undo after reload", before, page.testing_value(), &page)?;

    for _ in 0..4 {
        page.testing_focus_and_activate(target)?;
        pump(8);
        page.testing_undo();
        pump(12);
    }
    pump(8);
    let upper = page.testing_upper();
    if (upper - natural).abs() > 1.0 {
        return Err(format!(
            "blank scroll space after check/undo cycles: upper {upper}, natural {natural}"
        ));
    }
    assert_scroll("after cycles", before, page.testing_value(), &page)?;

    // Two checks in a row: the second toast replaces the first, which commits
    // the first check. This used to panic (RefCell re-borrow in `dismissed`).
    let second = *ids.get(32).ok_or_else(|| "missing row".to_string())?;
    page.testing_focus_and_activate(target)?;
    pump(4);
    page.testing_focus_and_activate(second)?;
    pump(6);
    if !page.testing_task_completed(target) {
        return Err("the first check was not committed by the second toast".into());
    }
    assert_scroll("second check", before, page.testing_value(), &page)?;
    page.testing_undo();
    pump(12);
    if page.testing_task_completed(second) {
        return Err("undo of the second check wrote the completion".into());
    }
    assert_scroll("undo second check", before, page.testing_value(), &page)?;
    page.set_show_completed(true);
    pump(8);
    page.testing_focus_and_activate(target)?;
    pump(12);
    if page.testing_task_completed(target) {
        return Err("uncheck of a committed row left it completed".into());
    }
    page.set_show_completed(false);
    pump(8);

    page.set_show_completed(true);
    pump(8);
    page.testing_focus_and_activate(target)?;
    pump(6);
    page.testing_commit();
    pump(12);
    if !page.testing_task_completed(target) {
        return Err("commit did not complete the row".into());
    }
    let after_commit = page.testing_value();
    assert_scroll("commit", before, after_commit, &page)?;
    page.testing_focus_and_activate(target)?;
    pump(12);
    if page.testing_task_completed(target) {
        return Err("uncheck left the row completed".into());
    }
    assert_scroll("uncheck", before, page.testing_value(), &page)?;

    println!("scroll-test: ok value={before} anchor={anchor} upper={upper}");
    Ok(())
}

fn assert_scroll(step: &str, before: f64, now: f64, page: &ListPage) -> Result<(), String> {
    if (now - before).abs() > 1.0 {
        Err(format!(
            "scroll moved after {step}: {before} -> {now} upper {} page {}",
            page.testing_upper(),
            page.scrolled.vadjustment().page_size()
        ))
    } else {
        Ok(())
    }
}

fn pump(rounds: usize) {
    let context = glib::MainContext::default();
    for _ in 0..rounds {
        let mut spins = 0;
        while context.pending() && spins < 80 {
            context.iteration(false);
            spins += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}
