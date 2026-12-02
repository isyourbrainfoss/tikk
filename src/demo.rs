// SPDX-License-Identifier: GPL-3.0-or-later
//! Seed data for screenshots and a first look. Safe to call on every start:
//! it does nothing once a list exists.

use crate::store::{Store, StoreError};

pub fn seed_demo_if_empty(store: &Store) -> Result<(), StoreError> {
    if !store.lists()?.is_empty() {
        return Ok(());
    }
    let shop = store.create_list("Handleliste", None)?;
    store.create_task(shop, "Melk", None, Some(0))?;
    store.create_task(shop, "Brød", None, Some(1))?;
    let cheese = store.create_task(shop, "Ost", None, Some(2))?;
    store.create_task(shop, "Gulost", Some(&cheese.uid), Some(0))?;
    let brunost = store.create_task(shop, "Brunost", Some(&cheese.uid), Some(1))?;
    store.set_completed(brunost.id, true)?;
    let apples = store.create_task(shop, "Epler", None, Some(3))?;
    store.set_completed(apples.id, true)?;

    let work = store.create_list("Work", None)?;
    let ship = store.create_task(work, "Ship Tikk", None, Some(0))?;
    store.create_task(work, "CalDAV sync", Some(&ship.uid), Some(0))?;
    let phone = store.create_task(work, "Phone layout", Some(&ship.uid), Some(1))?;
    store.set_completed(phone.id, true)?;
    store.create_task(work, "Buy stamps", None, Some(1))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FlatTask, build_tree};
    use crate::store::Store;

    #[test]
    fn demo_has_nested_open_items_and_done_items() {
        let store = Store::open_memory().unwrap();
        seed_demo_if_empty(&store).unwrap();
        seed_demo_if_empty(&store).unwrap();
        let lists = store.lists().unwrap();
        assert_eq!(lists.len(), 2);
        let shop = lists
            .iter()
            .find(|list| list.display_name == "Handleliste")
            .unwrap();
        let tasks = store.tasks(shop.id).unwrap();
        assert!(
            tasks
                .iter()
                .any(|task| task.summary == "Brunost" && task.completed)
        );
        assert!(
            tasks
                .iter()
                .any(|task| task.summary == "Gulost" && !task.completed)
        );
        let open: Vec<FlatTask> = tasks
            .iter()
            .filter(|task| !task.completed)
            .map(|task| FlatTask {
                id: task.id,
                uid: task.uid.clone(),
                parent_uid: task.parent_uid.clone(),
                sort_order: task.sort_order,
                created_unix: task.created,
                dtstamp_unix: None,
                summary: task.summary.clone(),
                completed: false,
            })
            .collect();
        let tree = build_tree(&open);
        let cheese = open.iter().find(|task| task.summary == "Ost").unwrap();
        let node = tree.iter().find(|node| node.id == cheese.id).unwrap();
        assert_eq!(node.children.len(), 1);
    }
}
