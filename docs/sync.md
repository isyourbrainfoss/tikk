# Sync and merge

Tikk is offline first. The SQLite database is the copy you edit. Sync pushes tasks the user changed and pulls what the server changed. Reading, sorting, and drawing the list do not change `LAST-MODIFIED`, `DTSTAMP`, or `CREATED`, and do not set `dirty`.

Passwords stay in memory for the request. They are not a column, not a settings file, and error text replaces the password with `••••`. A server URL that contains `user:password@` has that userinfo stripped before it is stored or used as the WebDAV base.

## When it runs

- About a second after the window opens.
- Synkroniser nå, in the menu on the lists page and in the menu inside a list.
- As soon as an account is added, from Online Accounts or from a saved app password. Removing an account does not sync.
- As soon as a local list is attached to an account.
- Three seconds after a local edit. Another edit restarts the wait.
- On the chosen interval, while the window is open. The choices are manual, 1 minute, 5 minutes, 15 minutes, 30 minutes, and 1 hour. The default is 5 minutes. Manual skips the timer and still syncs on startup, on the button, after an edit, after an account is added, and when a list is attached. Changing the interval replaces the timer immediately. The value is a row in the `settings` table (`sync_interval_secs`). It is not a password.

HTTP runs on a worker thread (`tikk-sync`) with a current-thread Tokio runtime. The GTK thread sends a command on a channel and polls for a result. The database lock is not held during HTTP. A failure is text in the header status line, on both the lists page and the open list, plus a banner on the page you are looking at. It is not a dialog. The password is resolved on the GTK thread (keyring or Online Accounts) before the command is sent. The worker does not talk to D-Bus.

## Discover

For each account:

1. Current user principal.
2. `calendar-home-set`.
3. Calendars under that home. A calendar is used when `supported-calendar-component-set` contains `VTODO`, or when that set is empty. A calendar that does not answer the property is skipped. The others are still discovered.
4. Each usable calendar is matched to a list by href. A list the user deleted stays hidden even if the server still has the calendar.
5. A list that belongs to the account and has no href yet is created with `MKCALENDAR` (`VTODO` only, path `tikk-<uuid>/` under the calendar home). A list with no account stays on the device.

If a calendar disappears from the server, the local list is left in place and a warning is shown. A short outage must not hide a list for good.

## Pull

For each list, `PROPFIND` reads `sync-token` and `getctag`. If both match the stored values and at least one of them is known, the list is skipped.

Otherwise `sync-collection` REPORT with the stored token. The report returns changed hrefs and etags, and removed hrefs. Changed resources are fetched with `calendar-multiget`, at most 40 hrefs at a time. An empty href list is not sent: that would download the whole collection.

A 403 or 409, or a body that says the sync token is invalid, drops the token and lists the collection, then diffs etags.

A resource that holds several top-level `VTODO`s is stored as one calendar per `VTODO`, sharing the href and etag. A later local edit of one of those tasks rewrites the href as a single `VTODO`. See `docs/AVVIK.md`.

## Push

Only `dirty` tasks, and tombstones, are pushed.

| Local state | Request |
| --- | --- |
| New task, no etag | `PUT` with `If-None-Match: *` |
| Existing task | `PUT` with `If-Match: <etag>` |
| Tombstone with an etag | `DELETE` with `If-Match: <etag>` |
| Tombstone that was never on the server | Drop the row. No request |

The filename is the uid, reduced to ASCII letters, digits, `@`, `-`, `_`, and `.`, plus `.ics`, under the collection href.

After a successful PUT, the new etag is stored. If the response omits it, a `GET` of the etag follows. The task is not marked clean without an etag. Then `base_ics` becomes `raw_ics` and `dirty` is cleared.

A 412 never becomes a PUT without a precondition. The server copy is fetched again and the table below is applied.

## Three-way merge

The base is the last body both sides agreed on (`base_ics`). The other two are the local `raw_ics` and the body just fetched.

Properties are grouped by name. `VALARM` and other child components are one blob. For each group:

- Changed on one side only: that side wins.
- Changed on both sides: the `VTODO` with the later `LAST-MODIFIED` wins that property. A missing `LAST-MODIFIED` is older than any stamp. If both are missing, or the stamps are equal, the local side keeps the property.
- Unchanged on both: the local bytes stay, so unknown properties, `X-` properties, and alarms are not rewritten.

The merged body is written locally and pushed with `If-Match` of the etag from the refetch.

Delete against an edit:

- Local edit, server resource gone: keep the edit and `PUT` it back with `If-None-Match: *`.
- Local delete, server resource changed: drop the tombstone and keep the server copy.
- Local delete, server resource already gone: drop the row.

## Completion in the calendar

Checking a task writes `STATUS:COMPLETED`, `COMPLETED:<utc>`, and `PERCENT-COMPLETE:100`. Unchecking removes `COMPLETED`, sets `STATUS:NEEDS-ACTION`, and sets `PERCENT-COMPLETE:0`. Both bump `LAST-MODIFIED` and `DTSTAMP`. `SEQUENCE` increments only when the component already has one.

An all-day due date is `DUE;VALUE=DATE:YYYYMMDD`.

The database is not updated when the undo toast is still on screen. Undo discards the provisional check. Dismissing the toast writes the completion and syncs after the debounce. A crash while the toast is up leaves the task open.
