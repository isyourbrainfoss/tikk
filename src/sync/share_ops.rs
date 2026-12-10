// SPDX-License-Identifier: GPL-3.0-or-later
//! Sharing a list from the app. Each call opens its own session, does one
//! thing on the server and returns the shares as they are afterwards.
//!
//! Sharing needs the server, and nothing here is queued: an offline call
//! fails with [`ShareFailureKind::Offline`] and the dialog says so. A queued
//! share would be a promise the owner could not see being kept, and a person
//! added "later" could be someone the owner no longer wants to add.

use super::caldav::{DavFailure, Session};
use super::sharing::{Access, Candidate, Invite};

/// Where and as whom to talk. Passwords live only in memory.
#[derive(Debug, Clone)]
pub struct Connection {
    pub server_url: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareFailureKind {
    /// No answer from the server.
    Offline,
    /// 401.
    Auth,
    /// 403: sharing is off, not allowed for this user, or not their list.
    Forbidden,
    /// 404: the calendar is not there.
    Missing,
    /// The server does not do Nextcloud calendar sharing.
    Unsupported,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareFailure {
    pub kind: ShareFailureKind,
    pub detail: String,
}

impl ShareFailure {
    pub fn from_status(status: Option<u16>, detail: String) -> Self {
        let kind = match status {
            None => ShareFailureKind::Offline,
            Some(401) => ShareFailureKind::Auth,
            Some(403) => ShareFailureKind::Forbidden,
            Some(404) => ShareFailureKind::Missing,
            Some(_) => ShareFailureKind::Other,
        };
        Self { kind, detail }
    }

    fn unsupported() -> Self {
        Self {
            kind: ShareFailureKind::Unsupported,
            detail: "the server does not report calendar shares".to_string(),
        }
    }
}

impl From<DavFailure> for ShareFailure {
    fn from(err: DavFailure) -> Self {
        Self::from_status(err.status, err.message)
    }
}

impl std::fmt::Display for ShareFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

async fn open(connection: &Connection) -> Result<Session, ShareFailure> {
    Ok(Session::connect(
        &connection.server_url,
        &connection.username,
        &connection.password,
    )
    .await?)
}

async fn read(session: &Session, href: &str) -> Result<Invite, ShareFailure> {
    let invite = session.shares(href).await?;
    if invite.supported {
        Ok(invite)
    } else {
        Err(ShareFailure::unsupported())
    }
}

/// Who the list is shared with right now.
pub async fn load(connection: &Connection, href: &str) -> Result<Invite, ShareFailure> {
    read(&open(connection).await?, href).await
}

/// Share with someone, or change what they may do. Returns the shares after.
pub async fn grant(
    connection: &Connection,
    href: &str,
    principal: &str,
    access: Access,
) -> Result<Invite, ShareFailure> {
    let session = open(connection).await?;
    session
        .update_shares(href, &[(principal.to_string(), access)], &[])
        .await?;
    read(&session, href).await
}

/// Stop sharing with someone. Returns the shares after.
pub async fn revoke(
    connection: &Connection,
    href: &str,
    principal: &str,
) -> Result<Invite, ShareFailure> {
    let session = open(connection).await?;
    session
        .update_shares(href, &[], &[principal.to_string()])
        .await?;
    read(&session, href).await
}

/// People and groups whose name or id matches.
pub async fn search(
    connection: &Connection,
    href: &str,
    query: &str,
) -> Result<Vec<Candidate>, ShareFailure> {
    Ok(open(connection).await?.search_sharees(href, query).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statuses_become_the_message_the_dialog_shows() {
        let kind = |status| ShareFailure::from_status(status, String::new()).kind;
        assert_eq!(kind(None), ShareFailureKind::Offline);
        assert_eq!(kind(Some(401)), ShareFailureKind::Auth);
        assert_eq!(kind(Some(403)), ShareFailureKind::Forbidden);
        assert_eq!(kind(Some(404)), ShareFailureKind::Missing);
        assert_eq!(kind(Some(500)), ShareFailureKind::Other);
    }
}
