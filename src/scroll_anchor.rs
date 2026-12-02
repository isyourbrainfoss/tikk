// SPDX-License-Identifier: GPL-3.0-or-later
//! Keep the viewport still when a row is checked or later moves into Done.
//!
//! The GTK shell records the geometry, mutates the list, then writes the
//! value this module returns. A bottom spacer uses [`spacer_height`] so the
//! scroll upper bound never shrinks under the captured value.

/// One row's position in the content coordinate space (y grows downward).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowGeom {
    pub id: i64,
    pub y: f64,
    pub height: f64,
}

/// A viewport anchor on a row that is not about to move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub row_id: i64,
    pub relative_y: f64,
    pub value: f64,
    pub upper: f64,
    pub page_size: f64,
}

/// First row that intersects the viewport, skipping ids that are about to move.
///
/// A row intersects when its bottom is past the viewport top (by more than half
/// a pixel) and its top is above the viewport bottom.
pub fn capture(
    rows: &[RowGeom],
    value: f64,
    upper: f64,
    page_size: f64,
    skip: &[i64],
) -> Option<Anchor> {
    let top = value + 0.5;
    let bottom = value + page_size;
    let row = rows
        .iter()
        .find(|row| !skip.contains(&row.id) && row.y + row.height > top && row.y < bottom)?;
    Some(Anchor {
        row_id: row.id,
        relative_y: row.y - value,
        value,
        upper,
        page_size,
    })
}

/// Height of the bottom spacer that keeps `upper` from falling.
pub fn spacer_height(natural_content: f64, saved_upper: f64) -> f64 {
    (saved_upper - natural_content).max(0.0)
}

/// Adjustment value that puts `new_row_y` at the same place in the viewport.
pub fn restored_value(anchor: &Anchor, new_row_y: f64, upper: f64, page_size: f64) -> f64 {
    let raw = new_row_y - anchor.relative_y;
    let max_value = (upper - page_size).max(0.0);
    raw.clamp(0.0, max_value)
}

/// Height of skipped rows that sat fully above the viewport.
///
/// Those rows are the only ones whose removal should pull the viewport up.
/// A rebuild reports fresh row bounds in the wrong place for a frame, so the
/// shell restores this number instead of measuring the anchor again.
pub fn removed_above(rows: &[RowGeom], value: f64, skip: &[i64]) -> f64 {
    rows.iter()
        .filter(|row| skip.contains(&row.id) && row.y + row.height <= value + 0.5)
        .map(|row| row.height)
        .sum()
}

/// Adjustment value after rows above the viewport have been removed.
pub fn value_after_removal(previous: f64, removed_above: f64, upper: f64, page_size: f64) -> f64 {
    fallback_value((previous - removed_above).max(0.0), upper, page_size)
}

/// Used when the anchor row itself disappeared.
pub fn fallback_value(previous: f64, upper: f64, page_size: f64) -> f64 {
    let max_value = (upper - page_size).max(0.0);
    previous.clamp(0.0, max_value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<RowGeom> {
        vec![
            RowGeom {
                id: 1,
                y: 0.0,
                height: 56.0,
            },
            RowGeom {
                id: 2,
                y: 444.0,
                height: 56.0,
            },
            RowGeom {
                id: 3,
                y: 504.0,
                height: 56.0,
            },
            RowGeom {
                id: 4,
                y: 560.0,
                height: 56.0,
            },
        ]
    }

    #[test]
    fn anchors_the_first_visible_row() {
        let anchor = capture(&sample(), 500.0, 2000.0, 700.0, &[]).unwrap();
        assert_eq!(anchor.row_id, 3);
        assert!((anchor.relative_y - 4.0).abs() < 1e-9);
    }

    #[test]
    fn restoring_after_a_row_above_moves_keeps_the_anchor_still() {
        let anchor = capture(&sample(), 500.0, 2000.0, 700.0, &[1]).unwrap();
        // A 56px row above the anchor was removed, so y 504 becomes 448.
        let restored = restored_value(&anchor, 448.0, 1944.0, 700.0);
        assert!((restored - 444.0).abs() < 1e-9);
    }

    #[test]
    fn same_geometry_restores_the_same_value() {
        let anchor = capture(&sample(), 500.0, 2000.0, 700.0, &[]).unwrap();
        let restored = restored_value(&anchor, 504.0, 2000.0, 700.0);
        assert!((restored - 500.0).abs() < 1e-9);
    }

    #[test]
    fn spacer_holds_the_previous_upper_bound() {
        assert!((spacer_height(1944.0, 2000.0) - 56.0).abs() < 1e-9);
        assert_eq!(spacer_height(2100.0, 2000.0), 0.0);
        assert_eq!(spacer_height(2000.0, 2000.0), 0.0);
    }

    #[test]
    fn skip_list_ignores_rows_that_are_about_to_move() {
        let anchor = capture(&sample(), 500.0, 2000.0, 700.0, &[3]).unwrap();
        assert_eq!(anchor.row_id, 4);
        assert!((anchor.relative_y - 60.0).abs() < 1e-9);
    }

    #[test]
    fn clamps_when_the_range_shrinks_without_a_spacer() {
        let anchor = capture(&sample(), 500.0, 2000.0, 700.0, &[]).unwrap();
        let restored = restored_value(&anchor, 448.0, 800.0, 700.0);
        assert!((restored - 100.0).abs() < 1e-9);
    }

    #[test]
    fn removal_above_the_viewport_pulls_the_value_up() {
        let rows = sample();
        assert_eq!(removed_above(&rows, 500.0, &[1]), 56.0);
        assert_eq!(removed_above(&rows, 500.0, &[3]), 0.0);
        let value = value_after_removal(500.0, 56.0, 1944.0, 700.0);
        assert!((value - 444.0).abs() < 1e-9);
        let same = value_after_removal(700.0, 0.0, 5330.0, 1288.0);
        assert!((same - 700.0).abs() < 1e-9);
    }

    #[test]
    fn fallback_clamps_the_previous_value() {
        assert!((fallback_value(500.0, 800.0, 700.0) - 100.0).abs() < 1e-9);
        assert!((fallback_value(40.0, 2000.0, 700.0) - 40.0).abs() < 1e-9);
        assert_eq!(fallback_value(-5.0, 2000.0, 700.0), 0.0);
    }
}
