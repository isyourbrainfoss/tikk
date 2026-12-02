// SPDX-License-Identifier: GPL-3.0-or-later
//! Account sources. Passwords stay in memory or in the secret service.
//!
//! D-Bus and keyring calls run on a worker thread. The GTK thread only
//! receives the result.

mod goa;
mod secrets;

pub use goa::{GoaAccount, GoaList, list_nextcloud, password_for};
pub use secrets::{delete_password, load_password, store_password};

use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;

/// Run a D-Bus future off the GTK thread and deliver the result on the main
/// context. A runtime or thread failure is `Err`; nothing here panics.
pub fn spawn_off_main<T, Fut>(future: Fut, done: impl FnOnce(Result<T, String>) + 'static)
where
    T: Send + 'static,
    Fut: Future<Output = Result<T, String>> + Send + 'static,
{
    let (tx, rx) = async_channel::bounded(1);
    let spawned = std::thread::Builder::new()
        .name("tikk-accounts".into())
        .spawn(move || {
            let outcome = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime.block_on(future),
                Err(err) => Err(format!("account runtime: {err}")),
            };
            let _ = tx.send_blocking(outcome);
        });
    if let Err(err) = spawned {
        done(Err(format!("could not start the account worker: {err}")));
        return;
    }
    type Done<T> = Rc<RefCell<Option<Box<dyn FnOnce(Result<T, String>)>>>>;
    let done: Done<T> = Rc::new(RefCell::new(Some(Box::new(done))));
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
        match rx.try_recv() {
            Ok(outcome) => {
                if let Some(done) = done.borrow_mut().take() {
                    done(outcome);
                }
                gtk::glib::ControlFlow::Break
            }
            Err(async_channel::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
            Err(async_channel::TryRecvError::Closed) => {
                if let Some(done) = done.borrow_mut().take() {
                    done(Err("account worker stopped before it answered".to_string()));
                }
                gtk::glib::ControlFlow::Break
            }
        }
    });
}
