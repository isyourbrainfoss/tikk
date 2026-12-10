// SPDX-License-Identifier: GPL-3.0-or-later
//! CalDAV sync. The planner is pure and tested without a network.

mod caldav;
mod engine;
mod plan;
mod policy;
mod report;
mod scope;
mod share_ops;
pub mod sharing;

pub use caldav::{parse_privileges, server_base, write_refused};
pub use engine::{Command, Event, Handle, sync_account};
pub use plan::{
    Conflict412, PushAction, RemoteAction, WriteFailure, after_412, classify_write_failure,
    plan_push, plan_remote, sync_token_rejected,
};
pub use policy::{SyncReason, should_sync};
pub use report::{FailureKind, ListIssue, RejectReason, Rejection, SyncFailure, SyncReport};
pub use scope::{Issue, SyncScope};
pub use share_ops::{
    Connection, ShareFailure, ShareFailureKind, grant, load as load_shares, revoke,
    search as search_sharees,
};
