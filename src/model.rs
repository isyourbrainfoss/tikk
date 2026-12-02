// SPDX-License-Identifier: GPL-3.0-or-later
//! Task tree. Sibling order is `X-APPLE-SORT-ORDER`, then the Apple/Nextcloud
//! fallback (seconds since 2001-01-01 of CREATED, else DTSTAMP). Cycles and
//! self-parents are roots. A child of a cycled node stays a child when the
//! child's own parent walk does not return to that child.

use std::collections::{HashMap, HashSet};

/// Unix time of 2001-01-01T00:00:00Z.
pub const APPLE_EPOCH: i64 = 978_307_200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatTask {
    pub id: i64,
    pub uid: String,
    pub parent_uid: Option<String>,
    pub sort_order: Option<i64>,
    pub created_unix: Option<i64>,
    pub dtstamp_unix: Option<i64>,
    pub summary: String,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: i64,
    pub children: Vec<Node>,
}

pub fn sort_key(task: &FlatTask) -> i64 {
    if let Some(order) = task.sort_order {
        return order;
    }
    if let Some(created) = task.created_unix {
        return created.saturating_sub(APPLE_EPOCH);
    }
    if let Some(stamp) = task.dtstamp_unix {
        return stamp.saturating_sub(APPLE_EPOCH);
    }
    0
}

/// Roots in sibling order. `parent_uid` is the value already taken from the
/// VTODO itself (never from a nested VALARM).
pub fn build_tree(tasks: &[FlatTask]) -> Vec<Node> {
    let mut by_uid: HashMap<&str, &FlatTask> = HashMap::new();
    for task in tasks {
        by_uid.entry(task.uid.as_str()).or_insert(task);
    }

    let mut kids: HashMap<Option<&str>, Vec<usize>> = HashMap::new();
    for (index, task) in tasks.iter().enumerate() {
        let parent = effective_parent(task, &by_uid);
        kids.entry(parent).or_default().push(index);
    }

    fn build(
        parent: Option<&str>,
        tasks: &[FlatTask],
        kids: &HashMap<Option<&str>, Vec<usize>>,
    ) -> Vec<Node> {
        let mut indices = kids.get(&parent).cloned().unwrap_or_default();
        indices.sort_by(|&a, &b| {
            sort_key(&tasks[a])
                .cmp(&sort_key(&tasks[b]))
                .then_with(|| tasks[a].uid.cmp(&tasks[b].uid))
                .then(tasks[a].id.cmp(&tasks[b].id))
        });
        indices
            .into_iter()
            .map(|index| {
                let task = &tasks[index];
                Node {
                    id: task.id,
                    children: build(Some(task.uid.as_str()), tasks, kids),
                }
            })
            .collect()
    }

    build(None, tasks, &kids)
}

/// `None` when the parent is missing, the task is its own parent, or walking
/// parents returns to this task.
fn effective_parent<'a>(
    task: &'a FlatTask,
    by_uid: &HashMap<&str, &'a FlatTask>,
) -> Option<&'a str> {
    let parent = task.parent_uid.as_deref()?;
    if parent == task.uid || !by_uid.contains_key(parent) {
        return None;
    }
    let mut seen = HashSet::new();
    seen.insert(task.uid.as_str());
    let mut current = parent;
    loop {
        if !seen.insert(current) {
            if current == task.uid.as_str() {
                return None;
            }
            return Some(parent);
        }
        let Some(next_task) = by_uid.get(current) else {
            return Some(parent);
        };
        let Some(next) = next_task.parent_uid.as_deref() else {
            return Some(parent);
        };
        if next == current {
            return Some(parent);
        }
        current = next;
    }
}

/// The task and every descendant. Checking a parent completes this set.
/// Checking a child does not pull in the parent.
pub fn completion_closure(nodes: &[Node], id: i64) -> Vec<i64> {
    fn find(nodes: &[Node], id: i64) -> Option<&Node> {
        for node in nodes {
            if node.id == id {
                return Some(node);
            }
            if let Some(found) = find(&node.children, id) {
                return Some(found);
            }
        }
        None
    }
    fn collect(node: &Node, out: &mut Vec<i64>) {
        out.push(node.id);
        for child in &node.children {
            collect(child, out);
        }
    }
    let mut out = Vec::new();
    if let Some(node) = find(nodes, id) {
        collect(node, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(
        id: i64,
        uid: &str,
        parent: Option<&str>,
        order: Option<i64>,
        created: Option<i64>,
        stamp: Option<i64>,
    ) -> FlatTask {
        FlatTask {
            id,
            uid: uid.to_string(),
            parent_uid: parent.map(str::to_string),
            sort_order: order,
            created_unix: created,
            dtstamp_unix: stamp,
            summary: uid.to_string(),
            completed: false,
        }
    }

    fn ids(nodes: &[Node]) -> Vec<i64> {
        nodes.iter().map(|node| node.id).collect()
    }

    #[test]
    fn explicit_order_beats_created_and_dtstamp() {
        let tasks = vec![
            task(1, "a", None, None, Some(APPLE_EPOCH + 30), None),
            task(2, "b", None, None, None, Some(APPLE_EPOCH + 10)),
            task(3, "c", None, Some(5), Some(APPLE_EPOCH + 100), None),
        ];
        assert_eq!(ids(&build_tree(&tasks)), vec![3, 2, 1]);
    }

    #[test]
    fn nests_on_related_to_and_sorts_siblings() {
        let tasks = vec![
            task(1, "parent", None, Some(2), None, None),
            task(2, "child", Some("parent"), Some(1), None, None),
            task(3, "sib", Some("parent"), None, Some(APPLE_EPOCH + 50), None),
        ];
        let tree = build_tree(&tasks);
        assert_eq!(ids(&tree), vec![1]);
        assert_eq!(ids(&tree[0].children), vec![2, 3]);
    }

    #[test]
    fn self_parent_and_missing_parent_are_roots() {
        let tasks = vec![
            task(1, "self", Some("self"), Some(1), None, None),
            task(2, "orphan", Some("gone"), Some(2), None, None),
        ];
        let tree = build_tree(&tasks);
        assert_eq!(ids(&tree), vec![1, 2]);
        assert!(tree.iter().all(|node| node.children.is_empty()));
    }

    #[test]
    fn cycle_is_top_level_but_an_outside_child_stays_attached() {
        // A → B → A, and C → B. A and B are roots. C hangs off B.
        let tasks = vec![
            task(1, "A", Some("B"), Some(2), None, None),
            task(2, "B", Some("A"), Some(1), None, None),
            task(3, "C", Some("B"), Some(0), None, None),
        ];
        let tree = build_tree(&tasks);
        assert_eq!(ids(&tree), vec![2, 1]);
        let b = tree.iter().find(|node| node.id == 2).unwrap();
        assert_eq!(ids(&b.children), vec![3]);
        let a = tree.iter().find(|node| node.id == 1).unwrap();
        assert!(a.children.is_empty());
    }

    #[test]
    fn three_cycle_makes_every_member_a_root() {
        let tasks = vec![
            task(1, "A", Some("C"), Some(1), None, None),
            task(2, "B", Some("A"), Some(2), None, None),
            task(3, "C", Some("B"), Some(3), None, None),
        ];
        let tree = build_tree(&tasks);
        assert_eq!(ids(&tree), vec![1, 2, 3]);
        assert!(tree.iter().all(|node| node.children.is_empty()));
    }

    #[test]
    fn completion_closure_includes_descendants_not_parents() {
        let tasks = vec![
            task(1, "p", None, Some(0), None, None),
            task(2, "c", Some("p"), Some(0), None, None),
            task(3, "g", Some("c"), Some(0), None, None),
        ];
        let tree = build_tree(&tasks);
        assert_eq!(completion_closure(&tree, 1), vec![1, 2, 3]);
        assert_eq!(completion_closure(&tree, 2), vec![2, 3]);
        assert_eq!(completion_closure(&tree, 3), vec![3]);
    }
}
