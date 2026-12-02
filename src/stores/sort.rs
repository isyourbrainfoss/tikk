// SPDX-License-Identifier: GPL-3.0-or-later
//! Sort the top-level rows of one list by aisle.
//!
//! Subtasks are not in this list. They keep their parent, so they follow the
//! parent when the parent moves. Unknown items stay in their relative order
//! in an Annet bucket after the last aisle. The sort is stable inside an aisle.

use std::collections::HashMap;

use crate::order;

use super::categorize::{Categorizer, ChainCategorizer, ItemText, KeywordCategorizer};
use super::layout::StoreLayout;

#[derive(Debug, Clone)]
pub struct SortInput {
    pub id: i64,
    pub summary: String,
    pub sort_order: Option<i64>,
}

/// `(task id, new X-APPLE-SORT-ORDER)` for rows whose value changes.
pub fn plan_store_sort(
    items: &[SortInput],
    layout: &StoreLayout,
    learned: &HashMap<String, String>,
) -> Vec<(i64, i64)> {
    let texts: Vec<ItemText> = items
        .iter()
        .map(|item| ItemText {
            text: item.summary.clone(),
        })
        .collect();
    let chain = ChainCategorizer {
        learned: learned.clone(),
        keywords: KeywordCategorizer,
    };
    let categories = chain.categorize(&texts, layout);
    let tagged: Vec<(i64, Option<usize>)> = items
        .iter()
        .zip(categories)
        .map(|(item, category)| (item.id, category.map(|id| id.0)))
        .collect();
    let ordered = stable_ids(&tagged);
    let current: Vec<(i64, Option<i64>)> = items
        .iter()
        .map(|item| (item.id, item.sort_order))
        .collect();
    order::renumber(&ordered, &current)
}

/// Aisle order, then the original relative order. `None` is Annet, last.
pub fn stable_ids(items: &[(i64, Option<usize>)]) -> Vec<i64> {
    let mut rows: Vec<(usize, usize, i64)> = items
        .iter()
        .enumerate()
        .map(|(index, (id, category))| {
            let rank = category.unwrap_or(usize::MAX);
            (rank, index, *id)
        })
        .collect();
    rows.sort_by_key(|(rank, index, _)| (*rank, *index));
    rows.into_iter().map(|(_, _, id)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stores::categorize::match_key;
    use crate::stores::layout::coop_mega;

    fn item(id: i64, summary: &str, order: i64) -> SortInput {
        SortInput {
            id,
            summary: summary.into(),
            sort_order: Some(order),
        }
    }

    #[test]
    fn store_sort_is_stable_inside_an_aisle_and_renumbers_gaps() {
        let layout = coop_mega();
        let items = vec![
            item(1, "2 l melk", 0),
            item(2, "Grovbrød", 1),
            item(3, "Kulturmelk", 2),
            item(4, "Banan", 3),
            item(5, "Noe ukjent", 4),
            item(6, "Epler", 5),
        ];
        let changes = plan_store_sort(&items, &layout, &HashMap::new());
        let mut orders: HashMap<i64, i64> = items
            .iter()
            .map(|item| (item.id, item.sort_order.unwrap()))
            .collect();
        for (id, order) in &changes {
            orders.insert(*id, *order);
        }
        let mut ranked: Vec<(i64, i64)> = orders.into_iter().collect();
        ranked.sort_by_key(|(_, order)| *order);
        let ids: Vec<i64> = ranked.iter().map(|(id, _)| *id).collect();
        // Produce (banan, epler — banan was earlier), bakery, dairy (melk then kulturmelk), Annet.
        assert_eq!(ids, vec![4, 6, 2, 1, 3, 5]);
        let values: Vec<i64> = ranked.iter().map(|(_, order)| *order).collect();
        assert_eq!(values, vec![0, 10, 20, 30, 40, 50]);
    }

    #[test]
    fn sorting_again_writes_nothing() {
        let layout = coop_mega();
        let items = vec![
            item(4, "Banan", 0),
            item(6, "Epler", 10),
            item(2, "Grovbrød", 20),
            item(1, "2 l melk", 30),
            item(3, "Kulturmelk", 40),
            item(5, "Noe ukjent", 50),
        ];
        assert!(plan_store_sort(&items, &layout, &HashMap::new()).is_empty());
    }

    #[test]
    fn a_learned_aisle_moves_the_item() {
        let layout = coop_mega();
        let mut learned = HashMap::new();
        learned.insert(match_key("melk"), "produce".into());
        let items = vec![item(1, "Melk", 0), item(2, "Banan", 1)];
        let changes = plan_store_sort(&items, &layout, &learned);
        let mut orders = HashMap::from([(1, 0), (2, 1)]);
        for (id, order) in changes {
            orders.insert(id, order);
        }
        assert!(orders[&1] < orders[&2]);
    }
}
