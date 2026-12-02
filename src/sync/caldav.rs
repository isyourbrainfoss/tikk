// SPDX-License-Identifier: GPL-3.0-or-later
//! CalDAV session on top of libdav. Passwords are an `AddAuthorization`
//! header only. They are never written to disk and are stripped from errors.

use http::Uri;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use libdav::PropertyName;
use libdav::caldav::{
    CalDavClient, CalendarComponent, CreateCalendar, FindCalendarHomeSet, FindCalendars,
    GetCalendarResources, GetSupportedComponents,
};
use libdav::dav::{
    Delete, GetEtag, GetProperty, ListResources, PutResource, SyncCollection, WebDavClient,
    WebDavError, mime_types,
};
use libdav::names;
use tower_http::auth::AddAuthorization;

use super::plan::sync_token_rejected;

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
        let principal = self
            .client
            .find_current_user_principal()
            .await
            .map_err(|err| self.fail(err.to_string(), None, false))?;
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
            .unwrap_or(principal_path);
        let found = self
            .client
            .request(FindCalendars::new(&home))
            .await
            .map_err(|err| self.classify(false, err))?;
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
            calendars.push(RemoteCalendar {
                href: calendar.href,
                name,
                color,
            });
        }
        Ok((home, calendars))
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

    #[test]
    fn redact_removes_the_password() {
        assert_eq!(
            redact("basic ada:s3cret failed", "s3cret"),
            "basic ada:•••• failed"
        );
        assert_eq!(redact("ok", ""), "ok");
    }
}
