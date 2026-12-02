// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-property three-way merge of a VTODO.
//!
//! A property (or the whole set of nested components) that changed on only one
//! side keeps that side. When both sides changed it, the VTODO with the later
//! LAST-MODIFIED wins that property. A missing LAST-MODIFIED is older than any
//! present stamp. If both are missing, the local side wins.
//!
//! Nested components (VALARM and anything else inside the VTODO) are one opaque
//! blob. A conflict replaces the whole blob; it does not merge inside a VALARM.

use std::collections::BTreeSet;

use crate::ics::{self, Comp};

const COMPONENTS: &str = "__components__";

pub fn merge(base: &str, local: &str, remote: &str) -> String {
    let Ok(base_tree) = ics::parse_tree(base) else {
        return local.to_string();
    };
    let Ok(local_tree) = ics::parse_tree(local) else {
        return local.to_string();
    };
    let Ok(remote_tree) = ics::parse_tree(remote) else {
        return local.to_string();
    };
    let (Some(base_todo), Some(local_todo), Some(remote_todo)) = (
        ics::top_vtodos(&base_tree).into_iter().next(),
        ics::top_vtodos(&local_tree).into_iter().next(),
        ics::top_vtodos(&remote_tree).into_iter().next(),
    ) else {
        return local.to_string();
    };

    let remote_newer = remote_is_newer(last_modified(local_todo), last_modified(remote_todo));
    let mut names = BTreeSet::new();
    for todo in [base_todo, local_todo, remote_todo] {
        for prop in &todo.props {
            names.insert(prop.name.clone());
        }
    }
    names.insert(COMPONENTS.to_string());

    let nl = ics::newline(local);
    let mut inserts = String::new();
    let mut edits: Vec<(usize, usize)> = Vec::new();
    for name in names {
        let base_key = group_key(base, base_todo, &name);
        let local_key = group_key(local, local_todo, &name);
        let remote_key = group_key(remote, remote_todo, &name);
        if !take_remote(&base_key, &local_key, &remote_key, remote_newer) {
            continue;
        }
        if name == COMPONENTS {
            for child in &local_todo.children {
                edits.push((child.start, child.end));
            }
            inserts.push_str(&raw_children(remote, remote_todo, nl));
        } else {
            for prop in local_todo.props.iter().filter(|prop| prop.name == name) {
                edits.push((prop.start, prop.end));
            }
            inserts.push_str(&raw_props(remote, remote_todo, &name, nl));
        }
    }
    if edits.is_empty() && inserts.is_empty() {
        return local.to_string();
    }
    let mut parts = edits;
    parts.push((local_todo.end_line_start, local_todo.end_line_start));
    parts.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut out = local.to_string();
    for (start, end) in parts {
        if start == local_todo.end_line_start && end == local_todo.end_line_start {
            out.replace_range(start..end, &inserts);
        } else {
            out.replace_range(start..end, "");
        }
    }
    out
}

fn take_remote(base_key: &str, local_key: &str, remote_key: &str, remote_newer: bool) -> bool {
    if local_key == remote_key {
        return false;
    }
    match (local_key != base_key, remote_key != base_key) {
        (true, false) => false,
        (false, true) => true,
        (true, true) => remote_newer,
        (false, false) => false,
    }
}

fn remote_is_newer(local_lm: Option<i64>, remote_lm: Option<i64>) -> bool {
    match (local_lm, remote_lm) {
        (Some(local), Some(remote)) => remote > local,
        (None, Some(_)) => true,
        _ => false,
    }
}

fn last_modified(todo: &Comp) -> Option<i64> {
    todo.props
        .iter()
        .find(|prop| prop.name == "LAST-MODIFIED")
        .and_then(|prop| ics::parse_stamp(&prop.value))
}

fn group_key(raw: &str, todo: &Comp, name: &str) -> String {
    if name == COMPONENTS {
        return normalize_newlines(&raw_children_raw(raw, todo));
    }
    todo.props
        .iter()
        .filter(|prop| prop.name == name)
        .map(|prop| {
            let mut params = prop.params.clone();
            params.sort();
            format!("{params:?}|{}", prop.value)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn raw_children_raw(raw: &str, todo: &Comp) -> String {
    let mut out = String::new();
    for child in &todo.children {
        out.push_str(&raw[child.start..child.end]);
    }
    out
}

fn raw_children(raw: &str, todo: &Comp, nl: &str) -> String {
    normalize_to(&raw_children_raw(raw, todo), nl)
}

fn raw_props(raw: &str, todo: &Comp, name: &str, nl: &str) -> String {
    let mut out = String::new();
    for prop in todo.props.iter().filter(|prop| prop.name == name) {
        out.push_str(&raw[prop.start..prop.end]);
    }
    normalize_to(&out, nl)
}

fn normalize_newlines(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

fn normalize_to(value: &str, nl: &str) -> String {
    let lf = normalize_newlines(value);
    if nl == "\n" { lf } else { lf.replace('\n', nl) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cal(summary: &str, lm: &str, extra: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//Test//EN\nBEGIN:VTODO\nUID:1@tikk\nDTSTAMP:{lm}\nLAST-MODIFIED:{lm}\nSUMMARY:{summary}\n{extra}END:VTODO\nEND:VCALENDAR\n"
        )
    }

    #[test]
    fn one_side_keeps_that_side() {
        let base = cal("A", "20260101T000000Z", "X-FOO:base\n");
        let local = cal("B", "20260201T000000Z", "X-FOO:base\n");
        let remote = cal("A", "20260101T000000Z", "X-FOO:remote\n");
        let merged = merge(&base, &local, &remote);
        let fields = crate::ics::first_todo(&merged).unwrap();
        assert_eq!(fields.summary, "B");
        assert!(merged.contains("X-FOO:remote"));
        assert!(merged.contains("PRODID:-//Test//EN"));
    }

    #[test]
    fn unchanged_local_is_byte_for_byte() {
        let base = cal("A", "20260101T000000Z", "X-FOO:base\n");
        let local = cal(
            "B",
            "20260201T000000Z",
            "X-FOO:base\nBEGIN:VALARM\nACTION:DISPLAY\nDESCRIPTION:ping\nEND:VALARM\n",
        );
        let merged = merge(&base, &local, &base);
        assert_eq!(merged, local);
    }

    #[test]
    fn both_sides_follow_last_modified_per_property() {
        let base = cal("A", "20260101T000000Z", "X-FOO:base\n");
        let local = cal("B", "20260102T000000Z", "X-FOO:local\n");
        let remote = cal("C", "20260301T000000Z", "X-FOO:remote\n");
        let merged = merge(&base, &local, &remote);
        let fields = crate::ics::first_todo(&merged).unwrap();
        assert_eq!(fields.summary, "C");
        assert!(merged.contains("X-FOO:remote"));
        assert_eq!(
            fields.raw_last_modified.as_deref(),
            Some("20260301T000000Z")
        );

        let local_newer = cal("B", "20260401T000000Z", "X-FOO:local\n");
        let remote_older = cal("C", "20260301T000000Z", "X-FOO:remote\n");
        let merged = merge(&base, &local_newer, &remote_older);
        assert_eq!(crate::ics::first_todo(&merged).unwrap().summary, "B");
        assert!(merged.contains("X-FOO:local"));
    }

    #[test]
    fn missing_last_modified_loses_to_a_present_stamp() {
        let base =
            "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:1@tikk\nSUMMARY:A\nEND:VTODO\nEND:VCALENDAR\n";
        let local =
            "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:1@tikk\nSUMMARY:B\nEND:VTODO\nEND:VCALENDAR\n";
        let remote = cal("C", "20260301T000000Z", "");
        let merged = merge(base, local, &remote);
        assert_eq!(crate::ics::first_todo(&merged).unwrap().summary, "C");

        let both_missing_remote =
            "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:1@tikk\nSUMMARY:C\nEND:VTODO\nEND:VCALENDAR\n";
        let merged = merge(base, local, both_missing_remote);
        assert_eq!(crate::ics::first_todo(&merged).unwrap().summary, "B");
    }

    #[test]
    fn component_blob_is_opaque_and_one_side_keeps_bytes() {
        let alarm =
            "BEGIN:VALARM\nACTION:DISPLAY\nRELATED-TO:inside-alarm\nDESCRIPTION:ping\nEND:VALARM\n";
        let base = cal("A", "20260101T000000Z", alarm);
        let local = cal("B", "20260201T000000Z", alarm);
        let remote_alarm = "BEGIN:VALARM\nACTION:DISPLAY\nDESCRIPTION:other\nEND:VALARM\n";
        let remote = cal("A", "20260101T000000Z", remote_alarm);
        let merged = merge(&base, &local, &remote);
        assert_eq!(crate::ics::first_todo(&merged).unwrap().summary, "B");
        assert!(merged.contains("DESCRIPTION:other"));
        assert!(!merged.contains("DESCRIPTION:ping"));

        let remote_same = cal("C", "20260301T000000Z", alarm);
        let merged = merge(&base, &local, &remote_same);
        assert_eq!(crate::ics::first_todo(&merged).unwrap().summary, "C");
        let start = merged.find("BEGIN:VALARM").unwrap();
        let end = merged.find("END:VALARM").unwrap() + "END:VALARM".len();
        assert_eq!(&merged[start..end], alarm.trim_end());
    }
}
