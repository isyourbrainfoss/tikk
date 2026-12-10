// SPDX-License-Identifier: GPL-3.0-or-later
//! What one account sync tells the UI. Errors belong to a list, not to the
//! whole app, so the UI can show each list's own state and nothing else.

use crate::store::ChangeKind;

use super::caldav::DavFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    /// No answer from the server.
    Unreachable,
    /// 401: the login was refused.
    Auth,
    /// 5xx.
    Server,
    Other,
}

impl FailureKind {
    pub fn of_status(status: Option<u16>) -> Self {
        match status {
            None => Self::Unreachable,
            Some(401) => Self::Auth,
            Some(code) if code >= 500 => Self::Server,
            Some(_) => Self::Other,
        }
    }
}

/// A failed step. `detail` is the full text, for the details dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncFailure {
    pub kind: FailureKind,
    pub detail: String,
}

impl SyncFailure {
    pub fn other(detail: impl Into<String>) -> Self {
        Self {
            kind: FailureKind::Other,
            detail: detail.into(),
        }
    }
}

impl From<DavFailure> for SyncFailure {
    fn from(err: DavFailure) -> Self {
        Self {
            kind: FailureKind::of_status(err.status),
            detail: err.message,
        }
    }
}

impl From<String> for SyncFailure {
    fn from(detail: String) -> Self {
        Self::other(detail)
    }
}

impl std::fmt::Display for SyncFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

/// Everything that went wrong in one list, each distinct text once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListIssue {
    pub list_id: i64,
    pub kind: FailureKind,
    pub details: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// The list is read-only for this user. Nothing was sent.
    ReadOnly,
    /// The server answered 403, 404 or 405 to the write.
    Refused(u16),
    /// The server copy changed again after a merge. Its version was kept.
    Conflict,
}

/// A local change that was undone because the server will not take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub list_id: i64,
    pub summary: String,
    pub change: ChangeKind,
    pub reason: RejectReason,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub issues: Vec<ListIssue>,
    pub rejections: Vec<Rejection>,
    /// Lists that were reached. A list with an issue is still in here when its
    /// pull worked and only a push failed.
    pub reached: Vec<i64>,
}

impl SyncReport {
    pub fn add_issue(&mut self, list_id: i64, failure: SyncFailure) {
        match self
            .issues
            .iter_mut()
            .find(|issue| issue.list_id == list_id)
        {
            Some(issue) => {
                if !issue.details.contains(&failure.detail) {
                    issue.details.push(failure.detail);
                }
            }
            None => self.issues.push(ListIssue {
                list_id,
                kind: failure.kind,
                details: vec![failure.detail],
            }),
        }
    }

    pub fn issue(&self, list_id: i64) -> Option<&ListIssue> {
        self.issues.iter().find(|issue| issue.list_id == list_id)
    }

    /// Nothing failed and nothing was rolled back.
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty() && self.rejections.is_empty()
    }

    /// The error texts as one list, for logs and tests.
    pub fn messages(&self) -> Vec<String> {
        self.issues
            .iter()
            .flat_map(|issue| issue.details.clone())
            .collect()
    }

    pub fn redact(&mut self, password: &str) {
        for issue in &mut self.issues {
            for detail in &mut issue.details {
                *detail = super::caldav::redact(detail, password);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(kind: FailureKind, detail: &str) -> SyncFailure {
        SyncFailure {
            kind,
            detail: detail.into(),
        }
    }

    #[test]
    fn the_same_error_is_kept_once_per_list() {
        let mut report = SyncReport::default();
        for _ in 0..4 {
            report.add_issue(7, failure(FailureKind::Other, "http request returned 404"));
        }
        report.add_issue(7, failure(FailureKind::Other, "another"));
        assert_eq!(report.issues.len(), 1);
        assert_eq!(
            report.issue(7).unwrap().details,
            ["http request returned 404", "another"]
        );
    }

    #[test]
    fn an_error_in_one_list_is_not_in_another() {
        let mut report = SyncReport::default();
        report.add_issue(1, failure(FailureKind::Other, "boom"));
        assert!(report.issue(1).is_some());
        assert!(report.issue(2).is_none());
        assert!(!report.is_clean());
    }

    #[test]
    fn failure_kinds_follow_the_status() {
        assert_eq!(FailureKind::of_status(None), FailureKind::Unreachable);
        assert_eq!(FailureKind::of_status(Some(401)), FailureKind::Auth);
        assert_eq!(FailureKind::of_status(Some(503)), FailureKind::Server);
        assert_eq!(FailureKind::of_status(Some(404)), FailureKind::Other);
    }

    #[test]
    fn redaction_reaches_every_detail() {
        let mut report = SyncReport::default();
        report.add_issue(1, failure(FailureKind::Other, "basic ada:s3cret failed"));
        report.redact("s3cret");
        assert_eq!(report.issue(1).unwrap().details[0], "basic ada:•••• failed");
    }
}
