// SPDX-License-Identifier: GPL-3.0-or-later
//! CalDAV sync. The planner is pure and tested without a network.

mod plan;

pub use plan::{
    after_412, plan_push, plan_remote, sync_token_rejected, Conflict412, PushAction, RemoteAction,
};
