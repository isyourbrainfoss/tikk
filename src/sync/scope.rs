// SPDX-License-Identifier: GPL-3.0-or-later
//! Sync state kept per list. A failure in one list shows on that list only,
//! and the other lists keep their own state. No widgets in here, so the rules
//! are tested without GTK.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::report::{FailureKind, SyncFailure, SyncReport};

/// What the UI shows for a list that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub kind: FailureKind,
    /// Each distinct text once, for the details dialog.
    pub details: Vec<String>,
}

impl Issue {
    pub fn details_text(&self) -> String {
        self.details.join("\n")
    }
}

#[derive(Debug, Default)]
pub struct SyncScope {
    issues: HashMap<i64, Issue>,
    synced: HashMap<i64, Instant>,
    /// Lists whose banner the user closed. Cleared by the next sync of the list.
    dismissed: HashSet<i64>,
}

impl SyncScope {
    /// An account finished. `account_lists` are all its lists, so a list that
    /// had an error and is fine now is cleared.
    pub fn apply_report(&mut self, account_lists: &[i64], report: &SyncReport, now: Instant) {
        for id in account_lists {
            self.issues.remove(id);
            self.dismissed.remove(id);
        }
        for issue in &report.issues {
            self.issues.insert(
                issue.list_id,
                Issue {
                    kind: issue.kind,
                    details: issue.details.clone(),
                },
            );
        }
        for id in &report.reached {
            if !self.issues.contains_key(id) {
                self.synced.insert(*id, now);
            }
        }
    }

    /// The account could not be reached at all, so each of its lists shows it.
    pub fn apply_failure(&mut self, account_lists: &[i64], failure: &SyncFailure) {
        for id in account_lists {
            self.dismissed.remove(id);
            self.issues.insert(
                *id,
                Issue {
                    kind: failure.kind,
                    details: vec![failure.detail.clone()],
                },
            );
        }
    }

    pub fn issue(&self, list_id: i64) -> Option<&Issue> {
        self.issues.get(&list_id)
    }

    /// The issue to show as a banner: not one the user closed.
    pub fn banner_issue(&self, list_id: i64) -> Option<&Issue> {
        if self.dismissed.contains(&list_id) {
            return None;
        }
        self.issue(list_id)
    }

    pub fn dismiss(&mut self, list_id: i64) {
        self.dismissed.insert(list_id);
    }

    pub fn failing(&self) -> usize {
        self.issues.len()
    }

    pub fn synced_at(&self, list_id: i64) -> Option<Instant> {
        self.synced.get(&list_id).copied()
    }

    /// A list was deleted. Forget what we knew about it.
    pub fn forget(&mut self, list_id: i64) {
        self.issues.remove(&list_id);
        self.synced.remove(&list_id);
        self.dismissed.remove(&list_id);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn report(issues: &[(i64, &str)], reached: &[i64]) -> SyncReport {
        let mut report = SyncReport::default();
        for (id, detail) in issues {
            report.add_issue(
                *id,
                SyncFailure {
                    kind: FailureKind::Other,
                    detail: (*detail).to_string(),
                },
            );
        }
        report.reached = reached.to_vec();
        report
    }

    #[test]
    fn one_failing_list_leaves_the_others_clean() {
        let mut scope = SyncScope::default();
        let now = Instant::now();
        scope.apply_report(&[1, 2, 3], &report(&[(2, "404")], &[1, 3]), now);
        assert!(scope.issue(2).is_some());
        assert!(scope.issue(1).is_none());
        assert!(scope.issue(3).is_none());
        assert_eq!(scope.failing(), 1);
        assert_eq!(scope.synced_at(1), Some(now));
        assert_eq!(scope.synced_at(2), None);
    }

    #[test]
    fn a_list_that_recovers_loses_its_error() {
        let mut scope = SyncScope::default();
        let t0 = Instant::now();
        scope.apply_report(&[1, 2], &report(&[(2, "404")], &[1]), t0);
        let t1 = t0 + Duration::from_secs(60);
        scope.apply_report(&[1, 2], &report(&[], &[1, 2]), t1);
        assert_eq!(scope.failing(), 0);
        assert_eq!(scope.synced_at(2), Some(t1));
    }

    #[test]
    fn another_accounts_report_does_not_touch_this_accounts_lists() {
        let mut scope = SyncScope::default();
        let now = Instant::now();
        scope.apply_report(&[1], &report(&[(1, "boom")], &[]), now);
        // Account B has lists 5 and 6 and syncs fine.
        scope.apply_report(&[5, 6], &report(&[], &[5, 6]), now);
        assert!(scope.issue(1).is_some());
    }

    #[test]
    fn an_unreachable_account_marks_all_its_lists_but_no_others() {
        let mut scope = SyncScope::default();
        scope.apply_failure(
            &[1, 2],
            &SyncFailure {
                kind: FailureKind::Unreachable,
                detail: "no route".into(),
            },
        );
        assert_eq!(scope.issue(1).unwrap().kind, FailureKind::Unreachable);
        assert!(scope.issue(2).is_some());
        assert!(scope.issue(3).is_none());
    }

    #[test]
    fn a_repeated_error_is_listed_once_in_the_details() {
        let mut report = SyncReport::default();
        for _ in 0..5 {
            report.add_issue(4, SyncFailure::other("http request returned 404 Not Found"));
        }
        let mut scope = SyncScope::default();
        scope.apply_report(&[4], &report, Instant::now());
        assert_eq!(
            scope.issue(4).unwrap().details_text(),
            "http request returned 404 Not Found"
        );
    }

    #[test]
    fn a_closed_banner_stays_closed_until_the_next_sync() {
        let mut scope = SyncScope::default();
        let now = Instant::now();
        scope.apply_report(&[1], &report(&[(1, "boom")], &[]), now);
        assert!(scope.banner_issue(1).is_some());
        scope.dismiss(1);
        assert!(scope.banner_issue(1).is_none());
        assert!(scope.issue(1).is_some(), "the status line keeps the error");
        scope.apply_report(&[1], &report(&[(1, "boom")], &[]), now);
        assert!(scope.banner_issue(1).is_some());
    }
}
