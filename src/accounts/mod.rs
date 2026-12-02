// SPDX-License-Identifier: GPL-3.0-or-later
//! Account sources. Passwords stay in memory or in the secret service.

mod goa;
mod secrets;

pub use goa::{list_nextcloud, password_for, GoaAccount, GoaList};
pub use secrets::{delete_password, load_password, store_password};

use std::future::Future;

/// Run a short D-Bus future on the GTK thread. The sync worker is a different
/// runtime and does not talk to the secret service or Online Accounts.
pub fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("account runtime")
        .block_on(future)
}
