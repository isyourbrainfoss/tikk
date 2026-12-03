// SPDX-License-Identifier: GPL-3.0-or-later
//! How one list is shown: grouping on or off, and a sort mode.
//!
//! This is a view only. It never rewrites `X-APPLE-SORT-ORDER`, so manual order
//! stays intact underneath and nothing here reaches CalDAV. The choice is kept
//! per list in the local `settings` table.
//!
//! Only top-level items are arranged. A subtask stays under its parent in its
//! own manual order. Checking an item does not change where any other item
//! sits, because completion is not part of any key.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    /// The order the user dragged, as stored.
    Manual,
    /// Aisle order of the list's store; unknown aisles last.
    Store,
    /// Category name, A to Å; items without one last.
    Category,
    /// Newest first, by `CREATED`.
    LastAdded,
    /// Title, A to Å.
    Alphabetical,
}

impl SortMode {
    pub const ALL: [SortMode; 5] = [
        SortMode::Manual,
        SortMode::Store,
        SortMode::Category,
        SortMode::LastAdded,
        SortMode::Alphabetical,
    ];

    pub fn key(self) -> &'static str {
        match self {
            SortMode::Manual => "manual",
            SortMode::Store => "store",
            SortMode::Category => "category",
            SortMode::LastAdded => "last-added",
            SortMode::Alphabetical => "alphabetical",
        }
    }

    pub fn from_key(key: &str) -> Option<SortMode> {
        SortMode::ALL.into_iter().find(|mode| mode.key() == key)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListView {
    /// Show a header for each category.
    pub group: bool,
    pub sort: SortMode,
}

impl ListView {
    pub fn manual(group: bool) -> Self {
        ListView {
            group,
            sort: SortMode::Manual,
        }
    }

    /// `group=1;sort=alphabetical`. Written to the `settings` table.
    pub fn encode(&self) -> String {
        format!(
            "group={};sort={}",
            if self.group { 1 } else { 0 },
            self.sort.key()
        )
    }

    /// `None` when the text is not a view this version wrote.
    pub fn decode(raw: &str) -> Option<ListView> {
        let mut group = None;
        let mut sort = None;
        for part in raw.split(';') {
            match part.split_once('=')? {
                ("group", "1") => group = Some(true),
                ("group", "0") => group = Some(false),
                ("sort", key) => sort = Some(SortMode::from_key(key)?),
                _ => return None,
            }
        }
        Some(ListView {
            group: group?,
            sort: sort?,
        })
    }
}

/// One top-level item, in manual order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: i64,
    pub summary: String,
    /// `CREATED` as Unix seconds.
    pub created: Option<i64>,
    /// The category name: an explicit `CATEGORIES` tag, else the aisle the
    /// categoriser found.
    pub category: Option<String>,
    /// Index of the aisle in the list's store layout, when the category is one.
    pub aisle: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub id: i64,
    /// Set on the first item of each group when grouping is on.
    pub header: Option<String>,
}

/// Put `items` (given in manual order) in the order the view asks for.
/// `other` names the group of items that have no category.
pub fn arrange(items: &[Item], view: ListView, other: &str) -> Vec<Placed> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let by_group = view.group || matches!(view.sort, SortMode::Store | SortMode::Category);
    // Store order is also the group order when the sort is something else,
    // so an unsorted grouped list follows the shop and falls back to A to Å
    // when no aisle is known.
    let group_by_name = view.sort == SortMode::Category;
    order.sort_by(|&a, &b| {
        let (x, y) = (&items[a], &items[b]);
        if by_group {
            let groups = if group_by_name {
                name_order(x, y)
            } else {
                aisle_order(x, y)
            };
            if groups != Ordering::Equal {
                return groups;
            }
        }
        match view.sort {
            SortMode::LastAdded => y
                .created
                .is_none()
                .cmp(&x.created.is_none())
                .reverse()
                .then_with(|| y.created.cmp(&x.created))
                .then_with(|| b.cmp(&a)),
            SortMode::Alphabetical => fold(&x.summary)
                .cmp(&fold(&y.summary))
                .then_with(|| a.cmp(&b)),
            _ => a.cmp(&b),
        }
    });
    let mut out = Vec::with_capacity(items.len());
    let mut previous: Option<Option<&str>> = None;
    for index in order {
        let item = &items[index];
        let label = item.category.as_deref();
        let header = if view.group && previous != Some(label) {
            Some(label.unwrap_or(other).to_string())
        } else {
            None
        };
        previous = Some(label);
        out.push(Placed {
            id: item.id,
            header,
        });
    }
    out
}

fn fold(text: &str) -> String {
    text.trim().to_lowercase()
}

fn none_last(a: &Option<String>, b: &Option<String>) -> Ordering {
    match (a, b) {
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        _ => Ordering::Equal,
    }
}

fn name_key(item: &Item) -> Option<String> {
    item.category.as_deref().map(fold)
}

fn name_order(x: &Item, y: &Item) -> Ordering {
    let (a, b) = (name_key(x), name_key(y));
    none_last(&a, &b).then_with(|| a.cmp(&b))
}

fn aisle_order(x: &Item, y: &Item) -> Ordering {
    x.aisle
        .unwrap_or(usize::MAX)
        .cmp(&y.aisle.unwrap_or(usize::MAX))
        .then_with(|| name_order(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(
        id: i64,
        summary: &str,
        created: i64,
        category: Option<&str>,
        aisle: Option<usize>,
    ) -> Item {
        Item {
            id,
            summary: summary.to_string(),
            created: Some(created),
            category: category.map(str::to_string),
            aisle,
        }
    }

    fn sample() -> Vec<Item> {
        vec![
            item(1, "Melk", 100, Some("Meieri"), Some(2)),
            item(2, "Brød", 300, Some("Bakeri"), Some(0)),
            item(3, "Ost", 200, Some("Meieri"), Some(2)),
            item(4, "epler", 400, Some("Frukt"), Some(1)),
            item(5, "Batterier", 500, None, None),
        ]
    }

    fn ids(placed: &[Placed]) -> Vec<i64> {
        placed.iter().map(|p| p.id).collect()
    }

    #[test]
    fn manual_without_groups_keeps_the_stored_order() {
        let placed = arrange(&sample(), ListView::manual(false), "Annet");
        assert_eq!(ids(&placed), vec![1, 2, 3, 4, 5]);
        assert!(placed.iter().all(|p| p.header.is_none()));
    }

    #[test]
    fn last_added_is_newest_first() {
        let view = ListView {
            group: false,
            sort: SortMode::LastAdded,
        };
        assert_eq!(ids(&arrange(&sample(), view, "Annet")), vec![5, 4, 2, 3, 1]);
    }

    #[test]
    fn last_added_puts_items_without_a_date_last_and_ties_newest_row_first() {
        let mut items = sample();
        items[0].created = None;
        items[2].created = Some(300);
        let view = ListView {
            group: false,
            sort: SortMode::LastAdded,
        };
        assert_eq!(ids(&arrange(&items, view, "Annet")), vec![5, 4, 3, 2, 1]);
    }

    #[test]
    fn alphabetical_ignores_case() {
        let view = ListView {
            group: false,
            sort: SortMode::Alphabetical,
        };
        assert_eq!(ids(&arrange(&sample(), view, "Annet")), vec![5, 2, 4, 1, 3]);
    }

    #[test]
    fn category_sort_is_by_name_with_none_last() {
        let view = ListView {
            group: false,
            sort: SortMode::Category,
        };
        let placed = arrange(&sample(), view, "Annet");
        assert_eq!(ids(&placed), vec![2, 4, 1, 3, 5]);
        assert!(placed.iter().all(|p| p.header.is_none()));
    }

    #[test]
    fn store_sort_follows_aisle_position_and_none_goes_last() {
        let view = ListView {
            group: false,
            sort: SortMode::Store,
        };
        assert_eq!(ids(&arrange(&sample(), view, "Annet")), vec![2, 4, 1, 3, 5]);
    }

    #[test]
    fn grouping_adds_one_header_per_category_and_keeps_manual_inside() {
        let placed = arrange(&sample(), ListView::manual(true), "Annet");
        assert_eq!(ids(&placed), vec![2, 4, 1, 3, 5]);
        let headers: Vec<Option<&str>> = placed.iter().map(|p| p.header.as_deref()).collect();
        assert_eq!(
            headers,
            vec![
                Some("Bakeri"),
                Some("Frukt"),
                Some("Meieri"),
                None,
                Some("Annet")
            ]
        );
    }

    #[test]
    fn grouping_with_a_sort_sorts_inside_each_group() {
        let view = ListView {
            group: true,
            sort: SortMode::Alphabetical,
        };
        let placed = arrange(&sample(), view, "Annet");
        // Meieri holds Melk and Ost; Melk comes first alphabetically.
        assert_eq!(ids(&placed), vec![2, 4, 1, 3, 5]);
        let view = ListView {
            group: true,
            sort: SortMode::LastAdded,
        };
        let placed = arrange(&sample(), view, "Annet");
        // Ost (200) is newer than Melk (100).
        assert_eq!(ids(&placed), vec![2, 4, 3, 1, 5]);
    }

    #[test]
    fn grouping_without_known_aisles_falls_back_to_name_order() {
        let items = vec![
            item(1, "a", 1, Some("Zebra"), None),
            item(2, "b", 2, Some("Alfa"), None),
            item(3, "c", 3, None, None),
        ];
        let placed = arrange(&items, ListView::manual(true), "Annet");
        assert_eq!(ids(&placed), vec![2, 1, 3]);
    }

    #[test]
    fn grouping_off_shows_no_header_whatever_the_categories() {
        for sort in SortMode::ALL {
            let placed = arrange(&sample(), ListView { group: false, sort }, "Annet");
            assert!(placed.iter().all(|p| p.header.is_none()), "{sort:?}");
        }
    }

    #[test]
    fn an_empty_list_arranges_to_nothing() {
        assert!(arrange(&[], ListView::manual(true), "Annet").is_empty());
    }

    #[test]
    fn completion_is_not_a_sort_key() {
        // The same items give the same order whatever happens to one of them,
        // so checking an item cannot move its neighbours.
        let before = arrange(&sample(), ListView::manual(true), "Annet");
        let mut items = sample();
        items.remove(2);
        let after = arrange(&items, ListView::manual(true), "Annet");
        let kept: Vec<i64> = ids(&before).into_iter().filter(|id| *id != 3).collect();
        assert_eq!(ids(&after), kept);
    }

    #[test]
    fn the_view_round_trips_through_text() {
        for sort in SortMode::ALL {
            for group in [false, true] {
                let view = ListView { group, sort };
                assert_eq!(ListView::decode(&view.encode()), Some(view));
            }
        }
        assert_eq!(ListView::decode(""), None);
        assert_eq!(ListView::decode("group=1"), None);
        assert_eq!(ListView::decode("group=2;sort=manual"), None);
        assert_eq!(ListView::decode("group=1;sort=sideways"), None);
        assert_eq!(ListView::decode("group=1;sort=manual;extra=1"), None);
    }
}
