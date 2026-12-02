// SPDX-License-Identifier: GPL-3.0-or-later
//! GNOME Online Accounts, Nextcloud provider only.
//!
//! The password is read at sync time with `GetPassword` and kept in memory.
//! This module has not been exercised against a live GOA daemon on a phone.

use std::collections::HashMap;

use zbus::Connection;
use zbus::proxy;
use zbus::zvariant::OwnedValue;

#[derive(Debug, Clone)]
pub struct GoaAccount {
    /// Object path. Stored as `accounts.goa_account_id` and used for method calls.
    pub path: String,
    pub identity: String,
    pub uri: String,
    pub attention_needed: bool,
}

pub enum GoaList {
    /// `org.gnome.OnlineAccounts` is not on the session bus.
    Unavailable,
    Accounts(Vec<GoaAccount>),
}

#[proxy(
    interface = "org.gnome.OnlineAccounts.PasswordBased",
    default_service = "org.gnome.OnlineAccounts"
)]
trait PasswordBased {
    fn get_password(&self, id: &str) -> zbus::Result<String>;
}

#[proxy(
    interface = "org.gnome.OnlineAccounts.Account",
    default_service = "org.gnome.OnlineAccounts"
)]
trait GoaCredentials {
    fn ensure_credentials(&self) -> zbus::Result<i32>;
}

pub async fn list_nextcloud() -> Result<GoaList, String> {
    let connection = match Connection::session().await {
        Ok(connection) => connection,
        Err(err) => return Err(err.to_string()),
    };
    let proxy = match zbus::fdo::ObjectManagerProxy::builder(&connection)
        .destination("org.gnome.OnlineAccounts")
        .map_err(|err| err.to_string())?
        .path("/org/gnome/OnlineAccounts")
        .map_err(|err| err.to_string())?
        .build()
        .await
    {
        Ok(proxy) => proxy,
        Err(_) => return Ok(GoaList::Unavailable),
    };
    let objects = match proxy.get_managed_objects().await {
        Ok(objects) => objects,
        Err(_) => return Ok(GoaList::Unavailable),
    };
    let mut accounts = Vec::new();
    for (path, interfaces) in objects {
        let Some(account) = iface(&interfaces, "org.gnome.OnlineAccounts.Account") else {
            continue;
        };
        if prop_str(account, "ProviderType").as_deref() != Some("owncloud") {
            continue;
        }
        if prop_bool(account, "CalendarDisabled") {
            continue;
        }
        let Some(calendar) = iface(&interfaces, "org.gnome.OnlineAccounts.Calendar") else {
            continue;
        };
        let Some(uri) = prop_str(calendar, "Uri") else {
            continue;
        };
        let identity = prop_str(account, "Identity").unwrap_or_default();
        accounts.push(GoaAccount {
            path: path.to_string(),
            identity,
            uri,
            attention_needed: prop_bool(account, "AttentionNeeded"),
        });
    }
    accounts.sort_by(|a, b| a.identity.cmp(&b.identity));
    Ok(GoaList::Accounts(accounts))
}

pub async fn password_for(path: &str, attention_needed: bool) -> Result<String, String> {
    let connection = Connection::session().await.map_err(|err| err.to_string())?;
    if attention_needed {
        let account = GoaCredentialsProxy::builder(&connection)
            .path(path)
            .map_err(|err| err.to_string())?
            .build()
            .await
            .map_err(|err| err.to_string())?;
        account
            .ensure_credentials()
            .await
            .map_err(|err| format!("Online Accounts needs attention: {err}"))?;
    }
    let proxy = PasswordBasedProxy::builder(&connection)
        .path(path)
        .map_err(|err| err.to_string())?
        .build()
        .await
        .map_err(|err| err.to_string())?;
    proxy
        .get_password("password")
        .await
        .map_err(|err| err.to_string())
}

fn iface<'a>(
    interfaces: &'a HashMap<zbus::names::OwnedInterfaceName, HashMap<String, OwnedValue>>,
    name: &str,
) -> Option<&'a HashMap<String, OwnedValue>> {
    interfaces
        .iter()
        .find(|(iface, _)| iface.as_str() == name)
        .map(|(_, props)| props)
}

fn prop_str(props: &HashMap<String, OwnedValue>, name: &str) -> Option<String> {
    props
        .get(name)
        .and_then(|value| <&str>::try_from(value).ok().map(str::to_string))
}

fn prop_bool(props: &HashMap<String, OwnedValue>, name: &str) -> bool {
    props
        .get(name)
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false)
}
