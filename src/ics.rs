// SPDX-License-Identifier: GPL-3.0-or-later
//! iCalendar VTODO reader and patcher.
//!
//! Existing resources are edited by replacing property spans in the original
//! text. Reading, sorting, and displaying never rewrite the resource, so
//! LAST-MODIFIED, DTSTAMP, and CREATED stay as the server wrote them.
//! Unknown properties, `X-` properties, and nested components such as VALARM
//! are left byte-for-byte alone.
//!
//! The `icalendar` crate builds brand-new tasks. It is not used to round-trip
//! a resource we already have: its writer would reorder properties and drop
//! the bytes we are required to keep.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug)]
pub struct IcsError {
    message: String,
}

impl IcsError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for IcsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for IcsError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoFields {
    pub uid: String,
    pub summary: String,
    pub status: String,
    pub completed: bool,
    pub percent: Option<u8>,
    pub parent_uid: Option<String>,
    pub sort_order: Option<i64>,
    pub created_unix: Option<i64>,
    pub last_modified_unix: Option<i64>,
    pub dtstamp_unix: Option<i64>,
    pub due: Option<String>,
    pub due_is_date: bool,
    /// Every `CATEGORIES` value, split on commas. Nextcloud Tasks shows these
    /// as tags.
    pub categories: Vec<String>,
    pub raw_created: Option<String>,
    pub raw_last_modified: Option<String>,
    pub raw_dtstamp: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Prop {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug)]
pub(crate) struct Comp {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub end_line_start: usize,
    pub props: Vec<Prop>,
    pub children: Vec<Comp>,
}

struct Line {
    text: String,
    start: usize,
    end: usize,
}

struct Edit {
    start: usize,
    end: usize,
    replacement: String,
}

pub fn stamp_now() -> String {
    stamp_from_unix(now_unix())
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn stamp_from_unix(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let sod = unix.rem_euclid(86_400) as i32;
    let (y, m, d) = civil_from_days(days);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    format!("{y:04}{m:02}{d:02}T{hh:02}{mm:02}{ss:02}Z")
}

pub fn parse_stamp(value: &str) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 8 {
        return None;
    }
    let year: i32 = value.get(0..4)?.parse().ok()?;
    let month: i32 = value.get(4..6)?.parse().ok()?;
    let day: i32 = value.get(6..8)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    if bytes.len() >= 15 && bytes.get(8) == Some(&b'T') {
        let hour: i32 = value.get(9..11)?.parse().ok()?;
        let minute: i32 = value.get(11..13)?.parse().ok()?;
        let second: i32 = value.get(13..15)?.parse().ok()?;
        if hour > 23 || minute > 59 || second > 60 {
            return None;
        }
        return Some(days * 86_400 + i64::from(hour * 3600 + minute * 60 + second));
    }
    if bytes.len() == 8 {
        return Some(days * 86_400);
    }
    None
}

/// Parse every top-level VTODO. Nested components are not tasks.
/// This does not allocate a rewritten calendar.
pub fn parse_vtodos(raw: &str) -> Result<Vec<TodoFields>, IcsError> {
    let tree = parse_tree(raw)?;
    Ok(top_vtodos(&tree).into_iter().map(fields_of).collect())
}

pub fn first_todo(raw: &str) -> Result<TodoFields, IcsError> {
    parse_vtodos(raw)?
        .into_iter()
        .next()
        .ok_or_else(|| IcsError::new("calendar has no VTODO"))
}

/// Parse and return the original text. A successful read is not a rewrite.
pub fn round_trip(raw: &str) -> Result<String, IcsError> {
    let _ = parse_tree(raw)?;
    Ok(raw.to_string())
}

/// One VCALENDAR per top-level VTODO. A single VTODO is returned unchanged.
pub fn tasks_from_resource(raw: &str) -> Result<Vec<String>, IcsError> {
    let tree = parse_tree(raw)?;
    let todos = top_vtodos(&tree);
    if todos.len() <= 1 {
        if todos.is_empty() {
            return Ok(Vec::new());
        }
        return Ok(vec![raw.to_string()]);
    }
    let nl = newline(raw);
    let preamble = calendar_preamble(raw, &tree, nl);
    let mut out = Vec::with_capacity(todos.len());
    for todo in todos {
        let mut calendar = preamble.clone();
        calendar.push_str(&raw[todo.start..todo.end]);
        calendar.push_str("END:VCALENDAR");
        calendar.push_str(nl);
        out.push(calendar);
    }
    Ok(out)
}

pub fn set_summary(raw: &str, summary: &str, now: &str) -> Result<String, IcsError> {
    let patched = set_named(raw, "SUMMARY", &[], summary)?;
    bump(&patched, now)
}

pub fn set_parent(raw: &str, parent: Option<&str>, now: &str) -> Result<String, IcsError> {
    let patched = patch_matching(
        raw,
        is_parent_related,
        parent.map(|uid| format_line("RELATED-TO", &[], uid, newline(raw))),
    )?;
    bump(&patched, now)
}

pub fn set_sort_order(raw: &str, order: i64, now: &str) -> Result<String, IcsError> {
    let patched = set_named(raw, "X-APPLE-SORT-ORDER", &[], &order.to_string())?;
    bump(&patched, now)
}

/// Replace `CATEGORIES` with one line holding `tags`, or drop it when `tags`
/// is empty. Other properties, including other `CATEGORIES` parameters on
/// unrelated components, stay as they are. A comma inside a tag would split
/// it for every other client, so it becomes a space.
pub fn set_categories(raw: &str, tags: &[String], now: &str) -> Result<String, IcsError> {
    let mut clean: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.replace([',', '\n', '\r'], " ");
        let tag = tag.trim();
        if !tag.is_empty() && !clean.iter().any(|seen| seen.eq_ignore_ascii_case(tag)) {
            clean.push(tag.to_string());
        }
    }
    let patched = if clean.is_empty() {
        remove_named(raw, "CATEGORIES")?
    } else {
        let value: Vec<String> = clean.iter().map(|tag| escape_text(tag)).collect();
        let line = fold_line(&format!("CATEGORIES:{}", value.join(",")), newline(raw));
        patch_matching(raw, |prop| prop.name == "CATEGORIES", Some(line))?
    };
    bump(&patched, now)
}

pub fn set_due_date(raw: &str, yyyymmdd: &str, now: &str) -> Result<String, IcsError> {
    if yyyymmdd.len() != 8 || !yyyymmdd.bytes().all(|b| b.is_ascii_digit()) {
        return Err(IcsError::new("all-day DUE must be YYYYMMDD"));
    }
    let patched = set_named(raw, "DUE", &[("VALUE", "DATE")], yyyymmdd)?;
    bump(&patched, now)
}

/// What completing a task did. A simple repeat moves the dates and stays open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub raw: String,
    pub advanced: bool,
    pub unsupported_repeat: bool,
    pub next_label: Option<String>,
}

pub fn complete(raw: &str, now: &str) -> Result<String, IcsError> {
    Ok(finish(raw, now)?.raw)
}

/// Close the task, or move a supported repeat to its next occurrence.
///
/// Supported rules are `FREQ=DAILY`, `WEEKLY`, `MONTHLY`, and `YEARLY`, with
/// `INTERVAL`, `UNTIL`, `COUNT`, and `BYDAY` (weekday names only, no ordinals).
/// `WKST` must be absent or `MO`. Anything else is completed once and flagged
/// `unsupported_repeat`, so the row can say the repeat was not moved.
pub fn finish(raw: &str, now: &str) -> Result<Completion, IcsError> {
    match advance_recurrence(raw, now)? {
        Advance::Moved { raw, label } => Ok(Completion {
            raw,
            advanced: true,
            unsupported_repeat: false,
            next_label: Some(label),
        }),
        Advance::None | Advance::Ended => Ok(Completion {
            raw: close_task(raw, now)?,
            advanced: false,
            unsupported_repeat: false,
            next_label: None,
        }),
        Advance::Unsupported => Ok(Completion {
            raw: close_task(raw, now)?,
            advanced: false,
            unsupported_repeat: true,
            next_label: None,
        }),
    }
}

fn close_task(raw: &str, now: &str) -> Result<String, IcsError> {
    let patched = set_named(raw, "STATUS", &[], "COMPLETED")?;
    let patched = set_named(&patched, "COMPLETED", &[], now)?;
    let patched = set_named(&patched, "PERCENT-COMPLETE", &[], "100")?;
    bump(&patched, now)
}

pub fn uncomplete(raw: &str, now: &str) -> Result<String, IcsError> {
    let patched = remove_named(raw, "COMPLETED")?;
    let patched = set_named(&patched, "STATUS", &[], "NEEDS-ACTION")?;
    let patched = set_named(&patched, "PERCENT-COMPLETE", &[], "0")?;
    bump(&patched, now)
}

/// Build a new task with the `icalendar` crate, then return its text.
/// Later edits go through the patcher, not back through this builder.
pub fn new_todo(uid: &str, summary: &str, now: &str) -> String {
    use icalendar::{Calendar, Component, Property, TodoStatus};
    let mut todo = icalendar::Todo::new();
    todo.uid(uid)
        .summary(summary)
        .status(TodoStatus::NeedsAction)
        .percent_complete(0)
        .add_property("DTSTAMP", now)
        .add_property("CREATED", now)
        .add_property("LAST-MODIFIED", now);
    let todo = todo.done();
    // `Calendar::new` fills a stock PRODID. Start empty and set ours.
    let mut calendar = Calendar::empty();
    calendar
        .append_property(Property::new("VERSION", "2.0"))
        .append_property(Property::new("PRODID", "-//isyourbrainfoss//Tikk//EN"));
    calendar.push(todo);
    fold_calendar(&calendar.to_string())
}

pub(crate) fn parse_tree(raw: &str) -> Result<Vec<Comp>, IcsError> {
    let lines = logical_lines(raw)?;
    let mut index = 0;
    let mut comps = Vec::new();
    while index < lines.len() {
        if lines[index].text.is_empty() {
            index += 1;
            continue;
        }
        if !lines[index].text.to_ascii_uppercase().starts_with("BEGIN:") {
            return Err(IcsError::new(format!(
                "expected BEGIN, found {}",
                lines[index].text
            )));
        }
        comps.push(parse_comp(&lines, &mut index)?);
    }
    Ok(comps)
}

pub(crate) fn top_vtodos(comps: &[Comp]) -> Vec<&Comp> {
    let mut out = Vec::new();
    for comp in comps {
        if comp.name.eq_ignore_ascii_case("VCALENDAR") {
            for child in &comp.children {
                if child.name.eq_ignore_ascii_case("VTODO") {
                    out.push(child);
                }
            }
        } else if comp.name.eq_ignore_ascii_case("VTODO") {
            out.push(comp);
        }
    }
    out
}

pub(crate) fn newline(raw: &str) -> &'static str {
    if raw.contains("\r\n") { "\r\n" } else { "\n" }
}

fn fields_of(comp: &Comp) -> TodoFields {
    let uid = prop_value(comp, "UID").unwrap_or("").to_string();
    let summary = prop_value(comp, "SUMMARY").unwrap_or("").to_string();
    let status = prop_value(comp, "STATUS").unwrap_or("").to_string();
    let raw_completed = prop_value(comp, "COMPLETED").map(str::to_string);
    let completed = is_closed_status(&status) || raw_completed.is_some();
    let percent = prop_value(comp, "PERCENT-COMPLETE").and_then(|v| v.parse().ok());
    let parent_uid = comp
        .props
        .iter()
        .find(|prop| is_parent_related(prop))
        .map(|prop| prop.value.clone())
        .filter(|value| !value.is_empty());
    let sort_order = prop_value(comp, "X-APPLE-SORT-ORDER").and_then(|v| v.parse().ok());
    let raw_created = prop_value(comp, "CREATED").map(str::to_string);
    let raw_last_modified = prop_value(comp, "LAST-MODIFIED").map(str::to_string);
    let raw_dtstamp = prop_value(comp, "DTSTAMP").map(str::to_string);
    let due_prop = comp.props.iter().find(|prop| prop.name == "DUE");
    let due_is_date = due_prop.is_some_and(|prop| {
        prop.params.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("VALUE") && value.eq_ignore_ascii_case("DATE")
        })
    });
    TodoFields {
        uid,
        summary,
        status,
        completed,
        percent,
        parent_uid,
        sort_order,
        created_unix: raw_created.as_deref().and_then(parse_stamp),
        last_modified_unix: raw_last_modified.as_deref().and_then(parse_stamp),
        dtstamp_unix: raw_dtstamp.as_deref().and_then(parse_stamp),
        due: due_prop.map(|prop| prop.value.clone()),
        due_is_date,
        categories: categories_of(comp),
        raw_created,
        raw_last_modified,
        raw_dtstamp,
    }
}

fn categories_of(comp: &Comp) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for prop in comp.props.iter().filter(|prop| prop.name == "CATEGORIES") {
        for tag in prop.value.split(',') {
            let tag = tag.trim();
            if !tag.is_empty() && !out.iter().any(|seen| seen.eq_ignore_ascii_case(tag)) {
                out.push(tag.to_string());
            }
        }
    }
    out
}

/// `COMPLETED` and `CANCELLED` are both closed. A cancelled task is not an
/// open item sitting in the list.
pub fn is_closed_status(status: &str) -> bool {
    status.eq_ignore_ascii_case("COMPLETED") || status.eq_ignore_ascii_case("CANCELLED")
}

fn prop_value<'a>(comp: &'a Comp, name: &str) -> Option<&'a str> {
    comp.props
        .iter()
        .find(|prop| prop.name == name)
        .map(|prop| prop.value.as_str())
}

fn is_parent_related(prop: &Prop) -> bool {
    if prop.name != "RELATED-TO" {
        return false;
    }
    match prop
        .params
        .iter()
        .find(|(key, _)| key == "RELTYPE")
        .map(|(_, value)| value.as_str())
    {
        None => true,
        Some(value) => value.eq_ignore_ascii_case("PARENT"),
    }
}

fn bump(raw: &str, now: &str) -> Result<String, IcsError> {
    let patched = set_named(raw, "LAST-MODIFIED", &[], now)?;
    let patched = set_named(&patched, "DTSTAMP", &[], now)?;
    let tree = parse_tree(&patched)?;
    let Some(todo) = top_vtodos(&tree).into_iter().next() else {
        return Ok(patched);
    };
    let Some(sequence) = prop_value(todo, "SEQUENCE") else {
        return Ok(patched);
    };
    let next = sequence.parse::<u32>().unwrap_or(0).saturating_add(1);
    set_named(&patched, "SEQUENCE", &[], &next.to_string())
}

fn set_named(
    raw: &str,
    name: &str,
    params: &[(&str, &str)],
    value: &str,
) -> Result<String, IcsError> {
    let name = name.to_ascii_uppercase();
    let line = format_line(&name, params, value, newline(raw));
    patch_matching(raw, |prop| prop.name == name, Some(line))
}

fn remove_named(raw: &str, name: &str) -> Result<String, IcsError> {
    let name = name.to_ascii_uppercase();
    patch_matching(raw, |prop| prop.name == name, None)
}

fn patch_matching(
    raw: &str,
    pred: impl Fn(&Prop) -> bool,
    replacement: Option<String>,
) -> Result<String, IcsError> {
    let tree = parse_tree(raw)?;
    let todo = top_vtodos(&tree)
        .into_iter()
        .next()
        .ok_or_else(|| IcsError::new("calendar has no VTODO"))?;
    let matches: Vec<&Prop> = todo.props.iter().filter(|prop| pred(prop)).collect();
    let mut edits = Vec::new();
    if matches.is_empty() {
        if let Some(line) = replacement {
            edits.push(Edit {
                start: todo.end_line_start,
                end: todo.end_line_start,
                replacement: line,
            });
        }
    } else if let Some(line) = replacement {
        edits.push(Edit {
            start: matches[0].start,
            end: matches[0].end,
            replacement: line,
        });
        for extra in matches.iter().skip(1) {
            edits.push(Edit {
                start: extra.start,
                end: extra.end,
                replacement: String::new(),
            });
        }
    } else {
        for prop in matches {
            edits.push(Edit {
                start: prop.start,
                end: prop.end,
                replacement: String::new(),
            });
        }
    }
    Ok(apply_edits(raw, edits))
}

fn format_line(name: &str, params: &[(&str, &str)], value: &str, nl: &str) -> String {
    let mut line = name.to_string();
    for (key, param) in params {
        line.push(';');
        line.push_str(key);
        line.push('=');
        line.push_str(param);
    }
    line.push(':');
    line.push_str(&escape_text(value));
    fold_line(&line, nl)
}

/// RFC 5545 §3.1. A content line is at most 75 octets, not counting the break.
/// Continuation lines start with one space. Cuts stay on UTF-8 boundaries.
pub fn fold_line(content: &str, nl: &str) -> String {
    const LIMIT: usize = 75;
    let bytes = content.as_bytes();
    if bytes.len() <= LIMIT {
        return format!("{content}{nl}");
    }
    let mut out = String::new();
    let mut start = 0;
    let mut budget = LIMIT;
    while start < bytes.len() {
        let mut end = (start + budget).min(bytes.len());
        if end < bytes.len() {
            while end > start && bytes[end] & 0b1100_0000 == 0b1000_0000 {
                end -= 1;
            }
            if end == start {
                end = (start + 1).min(bytes.len());
                while end < bytes.len() && bytes[end] & 0b1100_0000 == 0b1000_0000 {
                    end += 1;
                }
            }
        }
        if start > 0 {
            out.push(' ');
        }
        let piece = String::from_utf8_lossy(&bytes[start..end]);
        out.push_str(&piece);
        out.push_str(nl);
        start = end;
        budget = LIMIT - 1;
    }
    out
}

/// Fold any physical line that a new calendar writer left too long.
pub fn fold_calendar(raw: &str) -> String {
    let nl = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(raw.len());
    for physical in split_physical(raw) {
        if physical.len() <= 75 {
            out.push_str(physical);
            out.push_str(nl);
        } else {
            out.push_str(&fold_line(physical, nl));
        }
    }
    out
}

fn split_physical(raw: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = raw.as_bytes();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            let mut end = index;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(&raw[start..end]);
            index += 1;
            start = index;
        } else {
            index += 1;
        }
    }
    if start < raw.len() {
        let mut end = raw.len();
        if end > start && raw.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        if end > start {
            lines.push(&raw[start..end]);
        }
    }
    lines
}

fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn apply_edits(raw: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by(|a, b| b.start.cmp(&a.start).then(b.end.cmp(&a.end)));
    let mut out = raw.to_string();
    for edit in edits {
        out.replace_range(edit.start..edit.end, &edit.replacement);
    }
    out
}

fn calendar_preamble(raw: &str, tree: &[Comp], nl: &str) -> String {
    let Some(calendar) = tree
        .iter()
        .find(|comp| comp.name.eq_ignore_ascii_case("VCALENDAR"))
    else {
        return format!(
            "BEGIN:VCALENDAR{nl}VERSION:2.0{nl}PRODID:-//isyourbrainfoss//Tikk//EN{nl}"
        );
    };
    let mut preamble = format!("BEGIN:VCALENDAR{nl}");
    for prop in &calendar.props {
        preamble.push_str(&raw[prop.start..prop.end]);
    }
    if !calendar.props.iter().any(|prop| prop.name == "VERSION") {
        preamble.push_str("VERSION:2.0");
        preamble.push_str(nl);
    }
    preamble
}

fn logical_lines(raw: &str) -> Result<Vec<Line>, IcsError> {
    let bytes = raw.as_bytes();
    let mut index = 0;
    let mut lines = Vec::new();
    while index < bytes.len() {
        let start = index;
        let mut text = String::new();
        loop {
            let phys_start = index;
            while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
                index += 1;
            }
            let phys_end = index;
            if index < bytes.len() && bytes[index] == b'\r' {
                index += 1;
            }
            if index < bytes.len() && bytes[index] == b'\n' {
                index += 1;
            }
            let physical = std::str::from_utf8(&bytes[phys_start..phys_end])
                .map_err(|_| IcsError::new("ics is not utf-8"))?;
            if text.is_empty() {
                text.push_str(physical);
            } else {
                let continued = physical
                    .strip_prefix(' ')
                    .or_else(|| physical.strip_prefix('\t'))
                    .unwrap_or(physical);
                text.push_str(continued);
            }
            if index < bytes.len() && (bytes[index] == b' ' || bytes[index] == b'\t') {
                continue;
            }
            lines.push(Line {
                text,
                start,
                end: index,
            });
            break;
        }
    }
    Ok(lines)
}

fn parse_comp(lines: &[Line], index: &mut usize) -> Result<Comp, IcsError> {
    let begin = &lines[*index];
    let name = begin
        .text
        .split_once(':')
        .map(|(_, name)| name.trim().to_string())
        .ok_or_else(|| IcsError::new("BEGIN line has no name"))?;
    let start = begin.start;
    *index += 1;
    let mut props = Vec::new();
    let mut children = Vec::new();
    while *index < lines.len() {
        let line = &lines[*index];
        if line.text.is_empty() {
            *index += 1;
            continue;
        }
        let upper = line.text.to_ascii_uppercase();
        if let Some(end_name) = upper.strip_prefix("END:") {
            if !end_name.trim().eq_ignore_ascii_case(&name) {
                return Err(IcsError::new(format!("END:{end_name} closes {name}")));
            }
            let comp = Comp {
                name,
                start,
                end: line.end,
                end_line_start: line.start,
                props,
                children,
            };
            *index += 1;
            return Ok(comp);
        }
        if upper.starts_with("BEGIN:") {
            children.push(parse_comp(lines, index)?);
            continue;
        }
        props.push(parse_prop(line)?);
        *index += 1;
    }
    Err(IcsError::new(format!("unclosed BEGIN:{name}")))
}

fn parse_prop(line: &Line) -> Result<Prop, IcsError> {
    let text = &line.text;
    let mut quoted = false;
    let mut colon = None;
    for (offset, ch) in text.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                colon = Some(offset);
                break;
            }
            _ => {}
        }
    }
    let Some(colon) = colon else {
        return Err(IcsError::new(format!("property has no value: {text}")));
    };
    let left = &text[..colon];
    let raw_value = &text[colon + 1..];
    let mut parts = split_semicolon(left);
    if parts.is_empty() {
        return Err(IcsError::new("empty property name"));
    }
    let name = parts.remove(0).to_ascii_uppercase();
    let mut params = Vec::new();
    for part in parts {
        if let Some((key, value)) = part.split_once('=') {
            let value = value.trim().trim_matches('"').to_string();
            params.push((key.trim().to_ascii_uppercase(), value));
        } else if !part.trim().is_empty() {
            params.push((part.trim().to_ascii_uppercase(), String::new()));
        }
    }
    Ok(Prop {
        name,
        params,
        value: unescape_text(raw_value),
        start: line.start,
        end: line.end,
    })
}

fn split_semicolon(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (offset, ch) in input.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&input[start..offset]);
                start = offset + 1;
            }
            _ => {}
        }
    }
    parts.push(&input[start..]);
    parts
}

fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = (year - era * 400) as u64;
    let month_prime = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * month_prime as u64 + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

enum Advance {
    None,
    Moved { raw: String, label: String },
    Ended,
    Unsupported,
}

#[derive(Clone, Copy)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

struct Rule {
    freq: Freq,
    interval: i32,
    byday: Vec<u8>,
    until: Option<Ymd>,
    count: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ymd {
    y: i32,
    m: i32,
    d: i32,
}

impl Ymd {
    fn parse(value: &str) -> Option<Self> {
        if value.len() < 8 {
            return None;
        }
        let y: i32 = value.get(0..4)?.parse().ok()?;
        let m: i32 = value.get(4..6)?.parse().ok()?;
        let d: i32 = value.get(6..8)?.parse().ok()?;
        if !(1..=12).contains(&m) || d < 1 || d > days_in_month(y, m) {
            return None;
        }
        Some(Self { y, m, d })
    }

    fn text(self) -> String {
        format!("{:04}{:02}{:02}", self.y, self.m, self.d)
    }

    fn ordinal(self) -> i64 {
        days_from_civil(self.y, self.m, self.d)
    }

    fn from_ordinal(ordinal: i64) -> Self {
        let (y, m, d) = civil_from_days(ordinal);
        Self { y, m, d }
    }

    fn add_days(self, days: i64) -> Self {
        Self::from_ordinal(self.ordinal() + days)
    }

    fn add_months(self, months: i32) -> Self {
        let total = (self.m - 1) + months;
        let y = self.y + total.div_euclid(12);
        let m = total.rem_euclid(12) + 1;
        let d = self.d.min(days_in_month(y, m));
        Self { y, m, d }
    }

    /// Monday is 0. 1970-01-01 was a Thursday.
    fn weekday(self) -> u8 {
        (self.ordinal() + 3).rem_euclid(7) as u8
    }

    fn label(self) -> String {
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {} {}", self.d, MONTHS[(self.m as usize) - 1], self.y)
    }
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn advance_recurrence(raw: &str, now: &str) -> Result<Advance, IcsError> {
    let tree = parse_tree(raw)?;
    let Some(todo) = top_vtodos(&tree).into_iter().next() else {
        return Ok(Advance::None);
    };
    let Some(rule_text) = prop_value(todo, "RRULE") else {
        return Ok(Advance::None);
    };
    if todo.props.iter().any(|prop| {
        (prop.name == "DUE" || prop.name == "DTSTART")
            && prop.params.iter().any(|(key, _)| key == "TZID")
    }) {
        return Ok(Advance::Unsupported);
    }
    let Ok(rule) = parse_rule(rule_text) else {
        return Ok(Advance::Unsupported);
    };
    let due = prop_value(todo, "DUE").and_then(Ymd::parse);
    let start_prop = prop_value(todo, "DTSTART").and_then(Ymd::parse);
    let Some(anchor) = due.or(start_prop).or_else(|| Ymd::parse(now)) else {
        return Ok(Advance::Unsupported);
    };
    let series_start = start_prop.or(due).unwrap_or(anchor);
    let Some(next) = next_occurrence(&rule, series_start, anchor) else {
        return Ok(Advance::Ended);
    };
    let delta = next.ordinal() - anchor.ordinal();
    if delta <= 0 {
        return Ok(Advance::Unsupported);
    }
    let mut patched = raw.to_string();
    if due.is_some() {
        patched = shift_date(&patched, "DUE", delta)?;
    }
    if start_prop.is_some() {
        patched = shift_date(&patched, "DTSTART", delta)?;
    }
    let patched = bump(&patched, now)?;
    Ok(Advance::Moved {
        raw: patched,
        label: next.label(),
    })
}

fn shift_date(raw: &str, name: &str, delta_days: i64) -> Result<String, IcsError> {
    let tree = parse_tree(raw)?;
    let todo = top_vtodos(&tree)
        .into_iter()
        .next()
        .ok_or_else(|| IcsError::new("calendar has no VTODO"))?;
    let prop = todo
        .props
        .iter()
        .find(|prop| prop.name == name)
        .ok_or_else(|| IcsError::new(format!("missing {name}")))?;
    let date = Ymd::parse(&prop.value).ok_or_else(|| IcsError::new(format!("bad {name}")))?;
    let shifted = date.add_days(delta_days).text();
    let date_only = prop.value.len() == 8
        || prop.params.iter().any(|(key, value)| {
            key.eq_ignore_ascii_case("VALUE") && value.eq_ignore_ascii_case("DATE")
        });
    if date_only {
        set_named(raw, name, &[("VALUE", "DATE")], &shifted)
    } else {
        let time = prop.value.get(8..).unwrap_or("T000000Z");
        set_named(raw, name, &[], &format!("{shifted}{time}"))
    }
}

fn parse_rule(text: &str) -> Result<Rule, ()> {
    let mut freq = None;
    let mut interval = 1i32;
    let mut byday = Vec::new();
    let mut until = None;
    let mut count = None;
    for part in text.split(';') {
        let (key, value) = part.split_once('=').ok_or(())?;
        match key.to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match value.to_ascii_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return Err(()),
                });
            }
            "INTERVAL" => {
                interval = value.parse().map_err(|_| ())?;
                if interval < 1 {
                    return Err(());
                }
            }
            "BYDAY" => {
                for day in value.split(',') {
                    if day.starts_with(|ch: char| ch.is_ascii_digit() || ch == '+' || ch == '-') {
                        return Err(());
                    }
                    byday.push(parse_weekday(day)?);
                }
            }
            "UNTIL" => until = Some(Ymd::parse(value).ok_or(())?),
            "COUNT" => {
                let parsed: u32 = value.parse().map_err(|_| ())?;
                if parsed == 0 {
                    return Err(());
                }
                count = Some(parsed);
            }
            "WKST" => {
                if !value.eq_ignore_ascii_case("MO") {
                    return Err(());
                }
            }
            _ => return Err(()),
        }
    }
    let Some(freq) = freq else {
        return Err(());
    };
    if matches!(freq, Freq::Daily) && !byday.is_empty() && interval != 1 {
        return Err(());
    }
    if matches!(freq, Freq::Monthly | Freq::Yearly) && !byday.is_empty() {
        return Err(());
    }
    Ok(Rule {
        freq,
        interval,
        byday,
        until,
        count,
    })
}

fn parse_weekday(value: &str) -> Result<u8, ()> {
    Ok(match value.to_ascii_uppercase().as_str() {
        "MO" => 0,
        "TU" => 1,
        "WE" => 2,
        "TH" => 3,
        "FR" => 4,
        "SA" => 5,
        "SU" => 6,
        _ => return Err(()),
    })
}

fn next_occurrence(rule: &Rule, start: Ymd, anchor: Ymd) -> Option<Ymd> {
    let next = step_from(rule, start, anchor)?;
    if rule.until.is_some_and(|until| next > until) {
        return None;
    }
    if let Some(limit) = rule.count {
        let steps = steps_from_start(rule, start, next)?;
        if steps + 1 > limit {
            return None;
        }
    }
    Some(next)
}

fn steps_from_start(rule: &Rule, start: Ymd, target: Ymd) -> Option<u32> {
    if target == start {
        return Some(0);
    }
    let mut prev = start;
    for step in 1..800 {
        let next = step_from(rule, start, prev)?;
        if next == target {
            return Some(step);
        }
        if next > target {
            return None;
        }
        prev = next;
    }
    None
}

fn step_from(rule: &Rule, start: Ymd, cursor: Ymd) -> Option<Ymd> {
    match rule.freq {
        Freq::Daily if rule.byday.is_empty() => Some(cursor.add_days(i64::from(rule.interval))),
        Freq::Daily => next_weekday(cursor, &rule.byday),
        Freq::Weekly if rule.byday.is_empty() => {
            Some(cursor.add_days(i64::from(rule.interval) * 7))
        }
        Freq::Weekly => {
            let mut day = cursor.add_days(1);
            let window = i64::from(rule.interval) * 7 + 14;
            for _ in 0..window {
                let week = week_index(start, day);
                if week >= 0
                    && week % i64::from(rule.interval) == 0
                    && rule.byday.contains(&day.weekday())
                {
                    return Some(day);
                }
                day = day.add_days(1);
            }
            None
        }
        Freq::Monthly if rule.byday.is_empty() => Some(cursor.add_months(rule.interval)),
        Freq::Yearly if rule.byday.is_empty() => {
            Some(cursor.add_months(rule.interval.saturating_mul(12)))
        }
        _ => None,
    }
}

fn next_weekday(cursor: Ymd, days: &[u8]) -> Option<Ymd> {
    let mut day = cursor.add_days(1);
    for _ in 0..7 {
        if days.contains(&day.weekday()) {
            return Some(day);
        }
        day = day.add_days(1);
    }
    None
}

fn week_index(start: Ymd, date: Ymd) -> i64 {
    let start_monday = start.ordinal() - i64::from(start.weekday());
    let date_monday = date.ordinal() - i64::from(date.weekday());
    (date_monday - start_monday).div_euclid(7)
}

fn civil_from_days(z: i64) -> (i32, i32, i32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as i32, day as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "20261202T150000Z";

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        std::fs::read_to_string(path).unwrap_or_else(|err| panic!("read {name}: {err}"))
    }

    fn alarm(raw: &str) -> &str {
        let start = raw.find("BEGIN:VALARM").unwrap();
        let end = raw.find("END:VALARM").unwrap() + "END:VALARM".len();
        &raw[start..end]
    }

    #[test]
    fn apple_epoch_and_stamp_round_trip() {
        assert_eq!(parse_stamp("20010101T000000Z"), Some(978_307_200));
        assert_eq!(stamp_from_unix(978_307_200), "20010101T000000Z");
        assert_eq!(parse_stamp(NOW).map(stamp_from_unix).as_deref(), Some(NOW));
        assert_eq!(
            parse_stamp("20240201"),
            Some(parse_stamp("20240201T000000Z").unwrap())
        );
    }

    #[test]
    fn fixtures_round_trip_and_keep_timestamps_on_read() {
        for name in [
            "nextcloud-tasks.ics",
            "tasks-org.ics",
            "apple-reminders.ics",
            "thunderbird.ics",
        ] {
            let raw = fixture(name);
            let owned = raw.clone();
            let _ = parse_vtodos(&owned).unwrap();
            assert_eq!(owned, raw, "{name} changed while reading");
            assert_eq!(round_trip(&raw).unwrap(), raw, "{name}");
        }
    }

    #[test]
    fn apple_alarm_related_to_is_not_a_parent() {
        let raw = fixture("apple-reminders.ics");
        let todos = parse_vtodos(&raw).unwrap();
        let parent = todos
            .iter()
            .find(|todo| todo.uid == "parent-uid@apple")
            .unwrap();
        assert_eq!(parent.parent_uid, None);
        assert_eq!(parent.summary, "Call dentist");
        let child = todos
            .iter()
            .find(|todo| todo.uid == "child-uid@apple")
            .unwrap();
        assert_eq!(child.parent_uid.as_deref(), Some("parent-uid@apple"));
        assert!(raw.contains("RELATED-TO:not-a-parent@apple"));
    }

    #[test]
    fn nextcloud_all_day_due_and_sort_order() {
        let raw = fixture("nextcloud-tasks.ics");
        let todo = first_todo(&raw).unwrap();
        assert_eq!(todo.summary, "Melk");
        assert!(todo.due_is_date);
        assert_eq!(todo.due.as_deref(), Some("20240201"));
        assert_eq!(todo.sort_order, Some(10));
        assert_eq!(todo.raw_last_modified.as_deref(), Some("20240115T100000Z"));
        assert!(!todo.completed);
    }

    #[test]
    fn tasks_org_keeps_unknown_and_folded_properties() {
        let raw = fixture("tasks-org.ics");
        let todo = first_todo(&raw).unwrap();
        assert_eq!(todo.parent_uid.as_deref(), Some("parent@tasks.org"));
        assert_eq!(todo.summary, "Pick up parcel");
        assert!(raw.contains("X-FOO:keep-me"));
        assert!(raw.contains("  continued"));
        let edited = set_summary(&raw, "Collected", NOW).unwrap();
        assert!(edited.contains("X-FOO:keep-me"));
        assert!(edited.contains("  continued"));
        assert!(edited.contains("SUMMARY:Collected"));
        assert!(edited.contains("BEGIN:VALARM"));
        assert_eq!(alarm(&edited), alarm(&raw));
        assert!(edited.contains(&format!("LAST-MODIFIED:{NOW}")));
        assert!(edited.contains("CREATED:20240302T090000Z"));
        assert!(!edited.contains("LAST-MODIFIED:20240302T090000Z"));
    }

    #[test]
    fn thunderbird_x_props_survive_a_read() {
        let raw = fixture("thunderbird.ics");
        let todo = first_todo(&raw).unwrap();
        assert_eq!(todo.summary, "File taxes");
        assert!(raw.contains("X-MOZ-LASTACK:20240301T120000Z"));
        assert!(raw.contains("CATEGORIES:Personal"));
        let _ = parse_vtodos(&raw).unwrap();
        assert!(raw.contains("X-MOZ-LASTACK:20240301T120000Z"));
    }

    #[test]
    fn complete_and_uncomplete_patch_in_place() {
        let raw = fixture("nextcloud-tasks.ics");
        let done = complete(&raw, NOW).unwrap();
        assert!(done.contains("STATUS:COMPLETED"));
        assert!(done.contains(&format!("COMPLETED:{NOW}")));
        assert!(done.contains("PERCENT-COMPLETE:100"));
        assert!(done.contains(&format!("LAST-MODIFIED:{NOW}")));
        assert!(done.contains(&format!("DTSTAMP:{NOW}")));
        assert!(done.contains("CREATED:20240115T100000Z"));
        assert!(done.contains("DUE;VALUE=DATE:20240201"));
        assert!(done.contains("X-APPLE-SORT-ORDER:10"));
        assert!(done.contains("X-NEXTCLOUD-CUSTOM:shelf"));
        let fields = first_todo(&done).unwrap();
        assert!(fields.completed);
        assert_eq!(fields.percent, Some(100));

        let open = uncomplete(&done, "20261202T160000Z").unwrap();
        assert!(open.contains("STATUS:NEEDS-ACTION"));
        assert!(open.contains("PERCENT-COMPLETE:0"));
        assert!(!open.contains("COMPLETED:"));
        assert!(open.contains("CREATED:20240115T100000Z"));
        assert!(open.contains("DUE;VALUE=DATE:20240201"));
        let fields = first_todo(&open).unwrap();
        assert!(!fields.completed);
    }

    #[test]
    fn all_day_due_uses_value_date() {
        let raw = fixture("thunderbird.ics");
        let edited = set_due_date(&raw, "20261224", NOW).unwrap();
        assert!(edited.contains("DUE;VALUE=DATE:20261224"));
        assert!(!edited.contains("DUE:20261224T"));
        let fields = first_todo(&edited).unwrap();
        assert!(fields.due_is_date);
        assert_eq!(fields.due.as_deref(), Some("20261224"));
        assert!(edited.contains("X-MOZ-GENERATION:1"));
    }

    #[test]
    fn sequence_increments_only_when_present() {
        let raw = "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VTODO\nUID:s@tikk\nSEQUENCE:4\nSUMMARY:A\nCREATED:20260101T000000Z\nEND:VTODO\nEND:VCALENDAR\n";
        let edited = set_summary(raw, "B", NOW).unwrap();
        assert!(edited.contains("SEQUENCE:5"));
        assert!(edited.contains("CREATED:20260101T000000Z"));
        let bare = raw.replace("SEQUENCE:4\n", "");
        let edited = set_summary(&bare, "B", NOW).unwrap();
        assert!(!edited.contains("SEQUENCE:"));
    }

    #[test]
    fn summary_escapes_and_crlf_is_preserved() {
        let raw = "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:1@tikk\r\nSUMMARY:Hello\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        let edited = set_summary(raw, "a;b,c\\d\n", NOW).unwrap();
        assert!(edited.contains("SUMMARY:a\\;b\\,c\\\\d\\n\r\n"));
        assert!(edited.contains("\r\n"));
        assert!(!edited.contains("\r\r\n"));
        let fields = first_todo(&edited).unwrap();
        assert_eq!(fields.summary, "a;b,c\\d\n");
    }

    #[test]
    fn parent_patch_leaves_other_reltypes() {
        let raw = "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:c@tikk\nRELATED-TO;RELTYPE=CHILD:kid@tikk\nSUMMARY:C\nEND:VTODO\nEND:VCALENDAR\n";
        let edited = set_parent(raw, Some("p@tikk"), NOW).unwrap();
        assert!(edited.contains("RELATED-TO;RELTYPE=CHILD:kid@tikk"));
        assert!(edited.contains("RELATED-TO:p@tikk"));
        assert_eq!(
            first_todo(&edited).unwrap().parent_uid.as_deref(),
            Some("p@tikk")
        );
        let cleared = set_parent(&edited, None, NOW).unwrap();
        assert!(cleared.contains("RELATED-TO;RELTYPE=CHILD:kid@tikk"));
        assert_eq!(first_todo(&cleared).unwrap().parent_uid, None);
    }

    #[test]
    fn new_todo_uses_icalendar_and_parses_back() {
        let raw = new_todo("fresh@tikk", "Bread", NOW);
        assert!(raw.contains("BEGIN:VTODO"));
        assert!(raw.contains("PRODID:-//isyourbrainfoss//Tikk//EN"));
        let fields = first_todo(&raw).unwrap();
        assert_eq!(fields.uid, "fresh@tikk");
        assert_eq!(fields.summary, "Bread");
        assert!(fields.status.eq_ignore_ascii_case("NEEDS-ACTION"));
        assert_eq!(fields.raw_created.as_deref(), Some(NOW));
        let renamed = set_summary(&raw, "Rye", "20261202T160000Z").unwrap();
        assert!(renamed.contains("SUMMARY:Rye"));
        assert!(renamed.contains("PRODID:-//isyourbrainfoss//Tikk//EN"));
        assert_eq!(
            first_todo(&renamed).unwrap().raw_created.as_deref(),
            Some(NOW)
        );
    }

    #[test]
    fn multi_vtodo_resource_splits_without_touching_a_single_one() {
        let raw = fixture("apple-reminders.ics");
        let split = tasks_from_resource(&raw).unwrap();
        assert!(split.len() >= 2);
        assert!(
            split
                .iter()
                .any(|item| item.contains("UID:child-uid@apple"))
        );
        assert!(split.iter().any(|item| item.contains("BEGIN:VALARM")));
        let single = fixture("nextcloud-tasks.ics");
        let kept = tasks_from_resource(&single).unwrap();
        assert_eq!(kept, vec![single]);
    }

    fn todo_with(extra: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\nVERSION:2.0\nBEGIN:VTODO\nUID:r@tikk\nSTATUS:NEEDS-ACTION\nSUMMARY:Melk\n{extra}END:VTODO\nEND:VCALENDAR\n"
        )
    }

    #[test]
    fn daily_and_monthly_repeats_advance_and_stay_open() {
        let raw =
            todo_with("DUE;VALUE=DATE:20261201\nDTSTART;VALUE=DATE:20261201\nRRULE:FREQ=DAILY\n");
        let done = finish(&raw, NOW).unwrap();
        assert!(done.advanced);
        assert_eq!(done.next_label.as_deref(), Some("2 Dec 2026"));
        assert!(done.raw.contains("DUE;VALUE=DATE:20261202"));
        assert!(done.raw.contains("DTSTART;VALUE=DATE:20261202"));
        assert!(done.raw.contains("RRULE:FREQ=DAILY"));
        assert!(!done.raw.contains("STATUS:COMPLETED"));
        assert!(!first_todo(&done.raw).unwrap().completed);

        let every_other = todo_with("DUE;VALUE=DATE:20260131\nRRULE:FREQ=MONTHLY;INTERVAL=1\n");
        let done = finish(&every_other, NOW).unwrap();
        assert!(done.advanced);
        assert!(done.raw.contains("DUE;VALUE=DATE:20260228"));

        let leap = todo_with("DUE:20240229T090000Z\nRRULE:FREQ=YEARLY\n");
        let done = finish(&leap, NOW).unwrap();
        assert!(done.raw.contains("DUE:20250228T090000Z"));
        assert!(!done.raw.contains("STATUS:COMPLETED"));
    }

    #[test]
    fn weekly_byday_interval_until_and_count() {
        // 2026-12-02 is a Wednesday.
        let raw = todo_with(
            "DTSTART;VALUE=DATE:20261202\nDUE;VALUE=DATE:20261202\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,WE\n",
        );
        let done = finish(&raw, NOW).unwrap();
        assert!(done.advanced, "{:?}", done.next_label);
        assert!(done.raw.contains("DUE;VALUE=DATE:20261207"));

        let fortnight =
            todo_with("DTSTART;VALUE=DATE:20261202\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=WE\n");
        let done = finish(&fortnight, NOW).unwrap();
        assert!(done.raw.contains("DTSTART;VALUE=DATE:20261216"));

        let until = todo_with("DUE;VALUE=DATE:20261201\nRRULE:FREQ=DAILY;UNTIL=20261201\n");
        let done = finish(&until, NOW).unwrap();
        assert!(!done.advanced);
        assert!(!done.unsupported_repeat);
        assert!(done.raw.contains("STATUS:COMPLETED"));

        let count = todo_with("DTSTART;VALUE=DATE:20261201\nRRULE:FREQ=DAILY;COUNT=1\n");
        let done = finish(&count, NOW).unwrap();
        assert!(!done.advanced);
        assert!(done.raw.contains("STATUS:COMPLETED"));
    }

    #[test]
    fn complex_repeat_is_completed_and_flagged() {
        let hourly = todo_with("DUE;VALUE=DATE:20261201\nRRULE:FREQ=HOURLY\n");
        let done = finish(&hourly, NOW).unwrap();
        assert!(done.unsupported_repeat);
        assert!(!done.advanced);
        assert!(done.raw.contains("STATUS:COMPLETED"));

        let ordinal = todo_with("DUE;VALUE=DATE:20261201\nRRULE:FREQ=MONTHLY;BYDAY=1MO\n");
        let done = finish(&ordinal, NOW).unwrap();
        assert!(done.unsupported_repeat);
        assert!(first_todo(&done.raw).unwrap().completed);
    }

    #[test]
    fn cancelled_status_is_closed() {
        let raw = "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:c@tikk\nSTATUS:CANCELLED\nSUMMARY:Old milk\nEND:VTODO\nEND:VCALENDAR\n";
        let fields = first_todo(raw).unwrap();
        assert!(fields.completed);
        assert!(fields.status.eq_ignore_ascii_case("CANCELLED"));
        let lower = raw.replace("CANCELLED", "cancelled");
        assert!(first_todo(&lower).unwrap().completed);
        let open = uncomplete(raw, NOW).unwrap();
        let fields = first_todo(&open).unwrap();
        assert!(!fields.completed);
        assert!(fields.status.eq_ignore_ascii_case("NEEDS-ACTION"));
    }

    #[test]
    fn new_text_folds_at_75_octets_on_utf8_boundaries() {
        let word = "æ";
        let summary = word.repeat(80);
        let raw =
            "BEGIN:VCALENDAR\nBEGIN:VTODO\nUID:fold@tikk\nSUMMARY:x\nEND:VTODO\nEND:VCALENDAR\n";
        let edited = set_summary(raw, &summary, NOW).unwrap();
        for physical in split_physical(&edited) {
            assert!(
                physical.len() <= 75,
                "line is {} octets: {physical}",
                physical.len()
            );
            assert!(std::str::from_utf8(physical.as_bytes()).is_ok());
        }
        assert!(edited.contains("\n "));
        assert_eq!(first_todo(&edited).unwrap().summary, summary);

        let crlf = raw.replace('\n', "\r\n");
        let edited = set_summary(&crlf, &summary, NOW).unwrap();
        assert!(edited.contains("\r\n "));
        assert!(
            !edited.replace("\r\n", "").contains('\n'),
            "a CRLF calendar gained a bare LF"
        );
        for physical in split_physical(&edited) {
            assert!(physical.len() <= 75, "{}", physical.len());
        }
        assert_eq!(first_todo(&edited).unwrap().summary, summary);
    }

    #[test]
    fn reading_does_not_change_last_modified() {
        let raw = fixture("nextcloud-tasks.ics");
        let before = raw.clone();
        let fields = first_todo(&before).unwrap();
        assert_eq!(
            fields.raw_last_modified.as_deref(),
            Some("20240115T100000Z")
        );
        assert_eq!(fields.raw_dtstamp.as_deref(), Some("20240115T100000Z"));
        assert_eq!(fields.raw_created.as_deref(), Some("20240115T100000Z"));
        assert_eq!(before, raw);
    }

    #[test]
    fn categories_are_read_split_and_kept_on_a_read() {
        let raw = "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:c1\r\nSUMMARY:x\r\nCATEGORIES:Meieri,Frukt\r\nCATEGORIES:meieri, Bakeri\r\nX-KEEP:1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        let todo = first_todo(raw).unwrap();
        assert_eq!(todo.categories, vec!["Meieri", "Frukt", "Bakeri"]);
        assert_eq!(round_trip(raw).unwrap(), raw);
    }

    #[test]
    fn set_categories_replaces_in_place_and_keeps_everything_else() {
        let raw = fixture("thunderbird.ics");
        let before = first_todo(&raw).unwrap();
        assert!(before.categories.contains(&"Personal".to_string()));
        let tags = vec!["Meieri".to_string(), "Ost, gul".to_string()];
        let patched = set_categories(&raw, &tags, NOW).unwrap();
        let after = first_todo(&patched).unwrap();
        assert_eq!(after.categories, vec!["Meieri", "Ost  gul"]);
        assert!(!patched.contains("CATEGORIES:Personal"));
        assert_eq!(patched.matches("CATEGORIES").count(), 1);
        assert!(patched.contains("X-MOZ-LASTACK:20240301T120000Z"));
        assert!(patched.contains(&format!("LAST-MODIFIED:{NOW}")));
        let cleared = set_categories(&patched, &[], NOW).unwrap();
        assert!(first_todo(&cleared).unwrap().categories.is_empty());
        assert!(!cleared.contains("CATEGORIES"));
    }

    #[test]
    fn set_categories_adds_the_line_when_there_was_none() {
        let raw = new_todo("u1@tikk", "Melk", NOW);
        let patched = set_categories(&raw, &["Meieri".to_string()], NOW).unwrap();
        assert_eq!(first_todo(&patched).unwrap().categories, vec!["Meieri"]);
        assert_eq!(first_todo(&patched).unwrap().summary, "Melk");
    }
}
