// SPDX-License-Identifier: GPL-3.0-or-later
//! Sibling order for `X-APPLE-SORT-ORDER`.
//!
//! Values are spaced by [`SORT_GAP`]. A move that fits between its new
//! neighbours rewrites only that task. Otherwise every sibling is numbered
//! again, and tasks that already have the new value are left untouched.

/// Space between neighbouring sort orders.
pub const SORT_GAP: i64 = 10;

/// Orders for `ordered` ids. Only ids whose stored value would change are returned.
pub fn renumber(ordered: &[i64], current: &[(i64, Option<i64>)]) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for (index, id) in ordered.iter().copied().enumerate() {
        let next = (index as i64).saturating_mul(SORT_GAP);
        if current_order(current, id) != Some(next) {
            out.push((id, next));
        }
    }
    out
}

/// Visual order after moving `moved` to `to_index` among `siblings`.
/// `to_index` is the index in the list that still contains `moved`.
pub fn moved_order(siblings: &[i64], moved: i64, to_index: usize) -> Vec<i64> {
    let mut ids: Vec<i64> = siblings.iter().copied().filter(|id| *id != moved).collect();
    let index = to_index.min(ids.len());
    ids.insert(index, moved);
    ids
}

/// Swap `id` one step. `delta` is `-1` for up and `1` for down.
pub fn move_step(siblings: &[i64], id: i64, delta: isize) -> Option<Vec<i64>> {
    let index = siblings.iter().position(|item| *item == id)?;
    let target = index as isize + delta;
    if target < 0 || target >= siblings.len() as isize {
        return None;
    }
    let mut next = siblings.to_vec();
    next.swap(index, target as usize);
    Some(next)
}

/// Sort orders to write after a move. One row when a gap exists, otherwise a
/// full renumber of the siblings that changed.
pub fn orders_after_move(
    siblings: &[i64],
    current: &[(i64, Option<i64>)],
    moved: i64,
    to_index: usize,
) -> Vec<(i64, i64)> {
    let desired = moved_order(siblings, moved, to_index);
    if let Some(order) = midpoint(&desired, current, moved)
        && current_order(current, moved) != Some(order)
    {
        return vec![(moved, order)];
    }
    if midpoint(&desired, current, moved).is_some() {
        return Vec::new();
    }
    renumber(&desired, current)
}

fn midpoint(desired: &[i64], current: &[(i64, Option<i64>)], moved: i64) -> Option<i64> {
    let index = desired.iter().position(|id| *id == moved)?;
    let left = index
        .checked_sub(1)
        .and_then(|at| current_order(current, desired[at]));
    let right = desired
        .get(index + 1)
        .and_then(|id| current_order(current, *id));
    match (left, right) {
        (Some(before), Some(after)) if after.saturating_sub(before) > 1 => {
            Some(before + (after - before) / 2)
        }
        (None, Some(after)) if after > i64::MIN + SORT_GAP => Some(after - SORT_GAP),
        (Some(before), None) if before < i64::MAX - SORT_GAP => Some(before + SORT_GAP),
        (None, None) => Some(0),
        _ => None,
    }
}

fn current_order(current: &[(i64, Option<i64>)], id: i64) -> Option<i64> {
    current
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .and_then(|(_, order)| *order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renumber_uses_gaps_and_skips_unchanged_rows() {
        let current = [(1, Some(0)), (2, Some(10)), (3, Some(7))];
        let changed = renumber(&[1, 2, 3], &current);
        assert_eq!(changed, vec![(3, 20)]);
        let again = renumber(&[1, 2, 3], &[(1, Some(0)), (2, Some(10)), (3, Some(20))]);
        assert!(again.is_empty());
    }

    #[test]
    fn a_gap_rewrites_only_the_moved_task() {
        let siblings = [1, 2, 3];
        let current = [(1, Some(0)), (2, Some(10)), (3, Some(40))];
        // Move 3 to index 1: between 1 (0) and 2 (10).
        let changed = orders_after_move(&siblings, &current, 3, 1);
        assert_eq!(changed, vec![(3, 5)]);
    }

    #[test]
    fn a_full_renumber_when_there_is_no_gap() {
        let siblings = [1, 2, 3];
        let current = [(1, Some(0)), (2, Some(1)), (3, Some(2))];
        // 3 sits between 1 and 2. Those orders are adjacent, so the whole run is numbered.
        let changed = orders_after_move(&siblings, &current, 3, 1);
        assert_eq!(changed, vec![(3, 10), (2, 20)]);
    }

    #[test]
    fn move_step_stops_at_the_ends() {
        assert_eq!(move_step(&[1, 2, 3], 2, -1), Some(vec![2, 1, 3]));
        assert_eq!(move_step(&[1, 2, 3], 1, -1), None);
        assert_eq!(move_step(&[1, 2, 3], 3, 1), None);
    }
}
