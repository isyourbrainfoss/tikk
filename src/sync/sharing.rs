// SPDX-License-Identifier: GPL-3.0-or-later
//! Calendar sharing on Nextcloud: the request and response XML, and the OCS
//! sharee search. Pure functions, tested without a network.
//!
//! The wire format is Nextcloud's own (apps/dav, `OCA\DAV\DAV\Sharing`), not
//! the CalendarServer draft it descends from. Everything is in the ownCloud
//! namespace `http://owncloud.org/ns`:
//!
//! ```xml
//! POST /remote.php/dav/calendars/ada/tasks/   Content-Type: application/xml
//! <o:share xmlns:d="DAV:" xmlns:o="http://owncloud.org/ns">
//!   <o:set><d:href>principal:principals/users/bob</d:href><o:read-write/></o:set>
//!   <o:remove><d:href>principal:principals/users/cy</d:href></o:remove>
//! </o:share>
//! ```
//!
//! `<o:read-write/>` present means write access. Absent means read-only. The
//! current shares come back in the `o:invite` property of the calendar.

use libdav::names;

pub const NS_OC: &str = "http://owncloud.org/ns";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    ReadWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrincipalKind {
    User,
    Group,
    /// A Nextcloud Team. Shown and removable, not searchable.
    Circle,
}

/// One entry of the `invite` property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sharee {
    /// The `principal:` href exactly as the server wrote it. It goes back in
    /// a `remove` unchanged.
    pub href: String,
    pub name: String,
    pub kind: PrincipalKind,
    pub access: Access,
}

/// What a PROPFIND for the sharing properties said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invite {
    /// `false` when the server does not know the `invite` property (not
    /// Nextcloud, or sharing is off).
    pub supported: bool,
    pub sharees: Vec<Sharee>,
}

/// A person or group found by the sharee search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: PrincipalKind,
    pub id: String,
    pub label: String,
}

impl Candidate {
    pub fn href(&self) -> String {
        principal_href(self.kind, &self.id)
    }
}

/// `principal:principals/users/<id>`. The id is percent-encoded, the server
/// decodes it.
pub fn principal_href(kind: PrincipalKind, id: &str) -> String {
    let group = match kind {
        PrincipalKind::User => "users",
        PrincipalKind::Group => "groups",
        PrincipalKind::Circle => "circles",
    };
    format!("principal:principals/{group}/{}", encode(id))
}

/// The body of the share POST.
pub fn share_request(set: &[(String, Access)], remove: &[String]) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <o:share xmlns:d=\"DAV:\" xmlns:o=\"http://owncloud.org/ns\">",
    );
    for (href, access) in set {
        out.push_str("<o:set><d:href>");
        out.push_str(&escape(href));
        out.push_str("</d:href>");
        if *access == Access::ReadWrite {
            out.push_str("<o:read-write/>");
        }
        out.push_str("</o:set>");
    }
    for href in remove {
        out.push_str("<o:remove><d:href>");
        out.push_str(&escape(href));
        out.push_str("</d:href></o:remove>");
    }
    out.push_str("</o:share>");
    out
}

fn is(node: &roxmltree::Node<'_, '_>, ns: &str, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name && node.tag_name().namespace() == Some(ns)
}

fn ok_status(propstat: &roxmltree::Node<'_, '_>) -> bool {
    propstat
        .children()
        .find(|node| is(node, names::DAV, "status"))
        .and_then(|node| node.text())
        .is_none_or(|status| status.contains(" 200"))
}

/// The `invite` property of the first response in a PROPFIND answer.
pub fn parse_invite(xml: &str) -> Result<Invite, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|err| err.to_string())?;
    let mut found = None;
    for propstat in doc
        .descendants()
        .filter(|node| is(node, names::DAV, "propstat"))
    {
        let Some(invite) = propstat
            .descendants()
            .find(|node| is(node, NS_OC, "invite"))
        else {
            continue;
        };
        if !ok_status(&propstat) {
            continue;
        }
        let mut sharees = Vec::new();
        for user in invite.children().filter(|node| is(node, NS_OC, "user")) {
            let Some(href) = user
                .children()
                .find(|node| is(node, names::DAV, "href"))
                .and_then(|node| node.text())
                .map(|text| text.trim().to_string())
            else {
                continue;
            };
            let access = user
                .children()
                .find(|node| is(node, NS_OC, "access"))
                .map(|access| {
                    if access.children().any(|node| is(&node, NS_OC, "read-write")) {
                        Access::ReadWrite
                    } else {
                        Access::Read
                    }
                })
                .unwrap_or(Access::Read);
            let kind = kind_of(&href);
            let common = user
                .children()
                .find(|node| is(node, NS_OC, "common-name"))
                .and_then(|node| node.text())
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty());
            let name = common.unwrap_or_else(|| id_of(&href));
            sharees.push(Sharee {
                href,
                name,
                kind,
                access,
            });
        }
        found = Some(sharees);
    }
    Ok(match found {
        Some(sharees) => Invite {
            supported: true,
            sharees,
        },
        None => Invite {
            supported: false,
            sharees: Vec::new(),
        },
    })
}

fn kind_of(href: &str) -> PrincipalKind {
    if href.contains("principals/groups/") {
        PrincipalKind::Group
    } else if href.contains("principals/circles/") {
        PrincipalKind::Circle
    } else {
        PrincipalKind::User
    }
}

/// The last path segment of a principal href, decoded.
fn id_of(href: &str) -> String {
    let last = href.trim_end_matches('/').rsplit('/').next().unwrap_or("");
    decode(last)
}

/// `DAV:owner` for every response, with the href inside it.
pub fn parse_owners(xml: &str) -> Vec<(String, Option<String>)> {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for response in doc
        .descendants()
        .filter(|node| is(node, names::DAV, "response"))
    {
        let Some(href) = response
            .children()
            .find(|node| is(node, names::DAV, "href"))
            .and_then(|node| node.text())
        else {
            continue;
        };
        let owner = response
            .children()
            .filter(|node| is(node, names::DAV, "propstat"))
            .filter(ok_status)
            .flat_map(|propstat| propstat.descendants().collect::<Vec<_>>())
            .find(|node| is(node, names::DAV, "owner"))
            .and_then(|owner| {
                owner
                    .children()
                    .find(|node| is(node, names::DAV, "href"))
                    .and_then(|node| node.text())
            })
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty());
        out.push((href.trim().to_string(), owner));
    }
    out
}

/// The part of a DAV path before `remote.php`, where the OCS API lives next
/// to it. `None` when the path is not a Nextcloud one.
pub fn nextcloud_root(path: &str) -> Option<String> {
    let at = path.find("/remote.php/")?;
    Some(path[..at].to_string())
}

/// Path and query of the sharee search. Users and groups only. `[]` in the
/// parameter name is percent-encoded so every HTTP stack accepts the URL.
pub fn sharee_search_path(root: &str, search: &str) -> String {
    format!(
        "{root}/ocs/v2.php/apps/files_sharing/api/v1/sharees?itemType=calendar&perPage=20\
         &shareType%5B%5D=0&shareType%5B%5D=1&search={}",
        encode(search)
    )
}

/// People and groups from an OCS sharees answer (XML). Exact matches come
/// first. Teams and e-mail results are ignored.
pub fn parse_sharee_search(xml: &str) -> Result<Vec<Candidate>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|err| err.to_string())?;
    let plain = |node: &roxmltree::Node<'_, '_>, name: &str| {
        node.is_element() && node.tag_name().name() == name
    };
    let code = doc
        .descendants()
        .find(|node| plain(node, "statuscode"))
        .and_then(|node| node.text())
        .and_then(|text| text.trim().parse::<u16>().ok());
    if let Some(code) = code
        && code != 200
        && code != 100
    {
        return Err(format!("the sharee search answered {code}"));
    }
    let Some(data) = doc.descendants().find(|node| plain(node, "data")) else {
        return Err("the sharee search had no data".to_string());
    };
    let mut out: Vec<Candidate> = Vec::new();
    let mut push = |group: roxmltree::Node<'_, '_>, kind: PrincipalKind| {
        for element in group.children().filter(|node| plain(node, "element")) {
            let label = element
                .children()
                .find(|node| plain(node, "label"))
                .and_then(|node| node.text())
                .unwrap_or("")
                .trim()
                .to_string();
            let Some(id) = element
                .descendants()
                .find(|node| plain(node, "shareWith"))
                .and_then(|node| node.text())
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
            else {
                continue;
            };
            if out.iter().any(|known| known.kind == kind && known.id == id) {
                continue;
            }
            out.push(Candidate {
                kind,
                label: if label.is_empty() { id.clone() } else { label },
                id,
            });
        }
    };
    let exact = data.children().find(|node| plain(node, "exact"));
    for scope in exact.into_iter().chain(std::iter::once(data)) {
        for child in scope.children().filter(|node| node.is_element()) {
            match child.tag_name().name() {
                "users" => push(child, PrincipalKind::User),
                "groups" => push(child, PrincipalKind::Group),
                _ => {}
            }
        }
    }
    Ok(out)
}

/// Two principal hrefs that differ only in percent-encoding or a trailing
/// slash name the same person or group.
pub fn same_principal(a: &str, b: &str) -> bool {
    decode(a).trim_end_matches('/') == decode(b).trim_end_matches('/')
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Percent-encode everything except unreserved characters.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Some(value) = std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(value);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_request_marks_write_access_and_leaves_read_bare() {
        let body = share_request(
            &[
                ("principal:principals/users/bob".into(), Access::Read),
                ("principal:principals/groups/team".into(), Access::ReadWrite),
            ],
            &["principal:principals/users/cy".into()],
        );
        let doc = roxmltree::Document::parse(&body).unwrap();
        let sets: Vec<_> = doc
            .descendants()
            .filter(|node| is(node, NS_OC, "set"))
            .collect();
        assert_eq!(sets.len(), 2);
        let rw =
            |set: &roxmltree::Node<'_, '_>| set.children().any(|n| is(&n, NS_OC, "read-write"));
        assert!(!rw(&sets[0]));
        assert!(rw(&sets[1]));
        let removed: Vec<_> = doc
            .descendants()
            .filter(|node| is(node, NS_OC, "remove"))
            .filter_map(|node| node.descendants().find(|n| is(n, names::DAV, "href")))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(removed, ["principal:principals/users/cy"]);
        assert!(doc.root_element().has_tag_name((NS_OC, "share")));
    }

    #[test]
    fn share_request_escapes_the_href() {
        let body = share_request(&[("principal:x&<y>".into(), Access::Read)], &[]);
        assert!(body.contains("x&amp;&lt;y&gt;"));
        assert!(roxmltree::Document::parse(&body).is_ok());
    }

    #[test]
    fn principals_compare_by_their_decoded_href() {
        assert!(same_principal(
            "principal:principals/groups/fam%20ily",
            "principal:principals/groups/fam ily/"
        ));
        assert!(!same_principal(
            "principal:principals/users/bob",
            "principal:principals/groups/bob"
        ));
    }

    #[test]
    fn principal_hrefs_encode_the_id() {
        assert_eq!(
            principal_href(PrincipalKind::User, "bob"),
            "principal:principals/users/bob"
        );
        assert_eq!(
            principal_href(PrincipalKind::Group, "Team Ålesund"),
            "principal:principals/groups/Team%20%C3%85lesund"
        );
    }

    const INVITE: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">
 <d:response>
  <d:href>/remote.php/dav/calendars/ada/tasks/</d:href>
  <d:propstat>
   <d:prop>
    <oc:invite>
     <oc:user>
      <d:href>principal:principals/users/bob</d:href>
      <oc:common-name>Bob Berg</oc:common-name>
      <oc:invite-accepted/>
      <oc:access><oc:read/></oc:access>
     </oc:user>
     <oc:user>
      <d:href>principal:principals/groups/fam%20ily</d:href>
      <oc:invite-accepted/>
      <oc:access><oc:read-write/></oc:access>
     </oc:user>
    </oc:invite>
   </d:prop>
   <d:status>HTTP/1.1 200 OK</d:status>
  </d:propstat>
 </d:response>
</d:multistatus>"#;

    #[test]
    fn invite_lists_users_and_groups_with_their_access() {
        let invite = parse_invite(INVITE).unwrap();
        assert!(invite.supported);
        assert_eq!(invite.sharees.len(), 2);
        assert_eq!(invite.sharees[0].name, "Bob Berg");
        assert_eq!(invite.sharees[0].kind, PrincipalKind::User);
        assert_eq!(invite.sharees[0].access, Access::Read);
        assert_eq!(invite.sharees[1].kind, PrincipalKind::Group);
        assert_eq!(invite.sharees[1].access, Access::ReadWrite);
        // No common name: the decoded id stands in.
        assert_eq!(invite.sharees[1].name, "fam ily");
        // The href goes back unchanged in a remove.
        assert_eq!(
            invite.sharees[1].href,
            "principal:principals/groups/fam%20ily"
        );
    }

    #[test]
    fn an_unshared_calendar_has_an_empty_invite() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns"><d:response>
<d:href>/c/</d:href><d:propstat><d:prop><oc:invite/></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#;
        let invite = parse_invite(xml).unwrap();
        assert!(invite.supported);
        assert!(invite.sharees.is_empty());
    }

    #[test]
    fn a_server_that_does_not_know_invite_is_not_a_sharing_server() {
        let xml = r#"<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns"><d:response>
<d:href>/c/</d:href><d:propstat><d:prop><oc:invite/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response></d:multistatus>"#;
        let invite = parse_invite(xml).unwrap();
        assert!(!invite.supported);
        assert!(parse_invite("not xml").is_err());
    }

    #[test]
    fn owners_come_from_dav_owner() {
        let xml = r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/remote.php/dav/calendars/bob/tikk-ro_shared_by_ada/</d:href>
<d:propstat><d:prop><d:owner><d:href>/remote.php/dav/principals/users/ada/</d:href></d:owner></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
<d:response><d:href>/remote.php/dav/calendars/bob/inbox/</d:href>
<d:propstat><d:prop><d:owner/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response></d:multistatus>"#;
        let owners = parse_owners(xml);
        assert_eq!(
            owners[0].1.as_deref(),
            Some("/remote.php/dav/principals/users/ada/")
        );
        assert_eq!(owners[1].1, None);
    }

    #[test]
    fn the_ocs_root_is_the_path_before_remote_php() {
        assert_eq!(
            nextcloud_root("/remote.php/dav/calendars/ada/"),
            Some(String::new())
        );
        assert_eq!(
            nextcloud_root("/nextcloud/remote.php/dav/calendars/ada/"),
            Some("/nextcloud".to_string())
        );
        assert_eq!(nextcloud_root("/radicale/ada/"), None);
    }

    #[test]
    fn the_search_url_asks_for_users_and_groups() {
        let path = sharee_search_path("/nc", "Å b");
        assert!(path.starts_with("/nc/ocs/v2.php/apps/files_sharing/api/v1/sharees?"));
        assert!(path.contains("itemType=calendar"));
        assert!(path.contains("shareType%5B%5D=0&shareType%5B%5D=1"));
        assert!(path.ends_with("search=%C3%85%20b"));
        assert!(path.parse::<http::uri::PathAndQuery>().is_ok());
    }

    const SHAREES: &str = r#"<?xml version="1.0"?>
<ocs><meta><status>ok</status><statuscode>200</statuscode><message>OK</message></meta>
<data>
 <exact><users><element><label>Bob</label><value><shareType>0</shareType><shareWith>bob</shareWith></value></element></users><groups/></exact>
 <users>
  <element><label>Bob</label><value><shareType>0</shareType><shareWith>bob</shareWith></value></element>
  <element><label>Bobby Tables</label><value><shareType>0</shareType><shareWith>bobby</shareWith></value></element>
 </users>
 <groups><element><label>Bobs</label><value><shareType>1</shareType><shareWith>bobs</shareWith></value></element></groups>
 <lookup/>
</data></ocs>"#;

    #[test]
    fn sharee_search_dedupes_and_keeps_exact_first() {
        let found = parse_sharee_search(SHAREES).unwrap();
        let ids: Vec<_> = found.iter().map(|c| (c.kind, c.id.as_str())).collect();
        assert_eq!(
            ids,
            [
                (PrincipalKind::User, "bob"),
                (PrincipalKind::User, "bobby"),
                (PrincipalKind::Group, "bobs"),
            ]
        );
        assert_eq!(found[1].label, "Bobby Tables");
        assert_eq!(found[2].href(), "principal:principals/groups/bobs");
    }

    #[test]
    fn sharee_search_reports_an_ocs_error() {
        let xml =
            "<ocs><meta><status>failure</status><statuscode>997</statuscode></meta><data/></ocs>";
        assert!(parse_sharee_search(xml).unwrap_err().contains("997"));
        assert!(parse_sharee_search("<html/>").is_err());
    }
}
