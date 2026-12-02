// SPDX-License-Identifier: GPL-3.0-or-later
//! CalDAV sync. The planner is pure and tested without a network.

mod caldav;
mod engine;
mod plan;

pub use caldav::server_base;
pub use engine::{sync_account, Command, Event, Handle};
pub use plan::{
    after_412, plan_push, plan_remote, sync_token_rejected, Conflict412, PushAction, RemoteAction,
};
