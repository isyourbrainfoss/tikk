// SPDX-License-Identifier: GPL-3.0-or-later
//! When a sync is allowed to start. The GTK shell asks this before it sends
//! a command. Manual mode is an interval of zero seconds.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncReason {
    /// About a second after the window opens.
    Startup,
    /// The Sync now button or menu item.
    Button,
    /// A local edit, after the short debounce.
    Edit,
    /// The user added a GOA account or saved a manual app password.
    AccountAdded,
    /// The user removed an account. The lists are gone; nothing to upload.
    AccountRemoved,
    /// A local list was attached to an account.
    ListAttached,
    /// The repeating timer.
    Interval,
}

/// `interval_secs == 0` is manual: the timer does not sync. Startup, the
/// button, edits, a new account, and attaching a list still do.
pub fn should_sync(reason: SyncReason, interval_secs: u64) -> bool {
    match reason {
        SyncReason::AccountRemoved => false,
        SyncReason::Interval => interval_secs > 0,
        SyncReason::Startup
        | SyncReason::Button
        | SyncReason::Edit
        | SyncReason::AccountAdded
        | SyncReason::ListAttached => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_account_syncs_and_removing_one_does_not() {
        assert!(should_sync(SyncReason::AccountAdded, 0));
        assert!(should_sync(SyncReason::AccountAdded, 300));
        assert!(!should_sync(SyncReason::AccountRemoved, 300));
    }

    #[test]
    fn attaching_a_list_syncs_even_when_the_timer_is_manual() {
        assert!(should_sync(SyncReason::ListAttached, 0));
        assert!(should_sync(SyncReason::Button, 0));
        assert!(should_sync(SyncReason::Startup, 0));
        assert!(should_sync(SyncReason::Edit, 0));
        assert!(!should_sync(SyncReason::Interval, 0));
        assert!(should_sync(SyncReason::Interval, 60));
    }
}
