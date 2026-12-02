# Changelog

## 0.2.0 — unreleased

- Newly written iCalendar lines fold at 75 octets, on UTF-8 character boundaries (RFC 5545 §3.1).
- `STATUS:CANCELLED` is closed, the same as a completed task, so it stays out of the open list.
- Completing a task with a simple `RRULE` (`DAILY`, `WEEKLY`, `MONTHLY`, `YEARLY`, plus `INTERVAL`, `BYDAY`, `UNTIL`, and `COUNT`) moves `DUE` and `DTSTART` to the next occurrence and leaves the task open. Other repeat rules are completed once, and the app says they were not moved.
- Sibling order is stored in `X-APPLE-SORT-ORDER` with gaps. A move rewrites only the rows whose value changed.

## 0.1.0 — unreleased

- Several lists, nested subtasks, and a quick-add field that stays focused.
- Checking an item keeps it in place, struck through, until the undo toast ends. Then it moves into Done.
- Offline SQLite store, and two-way CalDAV sync with Nextcloud.
- A Nextcloud account from GNOME Online Accounts, or a manual app password kept in the keyring.
