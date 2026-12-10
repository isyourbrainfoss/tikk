// SPDX-License-Identifier: GPL-3.0-or-later
//! CalDAV session on top of libdav. Passwords are an `AddAuthorization`
//! header only. They are never written to disk and are stripped from errors.

use std::collections::HashMap;

use http::Uri;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use libdav::caldav::{
    CalDavClient, CalendarComponent, CreateCalendar, FindCalendarHomeSet, FindCalendars,
    GetCalendarResources, GetSupportedComponents,
};
use libdav::dav::FindCurrentUserPrincipalError;
use libdav::dav::{
    Delete, GetEtag, GetProperty, ListResources, Propfind, PutResource, SyncCollection,
    WebDavClient, WebDavError, mime_types,
};
use libdav::names;
use libdav::{Depth, PropertyName};
use tower_http::auth::AddAuthorization;

use super::plan::sync_token_rejected;
use super::sharing;

type Connector = hyper_rustls::HttpsConnector<HttpConnector>;
type Http = Client<Connector, String>;
type Authed = AddAuthorization<Http>;

#[derive(Debug)]
pub struct DavFailure {
    pub message: String,
    pub status: Option<u16>,
    /// Stored sync-token was rejected (403, 409, or `DAV:valid-sync-token`).
    pub token_rejected: bool,
    /// `If-Match` / `If-None-Match` failed. Never answer this with a blind PUT.
    pub conflict: bool,
}

impl DavFailure {
    /// The server refused this write for good: no permission, a missing
    /// target, or a method the collection does not take. Nextcloud answers a
    /// PUT into a read-only shared calendar with 404, not 403.
    pub fn refused(&self) -> bool {
        self.status.is_some_and(write_refused)
    }
}

/// 403, 404 and 405 on a PUT or DELETE are final. Retrying cannot help.
pub fn write_refused(status: u16) -> bool {
    matches!(status, 403..=405)
}

impl std::fmt::Display for DavFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone)]
pub struct RemoteCalendar {
    pub href: String,
    pub name: String,
    pub color: Option<String>,
    /// From `DAV:current-user-privilege-set`. `None` when the server did not
    /// say, which is treated as writable.
    pub writable: Option<bool>,
    /// From `DAV:owner`: the calendar belongs to the signed-in user. `None`
    /// when the server did not say, which is treated as owned.
    pub owned: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct RemoteChange {
    pub href: String,
    pub etag: Option<String>,
    pub deleted: bool,
}

/// A sync-collection report, or a full listing when the token is unusable.
#[derive(Debug)]
pub struct CollectionDelta {
    pub new_token: Option<String>,
    pub changes: Vec<RemoteChange>,
    /// When set, `changes` is the full membership. Hrefs missing locally are gone.
    pub full: bool,
}

#[derive(Debug, Clone)]
pub struct FetchedBody {
    pub href: String,
    pub etag: String,
    pub data: String,
}

pub struct Session {
    client: CalDavClient<Authed>,
    password: String,
}

impl Session {
    pub async fn connect(
        server_url: &str,
        username: &str,
        password: &str,
    ) -> Result<Self, DavFailure> {
        let base = server_base(server_url).map_err(|message| DavFailure {
            message,
            status: None,
            token_rejected: false,
            conflict: false,
        })?;
        let connector = match HttpsConnectorBuilder::new().with_native_roots() {
            Ok(builder) => builder.https_or_http().enable_http1().build(),
            Err(_) => HttpsConnectorBuilder::new()
                .with_webpki_roots()
                .https_or_http()
                .enable_http1()
                .build(),
        };
        let http = Client::builder(TokioExecutor::new()).build(connector);
        let http = AddAuthorization::basic(http, username, password);
        let webdav = WebDavClient::new(base, http);
        let client = CalDavClient::new(webdav);
        Ok(Self {
            client,
            password: password.to_string(),
        })
    }

    pub async fn discover(&self) -> Result<(String, Vec<RemoteCalendar>), DavFailure> {
        let principal =
            self.client
                .find_current_user_principal()
                .await
                .map_err(|err| match err {
                    FindCurrentUserPrincipalError::RequestError(err) => self.classify(false, err),
                    other => self.fail(other.to_string(), None, false),
                })?;
        let principal_path = principal
            .as_ref()
            .map(|uri| uri.path().to_string())
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| "/".to_string());
        let homes = self
            .client
            .request(FindCalendarHomeSet::new(&principal_path))
            .await
            .map_err(|err| self.classify(false, err))?;
        let home = homes
            .home_sets
            .first()
            .map(|uri| uri.path().to_string())
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| principal_path.clone());
        let found = self
            .client
            .request(FindCalendars::new(&home))
            .await
            .map_err(|err| self.classify(false, err))?;
        // One PROPFIND over the home set. A failure only means "unknown".
        let (privileges, owners) = self.home_info(&home).await.unwrap_or_default();
        let me = normalise_principal(&principal_path);
        let mut calendars = Vec::new();
        for calendar in found.calendars {
            // One calendar that does not answer supported-calendar-component-set
            // must not abort discovery of the others.
            let components = match self
                .client
                .request(GetSupportedComponents::new(&calendar.href))
                .await
            {
                Ok(components) => components.components,
                Err(_) => continue,
            };
            if !supports_vtodo(&components) {
                continue;
            }
            let name = calendar_prop(&calendar.properties, "displayname")
                .unwrap_or("Tasks")
                .to_string();
            let color = calendar_prop(&calendar.properties, "calendar-color").map(str::to_string);
            let key = normalise_href(&calendar.href);
            let writable = privileges.get(&key).copied();
            let owned = owners
                .get(&key)
                .map(|owner| normalise_principal(owner) == me);
            calendars.push(RemoteCalendar {
                href: calendar.href,
                name,
                color,
                writable,
                owned,
            });
        }
        Ok((home, calendars))
    }

    /// Whether the current user may write each collection under `home`, and
    /// who owns it. Both are keyed by the normalised href. A collection the
    /// server gave no answer for is absent.
    pub async fn home_info(
        &self,
        home: &str,
    ) -> Result<(HashMap<String, bool>, HashMap<String, String>), DavFailure> {
        let response = self
            .client
            .request(
                Propfind::new(home)
                    .with_properties(&[&PRIVILEGE_SET, &OWNER])
                    .with_depth(Depth::One),
            )
            .await
            .map_err(|err| self.classify(false, err))?;
        let body = String::from_utf8_lossy(&response.body);
        let privileges = parse_privileges(&body)
            .into_iter()
            .filter_map(|(href, writable)| {
                writable.map(|writable| (normalise_href(&href), writable))
            })
            .collect();
        let owners = sharing::parse_owners(&body)
            .into_iter()
            .filter_map(|(href, owner)| owner.map(|owner| (normalise_href(&href), owner)))
            .collect();
        Ok((privileges, owners))
    }

    /// The people and groups a calendar is shared with.
    pub async fn shares(&self, href: &str) -> Result<sharing::Invite, DavFailure> {
        let response = self
            .client
            .request(Propfind::new(href).with_properties(&[&INVITE]))
            .await
            .map_err(|err| self.classify(false, err))?;
        sharing::parse_invite(&String::from_utf8_lossy(&response.body))
            .map_err(|err| self.fail(format!("unreadable sharing answer: {err}"), None, false))
    }

    /// Add or change (`set`) and remove people. Nextcloud answers 200.
    pub async fn update_shares(
        &self,
        href: &str,
        set: &[(String, sharing::Access)],
        remove: &[String],
    ) -> Result<(), DavFailure> {
        let uri = self
            .client
            .relative_uri(href)
            .map_err(|err| self.fail(err.to_string(), None, false))?;
        let request = http::Request::builder()
            .method(http::Method::POST)
            .uri(uri)
            .header(http::header::CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(sharing::share_request(set, remove))
            .map_err(|err| self.fail(err.to_string(), None, false))?;
        self.send(request).await.map(|_| ())
    }

    /// Search users and groups. `list_href` only locates the Nextcloud root.
    pub async fn search_sharees(
        &self,
        list_href: &str,
        query: &str,
    ) -> Result<Vec<sharing::Candidate>, DavFailure> {
        let root = sharing::nextcloud_root(list_href).ok_or_else(|| {
            self.fail("this server has no sharee search".to_string(), None, false)
        })?;
        let uri = self.uri_for(&sharing::sharee_search_path(&root, query))?;
        let request = http::Request::builder()
            .method(http::Method::GET)
            .uri(uri)
            .header("OCS-APIRequest", "true")
            .header(http::header::ACCEPT, "application/xml")
            .body(String::new())
            .map_err(|err| self.fail(err.to_string(), None, false))?;
        let body = self.send(request).await?;
        sharing::parse_sharee_search(&body).map_err(|err| self.fail(err, None, false))
    }

    fn uri_for(&self, path_and_query: &str) -> Result<Uri, DavFailure> {
        let mut parts = self.client.base_url().clone().into_parts();
        parts.path_and_query = Some(
            path_and_query
                .parse()
                .map_err(|err: http::uri::InvalidUri| self.fail(err.to_string(), None, false))?,
        );
        Uri::from_parts(parts).map_err(|err| self.fail(err.to_string(), None, false))
    }

    /// One request outside the libdav request types. Any non-2xx is an error
    /// that carries the status.
    async fn send(&self, request: http::Request<String>) -> Result<String, DavFailure> {
        let (head, body) = self
            .client
            .request_raw(request)
            .await
            .map_err(|err| self.fail(err.to_string(), None, false))?;
        if !head.status.is_success() {
            return Err(self.fail(
                format!("http request returned {}", head.status),
                Some(head.status.as_u16()),
                false,
            ));
        }
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    pub async fn collection_props(
        &self,
        href: &str,
    ) -> Result<(Option<String>, Option<String>), DavFailure> {
        let token = self.property(href, &names::SYNC_TOKEN).await?;
        let ctag_name = PropertyName::new(names::CALENDAR_SERVER, "getctag");
        let ctag: Option<String> = self.property(href, &ctag_name).await.unwrap_or_default();
        Ok((token, ctag))
    }

    pub async fn delta(
        &self,
        href: &str,
        token: Option<&str>,
    ) -> Result<CollectionDelta, DavFailure> {
        if let Some(token) = token {
            match self.sync_report(href, Some(token)).await {
                Ok(delta) => return Ok(delta),
                Err(err) if err.token_rejected => {}
                Err(err) => return Err(err),
            }
        }
        self.full_listing(href).await
    }

    pub async fn fetch(
        &self,
        collection: &str,
        hrefs: &[String],
    ) -> Result<Vec<FetchedBody>, DavFailure> {
        if hrefs.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for chunk in hrefs.chunks(40) {
            let response = self
                .client
                .request(GetCalendarResources::new(collection).with_hrefs(chunk.iter().cloned()))
                .await
                .map_err(|err| self.classify(false, err))?;
            for resource in response.resources {
                match resource.content {
                    Ok(body) => out.push(FetchedBody {
                        href: resource.href,
                        etag: body.etag,
                        data: body.data,
                    }),
                    Err(status) if status.as_u16() == 404 => {}
                    Err(status) => {
                        return Err(self.fail(
                            format!("fetch {} returned {status}", resource.href),
                            Some(status.as_u16()),
                            false,
                        ));
                    }
                }
            }
        }
        Ok(out)
    }

    /// `None` when the resource is gone (404).
    pub async fn fetch_one(
        &self,
        collection: &str,
        href: &str,
    ) -> Result<Option<FetchedBody>, DavFailure> {
        let want = normalise_href(href);
        let bodies = self.fetch(collection, &[href.to_string()]).await?;
        Ok(bodies
            .into_iter()
            .find(|body| normalise_href(&body.href) == want))
    }

    pub async fn put_new(&self, href: &str, body: &str) -> Result<String, DavFailure> {
        let response = self
            .client
            .request(PutResource::new(href).create(body.to_string(), mime_types::CALENDAR))
            .await
            .map_err(|err| self.classify(true, err))?;
        self.etag_after_put(href, response.etag).await
    }

    pub async fn put_update(
        &self,
        href: &str,
        body: &str,
        etag: &str,
    ) -> Result<String, DavFailure> {
        let response = self
            .client
            .request(PutResource::new(href).update(
                body.to_string(),
                mime_types::CALENDAR,
                etag.to_string(),
            ))
            .await
            .map_err(|err| self.classify(true, err))?;
        self.etag_after_put(href, response.etag).await
    }

    pub async fn delete(&self, href: &str, etag: &str) -> Result<(), DavFailure> {
        self.client
            .request(Delete::new(href).with_etag(etag.to_string()))
            .await
            .map_err(|err| self.classify(true, err))?;
        Ok(())
    }

    pub async fn mkcalendar(&self, home: &str, name: &str) -> Result<String, DavFailure> {
        let href = new_collection_href(home);
        let components = [CalendarComponent::VTodo];
        self.client
            .request(
                CreateCalendar::new(&href)
                    .with_display_name(name)
                    .with_components(&components),
            )
            .await
            .map_err(|err| self.classify(false, err))?;
        Ok(href)
    }

    async fn property(
        &self,
        href: &str,
        name: &PropertyName<'static, 'static>,
    ) -> Result<Option<String>, DavFailure> {
        let response = self
            .client
            .request(GetProperty::new(href, name))
            .await
            .map_err(|err| self.classify(false, err))?;
        Ok(response.value.filter(|value| !value.is_empty()))
    }

    async fn sync_report(
        &self,
        href: &str,
        token: Option<&str>,
    ) -> Result<CollectionDelta, DavFailure> {
        let mut request = SyncCollection::new(href);
        if let Some(token) = token {
            request = request.with_sync_token(token);
        }
        let response = self
            .client
            .request(request)
            .await
            .map_err(|err| self.classify_sync(err))?;
        let mut changes = Vec::new();
        for href in response.deleted {
            changes.push(RemoteChange {
                href,
                etag: None,
                deleted: true,
            });
        }
        for item in response.changed {
            if item.resource_type.is_collection {
                continue;
            }
            changes.push(RemoteChange {
                href: item.href,
                etag: item.etag,
                deleted: false,
            });
        }
        let new_token = if response.new_sync_token.is_empty() {
            None
        } else {
            Some(response.new_sync_token)
        };
        Ok(CollectionDelta {
            new_token,
            changes,
            full: false,
        })
    }

    async fn full_listing(&self, href: &str) -> Result<CollectionDelta, DavFailure> {
        let listed = self
            .client
            .request(ListResources::new(href))
            .await
            .map_err(|err| self.classify(false, err))?;
        let mut changes = Vec::new();
        for item in listed.resources {
            if item.resource_type.is_collection {
                continue;
            }
            let missing = item.status.is_some_and(|status| status.as_u16() == 404);
            changes.push(RemoteChange {
                href: item.href,
                etag: item.etag,
                deleted: missing,
            });
        }
        let new_token = self.property(href, &names::SYNC_TOKEN).await.ok().flatten();
        Ok(CollectionDelta {
            new_token,
            changes,
            full: true,
        })
    }

    async fn etag_after_put(&self, href: &str, etag: Option<String>) -> Result<String, DavFailure> {
        if let Some(etag) = etag.filter(|etag| !etag.is_empty()) {
            return Ok(etag);
        }
        let response = self
            .client
            .request(GetEtag::new(href))
            .await
            .map_err(|err| self.classify(false, err))?;
        if response.etag.is_empty() {
            return Err(self.fail(
                format!("server accepted {href} without an etag"),
                None,
                false,
            ));
        }
        Ok(response.etag)
    }

    fn classify_sync<E: std::fmt::Display>(&self, err: WebDavError<E>) -> DavFailure {
        let mut failure = self.classify(false, err);
        if failure.status.is_some_and(sync_token_rejected) || matches_precondition(&failure) {
            failure.token_rejected = true;
        }
        failure
    }

    fn classify<E: std::fmt::Display>(&self, writing: bool, err: WebDavError<E>) -> DavFailure {
        let (status, conflict_precondition) = match &err {
            WebDavError::BadStatusCode(code) => (Some(code.as_u16()), false),
            WebDavError::PreconditionFailed(_) => (Some(412), true),
            _ => (None, false),
        };
        let conflict = writing && (status == Some(412) || conflict_precondition);
        self.fail(err.to_string(), status, conflict)
    }

    fn fail(&self, message: String, status: Option<u16>, conflict: bool) -> DavFailure {
        DavFailure {
            message: redact(&message, &self.password),
            status,
            token_rejected: false,
            conflict,
        }
    }
}

/// `DAV:owner` (RFC 3744). On a Nextcloud calendar shared with you it names
/// the sharer, not you.
const OWNER: PropertyName<'static, 'static> = PropertyName::new(names::DAV, "owner");

/// `oc:invite`: who a calendar is shared with (Nextcloud).
const INVITE: PropertyName<'static, 'static> = PropertyName::new(sharing::NS_OC, "invite");

/// `DAV:current-user-privilege-set` (RFC 3744).
const PRIVILEGE_SET: PropertyName<'static, 'static> =
    PropertyName::new(names::DAV, "current-user-privilege-set");

/// One entry per `DAV:response`: its href, and whether the privilege set says
/// the user may write. `None` when the response has no usable privilege set.
///
/// A set that holds `all`, `write`, `write-content` or `bind` is writable.
/// Anything else, including an empty set, is read-only. A Nextcloud calendar
/// shared read-only lists `read`, `read-acl` and `read-current-user-privilege-set`.
pub fn parse_privileges(xml: &str) -> Vec<(String, Option<bool>)> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let dav = |node: &roxmltree::Node<'_, '_>, name: &str| {
        node.is_element()
            && node.tag_name().name() == name
            && node.tag_name().namespace() == Some(names::DAV)
    };
    let mut out = Vec::new();
    for response in doc.descendants().filter(|node| dav(node, "response")) {
        let Some(href) = response
            .children()
            .find(|node| dav(node, "href"))
            .and_then(|node| node.text())
        else {
            continue;
        };
        let mut writable = None;
        for propstat in response.children().filter(|node| dav(node, "propstat")) {
            let ok = propstat
                .children()
                .find(|node| dav(node, "status"))
                .and_then(|node| node.text())
                .is_none_or(|status| status.contains(" 200"));
            if !ok {
                continue;
            }
            let Some(set) = propstat
                .descendants()
                .find(|node| dav(node, "current-user-privilege-set"))
            else {
                continue;
            };
            let granted: Vec<&str> = set
                .descendants()
                .filter(|node| node.is_element())
                .filter(|node| node.tag_name().namespace() == Some(names::DAV))
                .map(|node| node.tag_name().name())
                .collect();
            writable = Some(
                ["all", "write", "write-content", "bind"]
                    .iter()
                    .any(|name| granted.contains(name)),
            );
        }
        out.push((href.trim().to_string(), writable));
    }
    out
}

fn matches_precondition(failure: &DavFailure) -> bool {
    failure.message.contains("valid-sync-token") || failure.message.contains("precondition failed")
}

fn supports_vtodo(components: &[CalendarComponent]) -> bool {
    components.is_empty()
        || components
            .iter()
            .any(|component| component == &CalendarComponent::VTodo)
}

fn calendar_prop<'a>(
    properties: &'a [(
        &'static libdav::PropertyName<'static, 'static>,
        Option<String>,
    )],
    name: &str,
) -> Option<&'a str> {
    properties
        .iter()
        .find(|(property, _)| property.name() == name)
        .and_then(|(_, value)| value.as_deref())
        .filter(|value| !value.is_empty())
}

/// Drop userinfo. Authentication is the `Authorization` header, not the URL.
pub fn server_base(raw: &str) -> Result<Uri, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let uri: Uri = trimmed
        .parse()
        .map_err(|err: http::uri::InvalidUri| err.to_string())?;
    let scheme = uri
        .scheme_str()
        .ok_or_else(|| "server URL needs http or https".to_string())?;
    if scheme != "https" && scheme != "http" {
        return Err(format!("unsupported server URL scheme {scheme}"));
    }
    let authority = uri
        .authority()
        .ok_or_else(|| "server URL needs a host".to_string())?;
    let host = authority.host();
    let bare = match authority.port_u16() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    let path = uri.path();
    let path = if path.is_empty() { "/" } else { path };
    format!("{scheme}://{bare}{path}")
        .parse()
        .map_err(|err: http::uri::InvalidUri| err.to_string())
}

pub fn resource_href(collection: &str, uid: &str) -> String {
    let mut href = collection.to_string();
    if !href.ends_with('/') {
        href.push('/');
    }
    for ch in uid.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '@' | '-' | '_' | '.') {
            href.push(ch);
        } else {
            href.push('_');
        }
    }
    href.push_str(".ics");
    href
}

pub fn new_collection_href(home: &str) -> String {
    let mut href = home.to_string();
    if !href.ends_with('/') {
        href.push('/');
    }
    href.push_str("tikk-");
    href.push_str(&uuid::Uuid::new_v4().to_string());
    href.push('/');
    href
}

pub fn normalise_href(href: &str) -> String {
    libdav::encoding::normalise_percent_encoded(href)
        .map(|value| value.into_owned())
        .unwrap_or_else(|_| href.to_string())
}

/// A principal URL without its trailing slash, percent-decoded, so the owner
/// of a calendar and the current user's principal compare equal.
fn normalise_principal(href: &str) -> String {
    normalise_href(href).trim_end_matches('/').to_string()
}

pub fn redact(message: &str, password: &str) -> String {
    if password.is_empty() {
        return message.to_string();
    }
    message.replace(password, "••••")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_base_strips_userinfo_and_keeps_the_dav_path() {
        let uri = server_base("https://ada:secret@cloud.example/remote.php/dav/").unwrap();
        assert_eq!(uri.scheme_str(), Some("https"));
        assert_eq!(uri.authority().unwrap().as_str(), "cloud.example");
        assert_eq!(uri.path(), "/remote.php/dav");
        assert!(server_base("ftp://cloud.example").is_err());
    }

    #[test]
    fn resource_href_is_one_ics_under_the_collection() {
        assert_eq!(
            resource_href("/remote.php/dav/calendars/ada/tasks/", "abc@tikk"),
            "/remote.php/dav/calendars/ada/tasks/abc@tikk.ics"
        );
        assert_eq!(resource_href("/tasks", "a b"), "/tasks/a_b.ics");
    }

    const READ_ONLY_SHARE: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:cal="urn:ietf:params:xml:ns:caldav">
  <d:response>
    <d:href>/remote.php/dav/calendars/kristian/</d:href>
    <d:propstat>
      <d:prop><d:current-user-privilege-set>
        <d:privilege><d:all/></d:privilege>
      </d:current-user-privilege-set></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/calendars/kristian/tasks/</d:href>
    <d:propstat>
      <d:prop><d:current-user-privilege-set>
        <d:privilege><d:read/></d:privilege>
        <d:privilege><d:write/></d:privilege>
        <d:privilege><d:bind/></d:privilege>
        <d:privilege><d:unbind/></d:privilege>
      </d:current-user-privilege-set></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/calendars/kristian/juleliste_shared_by_martine/</d:href>
    <d:propstat>
      <d:prop><d:current-user-privilege-set>
        <d:privilege><d:read/></d:privilege>
        <d:privilege><d:read-acl/></d:privilege>
        <d:privilege><d:read-current-user-privilege-set/></d:privilege>
      </d:current-user-privilege-set></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status>
    </d:propstat>
  </d:response>
  <d:response>
    <d:href>/remote.php/dav/calendars/kristian/unknown/</d:href>
    <d:propstat>
      <d:prop><d:current-user-privilege-set/></d:prop>
      <d:status>HTTP/1.1 404 Not Found</d:status>
    </d:propstat>
  </d:response>
</d:multistatus>"#;

    #[test]
    fn a_read_only_share_has_no_write_privilege() {
        let parsed = parse_privileges(READ_ONLY_SHARE);
        let get = |suffix: &str| {
            parsed
                .iter()
                .find(|(href, _)| href.ends_with(suffix))
                .map(|(_, writable)| *writable)
        };
        assert_eq!(get("/tasks/"), Some(Some(true)));
        assert_eq!(get("/kristian/"), Some(Some(true)));
        assert_eq!(get("/juleliste_shared_by_martine/"), Some(Some(false)));
        // A 404 propstat says nothing, so the calendar stays "unknown".
        assert_eq!(get("/unknown/"), Some(None));
    }

    #[test]
    fn privilege_parsing_ignores_other_namespaces_and_bad_xml() {
        let other = r#"<d:multistatus xmlns:d="DAV:" xmlns:x="urn:x">
          <d:response><d:href>/a/</d:href><d:propstat><d:prop>
            <d:current-user-privilege-set>
              <d:privilege><x:write/></d:privilege>
            </d:current-user-privilege-set></d:prop>
            <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
        </d:multistatus>"#;
        assert_eq!(
            parse_privileges(other),
            vec![("/a/".to_string(), Some(false))]
        );
        assert!(parse_privileges("not xml").is_empty());
        assert!(parse_privileges("").is_empty());
    }

    #[test]
    fn rejected_writes_are_403_404_and_405() {
        for status in [403, 404, 405] {
            assert!(write_refused(status), "{status}");
        }
        for status in [200, 201, 401, 409, 412, 500, 503] {
            assert!(!write_refused(status), "{status}");
        }
    }

    #[test]
    fn redact_removes_the_password() {
        assert_eq!(
            redact("basic ada:s3cret failed", "s3cret"),
            "basic ada:•••• failed"
        );
        assert_eq!(redact("ok", ""), "ok");
    }
}
