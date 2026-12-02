// SPDX-License-Identifier: GPL-3.0-or-later
//! When a list selection may push the phone onto the task page.
//!
//! A background reload selects the current row again. That must not navigate.
//! A tap, including a tap on the row that is already selected, must.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionSource {
    /// The user activated a row (click, tap, or keyboard).
    UserActivate,
    /// The sidebar was rebuilt after sync or a rename.
    Reload,
}

pub fn opens_content(collapsed: bool, source: SelectionSource) -> bool {
    collapsed && source == SelectionSource::UserActivate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reload_never_opens_the_task_page() {
        assert!(!opens_content(true, SelectionSource::Reload));
        assert!(!opens_content(false, SelectionSource::Reload));
    }

    #[test]
    fn a_tap_opens_the_task_page_only_on_a_narrow_window() {
        assert!(opens_content(true, SelectionSource::UserActivate));
        assert!(!opens_content(false, SelectionSource::UserActivate));
    }
}
