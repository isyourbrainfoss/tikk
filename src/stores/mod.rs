// SPDX-License-Identifier: GPL-3.0-or-later
//! Store layouts and grocery categorisation.
//!
//! See `docs/stores.md`. The keyword list and the learned map run on the
//! device. [`categorize::UnconfiguredBot`] is the extension point for a later
//! bot. It does not call the network.

mod categorize;
mod dict;
mod layout;
mod sort;

pub use categorize::{
    Categorizer, ChainCategorizer, ItemText, KeywordCategorizer, UnconfiguredBot, categorize_async,
    match_key, strip_quantity,
};
pub use layout::{Aisle, CategoryId, StoreLayout, builtin_layouts, coop_mega, rema_1000};
pub use sort::{SortInput, plan_store_sort, stable_ids};
