// SPDX-License-Identifier: GPL-3.0-or-later
//! Manual account passwords via oo7.
//!
//! oo7 picks the host Secret Service, or the Flatpak secret portal file
//! backend when the app is sandboxed. The password is not a SQLite column.

use crate::APP_ID;

fn attributes(account_id: i64) -> [(&'static str, String); 2] {
    [
        ("app", APP_ID.to_string()),
        ("account", account_id.to_string()),
    ]
}

pub async fn store_password(account_id: i64, password: &str) -> Result<(), String> {
    let keyring = oo7::Keyring::new().await.map_err(|err| err.to_string())?;
    let attrs = attributes(account_id);
    keyring
        .create_item("Tikk Nextcloud", &attrs, oo7::Secret::text(password), true)
        .await
        .map_err(|err| err.to_string())
}

pub async fn load_password(account_id: i64) -> Result<String, String> {
    let keyring = oo7::Keyring::new().await.map_err(|err| err.to_string())?;
    let attrs = attributes(account_id);
    let items = keyring
        .search_items(&attrs)
        .await
        .map_err(|err| err.to_string())?;
    let Some(item) = items.into_iter().next() else {
        return Err("no app password stored for this account".into());
    };
    let secret = item.secret().await.map_err(|err| err.to_string())?;
    secret
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| "stored app password is not text".into())
}

pub async fn delete_password(account_id: i64) -> Result<(), String> {
    let keyring = oo7::Keyring::new().await.map_err(|err| err.to_string())?;
    let attrs = attributes(account_id);
    keyring
        .delete(&attrs)
        .await
        .map_err(|err| err.to_string())
}
