// SPDX-License-Identifier: GPL-3.0-or-later
//! Open tasks, nested subtasks, the Done section, and quick add.
//!
//! Checking a task is provisional until its toast ends. The row stays put,
//! struck through, and is not written to SQLite, so an undo does not sync.
//! When the toast is dismissed the task (and, for a parent, every incomplete
//! descendant) is completed and moves into Done. The scroll anchor keeps the
//! first visible row still, and a bottom spacer stops the scroll range from
//! shrinking.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use adw::prelude::*;
use gtk::glib;

use crate::model::{self, FlatTask};
use crate::scroll_anchor::{self, Anchor};
use crate::store::{Store, Task};

use super::done_section::DoneSection;
use super::quick_add;
use super::task_row::{self, RowSpec};

struct Provisional {
    generation: u64,
    kind: PendingKind,
    undo: Rc<Cell<bool>>,
}

enum PendingKind {
    Complete { ids: Vec<i64> },
    Delete { ids: Vec<i64> },
}

struct State {
    store: Arc<Mutex<Store>>,
    list_id: Option<i64>,
    collapsed: HashSet<i64>,
    provisional: Option<Provisional>,
    generation: u64,
    overlay: adw::ToastOverlay,
    on_edit: Rc<dyn Fn()>,
    rows: Vec<(i64, gtk::ListBoxRow)>,
}

#[derive(Clone)]
pub struct ListPage {
    pub scrolled: gtk::ScrolledWindow,
    pub top_bar: gtk::Box,
    pub bottom_bar: gtk::Box,
    content: gtk::Box,
    open_list: gtk::ListBox,
    done: DoneSection,
    spacer: gtk::Box,
    quick_top: gtk::Entry,
    quick_bottom: gtk::Entry,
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
        let done = DoneSection::new();
        let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&open_list);
        content.append(&done.root);
        content.append(&spacer);

        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scrolled.set_vexpand(true);
        scrolled.set_child(Some(&content));

        let quick_top = quick_add::entry("Add a task");
        let quick_bottom = quick_add::entry("Add a task");
        let top_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        top_bar.append(&quick_top);
        let bottom_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bottom_bar.append(&quick_bottom);
        bottom_bar.set_visible(false);

        let page = Self {
            scrolled,
            top_bar,
            bottom_bar,
            content,
            open_list,
            done,
            spacer,
            quick_top,
            quick_bottom,
            state: Rc::new(RefCell::new(State {
                store,
                list_id: None,
                collapsed: HashSet::new(),
                provisional: None,
                generation: 0,
                overlay: overlay.clone(),
                on_edit,
                rows: Vec::new(),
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

    pub fn show_list(&self, list_id: Option<i64>) {
        self.finish_pending(false);
        self.state.borrow_mut().list_id = list_id;
        self.rebuild();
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

    pub fn testing_check(&self, id: i64) {
        self.begin_complete(id);
    }

    pub fn testing_commit(&self) {
        self.finish_pending(false);
    }

    fn add_from(&self, entry: &gtk::Entry) {
        let text = entry.text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let list_id = self.state.borrow().list_id;
        let Some(list_id) = list_id else {
            return;
        };
        let store = self.state.borrow().store.clone();
        let order = with_store(&store, |db| {
            db.tasks(list_id).ok().map(|tasks| {
                tasks
                    .iter()
                    .filter(|task| task.parent_uid.is_none())
                    .filter_map(|task| task.sort_order)
                    .min()
                    .map(|order| order - 1)
                    .unwrap_or(0)
            })
        });
        let Some(order) = order else {
            return;
        };
        let added = with_store(&store, |db| {
            db.create_task(list_id, &text, None, Some(order))
        });
        if added.is_err() {
            return;
        }
        entry.set_text("");
        entry.grab_focus();
        self.rebuild();
        (self.state.borrow().on_edit)();
    }

    fn begin_complete(&self, id: i64) {
        self.finish_pending(false);
        let ids = self.closure_of(id, false);
        if ids.is_empty() {
            return;
        }
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        let page = self.clone();
        // The row stays in place, but the list is rebuilt, so restore the scroll.
        self.preserve(&[], || {
            page.state.borrow_mut().provisional = Some(Provisional {
                generation,
                kind: PendingKind::Complete { ids: ids.clone() },
                undo: undo.clone(),
            });
            page.rebuild();
        });
        self.toast("Completed", "Undo", undo, generation);
    }

    fn begin_delete(&self, id: i64) {
        self.finish_pending(false);
        let ids = self.closure_of(id, true);
        if ids.is_empty() {
            return;
        }
        let undo = Rc::new(Cell::new(false));
        let generation = self.bump();
        let page = self.clone();
        self.preserve(&ids, || {
            page.state.borrow_mut().provisional = Some(Provisional {
                generation,
                kind: PendingKind::Delete { ids: ids.clone() },
                undo: undo.clone(),
            });
            page.rebuild();
        });
        self.toast("Deleted", "Undo", undo, generation);
    }

    fn bump(&self) -> u64 {
        let mut state = self.state.borrow_mut();
        state.generation += 1;
        state.generation
    }

    fn toast(&self, title: &str, button: &str, undo: Rc<Cell<bool>>, generation: u64) {
        let toast = adw::Toast::new(title);
        toast.set_button_label(Some(button));
        toast.set_timeout(5);
        let undo_click = undo.clone();
        toast.connect_button_clicked(move |_| undo_click.set(true));
        let page = self.clone();
        toast.connect_dismissed(move |_| {
            let undone = undo.get();
            page.finish_generation(generation, undone);
        });
        self.state.borrow().overlay.add_toast(toast);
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
            self.rebuild();
            return;
        }
        let store = self.state.borrow().store.clone();
        let on_edit = self.state.borrow().on_edit.clone();
        match pending.kind {
            PendingKind::Complete { ids } => {
                let page = self.clone();
                self.preserve(&ids, || {
                    with_store(&store, |db| {
                        for id in &ids {
                            let _ = db.set_completed(*id, true);
                        }
                    });
                    page.rebuild();
                });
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
                self.rebuild();
                on_edit();
            }
        }
    }

    /// `include_done` so deleting a parent also deletes completed children.
    fn closure_of(&self, id: i64, include_done: bool) -> Vec<i64> {
        let state = self.state.borrow();
        let Some(list_id) = state.list_id else {
            return Vec::new();
        };
        let tasks = with_store(&state.store, |db| db.tasks(list_id).unwrap_or_default());
        let hidden = hidden_ids(&state.provisional);
        let pool: Vec<FlatTask> = tasks
            .iter()
            .filter(|task| !hidden.contains(&task.id))
            .filter(|task| include_done || !task.completed)
            .map(flat)
            .collect();
        let tree = model::build_tree(&pool);
        let mut ids = model::completion_closure(&tree, id);
        if ids.is_empty() {
            ids.push(id);
        }
        ids
    }

    fn rebuild(&self) {
        let state = self.state.borrow();
        let Some(list_id) = state.list_id else {
            drop(state);
            self.clear_rows();
            return;
        };
        let tasks = with_store(&state.store, |db| db.tasks(list_id).unwrap_or_default());
        let hidden = hidden_ids(&state.provisional);
        let strike = match &state.provisional {
            Some(Provisional {
                kind: PendingKind::Complete { ids },
                ..
            }) => ids.iter().copied().collect::<HashSet<_>>(),
            _ => HashSet::new(),
        };
        let collapsed = state.collapsed.clone();
        drop(state);

        let visible: Vec<&Task> = tasks
            .iter()
            .filter(|task| !hidden.contains(&task.id))
            .collect();
        let open_flat: Vec<FlatTask> = visible
            .iter()
            .filter(|task| !task.completed)
            .map(|task| flat(task))
            .collect();
        let done_flat: Vec<FlatTask> = visible
            .iter()
            .filter(|task| task.completed)
            .map(|task| flat(task))
            .collect();
        let open_nodes = model::build_tree(&open_flat);
        let done_nodes = model::build_tree(&done_flat);
        let by_id: HashMap<i64, &Task> = tasks.iter().map(|task| (task.id, task)).collect();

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

        self.clear_rows();
        let mut kept = Vec::new();
        for spec in &open_rows {
            let row = self.make_row(spec);
            self.open_list.append(&row);
            kept.push((spec.id, row));
        }
        self.done.clear();
        self.done.set_count(done_rows.len());
        for spec in &done_rows {
            let row = self.make_row(spec);
            self.done.list.append(&row);
            kept.push((spec.id, row));
        }
        self.state.borrow_mut().rows = kept;
    }

    fn make_row(&self, spec: &Shown) -> gtk::ListBoxRow {
        let spec = RowSpec {
            id: spec.id,
            depth: spec.depth,
            summary: spec.summary.clone(),
            strike: spec.strike,
            checked: spec.checked,
            has_children: spec.has_children,
            expanded: spec.expanded,
        };
        let page = self.clone();
        let id = spec.id;
        let on_toggle = move |active: bool| page.on_toggle(id, active);
        let page = self.clone();
        let on_expand = move || page.toggle_expand(id);
        let page = self.clone();
        let on_subtask = move |summary: String| page.add_subtask(id, &summary);
        let page = self.clone();
        let on_delete = move || page.begin_delete(id);
        task_row::row(&spec, on_toggle, on_expand, on_subtask, on_delete)
    }

    fn on_toggle(&self, id: i64, active: bool) {
        let completed = {
            let state = self.state.borrow();
            if state.list_id.is_none() {
                return;
            }
            with_store(&state.store, |db| {
                db.task(id).ok().is_some_and(|task| task.completed)
            })
        };
        if completed {
            if !active {
                let store = self.state.borrow().store.clone();
                with_store(&store, |db| {
                    let _ = db.set_completed(id, false);
                });
                self.rebuild();
                (self.state.borrow().on_edit)();
            }
            return;
        }
        if active {
            self.begin_complete(id);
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
            _ => false,
        }
    }

    fn toggle_expand(&self, id: i64) {
        let mut state = self.state.borrow_mut();
        if !state.collapsed.insert(id) {
            state.collapsed.remove(&id);
        }
        drop(state);
        self.rebuild();
    }

    fn add_subtask(&self, parent_id: i64, summary: &str) {
        let state = self.state.borrow();
        let Some(list_id) = state.list_id else {
            return;
        };
        let store = state.store.clone();
        drop(state);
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
            self.rebuild();
            (self.state.borrow().on_edit)();
        }
    }

    fn clear_rows(&self) {
        while let Some(child) = self.open_list.first_child() {
            self.open_list.remove(&child);
        }
        self.done.clear();
        self.state.borrow_mut().rows.clear();
    }

    fn geoms(&self) -> Vec<scroll_anchor::RowGeom> {
        let state = self.state.borrow();
        state
            .rows
            .iter()
            .filter_map(|(id, row)| {
                let bounds = row.compute_bounds(&self.content)?;
                Some(scroll_anchor::RowGeom {
                    id: *id,
                    y: f64::from(bounds.y()),
                    height: f64::from(bounds.height()),
                })
            })
            .collect()
    }

    fn preserve(&self, skip: &[i64], mutate: impl FnOnce()) {
        let adj = self.scrolled.vadjustment();
        let value = adj.value();
        let upper = adj.upper();
        let page = adj.page_size();
        let geoms = self.geoms();
        let anchor = scroll_anchor::capture(&geoms, value, upper, page, skip);
        mutate();
        // Hold the previous scroll range until the new layout is measured.
        // The request is subtracted back out after the frame, so the spacer
        // does not have to be read from the allocation.
        let hold = upper.ceil();
        self.spacer.set_height_request(hold as i32);
        let page_ref = self.clone();
        let tries = Rc::new(Cell::new(0u8));
        self.scrolled.add_tick_callback(move |_, _| {
            let attempt = tries.get();
            tries.set(attempt.saturating_add(1));
            let upper_now = page_ref.scrolled.vadjustment().upper();
            if hold > 0.0 && upper_now + 1.0 < hold && attempt < 8 {
                return glib::ControlFlow::Continue;
            }
            page_ref.restore(anchor, upper, value, hold);
            glib::ControlFlow::Break
        });
    }

    fn restore(&self, anchor: Option<Anchor>, saved_upper: f64, previous: f64, hold: f64) {
        let adj = self.scrolled.vadjustment();
        let natural = (adj.upper() - hold).max(0.0);
        let wanted = scroll_anchor::spacer_height(natural, saved_upper);
        self.spacer.set_height_request(wanted.ceil() as i32);
        let upper = natural + wanted;
        let page = adj.page_size();
        let geoms = self.geoms();
        let value = if let Some(anchor) = anchor {
            if let Some(row) = geoms.iter().find(|row| row.id == anchor.row_id) {
                scroll_anchor::restored_value(&anchor, row.y, upper, page)
            } else {
                scroll_anchor::fallback_value(previous, upper, page)
            }
        } else {
            scroll_anchor::fallback_value(previous, upper, page)
        };
        adj.set_value(value);
    }
}

struct Shown {
    id: i64,
    depth: u32,
    summary: String,
    strike: bool,
    checked: bool,
    has_children: bool,
    expanded: bool,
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

fn hidden_ids(provisional: &Option<Provisional>) -> HashSet<i64> {
    match provisional {
        Some(Provisional {
            kind: PendingKind::Delete { ids },
            ..
        }) => ids.iter().copied().collect(),
        _ => HashSet::new(),
    }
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
        completed: task.completed,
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
        let task = with_store(&store, |db| {
            db.create_task(list_id, &format!("Item {index:02}"), None, Some(index))
                .map_err(|err| err.to_string())
        })?;
        ids.push(task.id);
    }
    let overlay = adw::ToastOverlay::new();
    let page = ListPage::new(store, &overlay, Rc::new(|| {}));
    page.show_list(Some(list_id));
    let window = gtk::Window::new();
    window.set_default_size(360, 720);
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 0);
    box_.append(&page.top_bar);
    box_.append(&page.scrolled);
    window.set_child(Some(&box_));
    window.present();
    pump(30);
    if page.testing_upper() < 400.0 {
        return Err(format!(
            "list did not lay out (upper {})",
            page.testing_upper()
        ));
    }
    page.testing_scroll_to(700.0);
    pump(5);
    let before = page.testing_value();
    let anchor = page
        .testing_first_visible()
        .ok_or_else(|| "no visible row".to_string())?;
    let target = *ids.get(30).ok_or_else(|| "missing row".to_string())?;
    if target == anchor {
        return Err("the checked row is the anchor; pick a row further down".into());
    }
    page.testing_check(target);
    pump(8);
    let during = page.testing_value();
    if (during - before).abs() > 1.0 {
        return Err(format!(
            "scroll moved while the toast was up: {before} -> {during}"
        ));
    }
    page.testing_commit();
    pump(15);
    let after = page.testing_value();
    let still = page
        .testing_first_visible()
        .ok_or_else(|| "anchor row disappeared".to_string())?;
    if still != anchor {
        return Err(format!(
            "first visible row changed from {anchor} to {still}"
        ));
    }
    if (after - before).abs() > 1.0 {
        return Err(format!(
            "scroll moved when the row went to Done: {before} -> {after}"
        ));
    }
    println!("scroll-test: ok value={after} anchor={anchor}");
    Ok(())
}

fn pump(rounds: usize) {
    let context = glib::MainContext::default();
    for _ in 0..rounds {
        let mut spins = 0;
        while context.pending() && spins < 50 {
            context.iteration(false);
            spins += 1;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
}
