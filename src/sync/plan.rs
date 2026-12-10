// SPDX-License-Identifier: GPL-3.0-or-later
//! Decisions the sync engine makes before it touches HTTP.
//! Pushing only happens for tasks the user changed (`dirty`) or deleted
//! (`tombstone`). A 412 never becomes a blind PUT.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushAction {
    /// PUT with `If-None-Match: *`.
    Create,
    /// PUT with `If-Match` of the stored etag.
    Update,
    /// DELETE with `If-Match` of the stored etag.
    Delete,
    /// Tombstone of a task the server never had. Drop the row locally.
    DropNeverSynced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteAction {
    /// Take the server copy. The local row was clean.
    Upsert,
    /// Server dropped a clean task.
    DeleteLocal,
    /// Both sides changed. Three-way merge, then PUT `If-Match`.
    Merge,
    /// Local edit, server resource is gone. PUT `If-None-Match: *`.
    Recreate,
    /// Local edit, server etag unchanged. Push the local body.
    KeepLocal,
    /// Local delete, server resource already gone.
    DropTombstone,
    /// Local delete, server resource changed. Keep the server copy.
    AdoptRemote,
    /// Local delete, server resource unchanged. DELETE `If-Match`.
    DeleteOnServer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict412 {
    /// Refetch returned a body. Merge and PUT `If-Match` the new etag.
    MergeAndPut,
    /// Refetch was 404 and the local change is an edit. Recreate with `If-None-Match: *`.
    Recreate,
    /// Refetch returned a body and the local change is a delete. Keep the server copy.
    AdoptRemote,
    /// Refetch was 404 and the local change is a delete. Drop the row.
    AlreadyGone,
}

/// `None` when the task must not be pushed.
pub fn plan_push(dirty: bool, tombstone: bool, has_etag: bool) -> Option<PushAction> {
    if tombstone {
        return Some(if has_etag {
            PushAction::Delete
        } else {
            PushAction::DropNeverSynced
        });
    }
    if dirty {
        return Some(if has_etag {
            PushAction::Update
        } else {
            PushAction::Create
        });
    }
    None
}

pub fn plan_remote(
    dirty: bool,
    tombstone: bool,
    remote_present: bool,
    etag_changed: bool,
) -> RemoteAction {
    if tombstone {
        if !remote_present {
            RemoteAction::DropTombstone
        } else if etag_changed {
            RemoteAction::AdoptRemote
        } else {
            RemoteAction::DeleteOnServer
        }
    } else if dirty {
        if !remote_present {
            RemoteAction::Recreate
        } else if etag_changed {
            RemoteAction::Merge
        } else {
            RemoteAction::KeepLocal
        }
    } else if remote_present {
        RemoteAction::Upsert
    } else {
        RemoteAction::DeleteLocal
    }
}

pub fn after_412(tombstone: bool, remote_found: bool) -> Conflict412 {
    match (tombstone, remote_found) {
        (false, true) => Conflict412::MergeAndPut,
        (false, false) => Conflict412::Recreate,
        (true, true) => Conflict412::AdoptRemote,
        (true, false) => Conflict412::AlreadyGone,
    }
}

/// How a failed PUT or DELETE is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteFailure {
    /// 403, 404 or 405. Final. Undo the local change; never retry it.
    Refused(u16),
    /// 412. Refetch, merge once, and fall back to the server copy.
    Conflict,
    /// Network or server trouble. The change stays queued for the next sync.
    Transient,
}

pub fn classify_write_failure(status: Option<u16>) -> WriteFailure {
    match status {
        Some(code @ 403..=405) => WriteFailure::Refused(code),
        Some(412) => WriteFailure::Conflict,
        _ => WriteFailure::Transient,
    }
}

/// 403 and 409 mean the stored sync-token is unusable. Fall back to a full
/// listing. libdav only promotes a 403 whose body cites `DAV:valid-sync-token`;
/// a bare 403 or a 409 still needs the same fallback.
pub fn sync_token_rejected(status: u16) -> bool {
    status == 403 || status == 409
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_only_user_changes() {
        assert_eq!(plan_push(false, false, true), None);
        assert_eq!(plan_push(false, false, false), None);
        assert_eq!(plan_push(true, false, false), Some(PushAction::Create));
        assert_eq!(plan_push(true, false, true), Some(PushAction::Update));
        assert_eq!(plan_push(true, true, true), Some(PushAction::Delete));
        assert_eq!(
            plan_push(true, true, false),
            Some(PushAction::DropNeverSynced)
        );
    }

    #[test]
    fn remote_apply_matrix() {
        assert_eq!(plan_remote(false, false, true, true), RemoteAction::Upsert);
        assert_eq!(
            plan_remote(false, false, false, false),
            RemoteAction::DeleteLocal
        );
        assert_eq!(plan_remote(true, false, true, true), RemoteAction::Merge);
        assert_eq!(
            plan_remote(true, false, true, false),
            RemoteAction::KeepLocal
        );
        assert_eq!(
            plan_remote(true, false, false, false),
            RemoteAction::Recreate
        );
        assert_eq!(
            plan_remote(true, true, false, false),
            RemoteAction::DropTombstone
        );
        assert_eq!(
            plan_remote(true, true, true, true),
            RemoteAction::AdoptRemote
        );
        assert_eq!(
            plan_remote(true, true, true, false),
            RemoteAction::DeleteOnServer
        );
    }

    #[test]
    fn precondition_failed_never_blind_creates() {
        assert_eq!(after_412(false, true), Conflict412::MergeAndPut);
        assert_eq!(after_412(false, false), Conflict412::Recreate);
        assert_eq!(after_412(true, true), Conflict412::AdoptRemote);
        assert_eq!(after_412(true, false), Conflict412::AlreadyGone);
    }

    #[test]
    fn failed_writes_are_final_conflicts_or_transient() {
        for code in [403, 404, 405] {
            assert_eq!(
                classify_write_failure(Some(code)),
                WriteFailure::Refused(code)
            );
        }
        assert_eq!(classify_write_failure(Some(412)), WriteFailure::Conflict);
        for status in [None, Some(401), Some(409), Some(500), Some(503)] {
            assert_eq!(classify_write_failure(status), WriteFailure::Transient);
        }
    }

    #[test]
    fn rejected_sync_tokens() {
        assert!(sync_token_rejected(403));
        assert!(sync_token_rejected(409));
        assert!(!sync_token_rejected(401));
        assert!(!sync_token_rejected(412));
        assert!(!sync_token_rejected(200));
    }
}
