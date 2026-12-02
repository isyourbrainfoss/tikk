# Avvik

Deviations and decisions for Tikk. Each entry records what changed, why, which files, the sha256, the off switch, and the rollback.

The app id is `io.github.isyourbrainfoss.Tikk`. The binary is `tikk`. The developer id is `io.github.isyourbrainfoss`.

A safety snapshot job on this desk also runs `git push origin mvp:main`. That fast-forward is what updated `main` and made GitHub mark pull request 1 merged. The workflow therefore also runs on a push to `mvp`, so a later fix still starts CI. This session's own pushes are `git push origin mvp` only.

This app has not been run on a phone. GNOME Online Accounts has not been tried against a real session bus on a device. The Flatpak secret portal has not been tried inside a Flatpak. `meson`, `ninja`, and `xvfb-run` are not installed on this desk, and installing packages needs a password that was not available. The scroll self-test and the screenshots were run here on the existing display (`GDK_BACKEND=x11`). Sway tiles every window, so when `SWAYSOCK` is set the capture floats the Tikk window at `TIKK_SIZE` and exits if the size is still more than 16 px off. Under Xvfb the realized window is about 10 px smaller than the request (360×720 came back 350×710 on the Ubuntu runner). The PNGs in `screenshots/` were taken on this desk and are 360×720 and 1280×800. CI runs the same binary under Xvfb, plus fmt, clippy, the unit tests, and appstream and desktop-file validation.

`Cargo.toml` sets `rust-version = "1.85"` so dependency resolution stays conservative. The practical floor is Rust 1.95, because `oo7` 0.7.3 requires it. The desk compiler is rustc 1.100.1. The Flatpak build uses `org.freedesktop.Sdk.Extension.rust-stable` 26.08. Crates were kept on versions that compiler can build (`icalendar` 0.17.6, `gtk4` 0.10, `libadwaita` 0.8, `libdav` 0.11.2). If the SDK rejects a crate, pin an older release of that crate. Do not drop `oo7` 0.7 first.

## 2026-12-02 — Calendar text is patched, not rebuilt

### What

Parsing and editing iCalendar does not round-trip through the `icalendar` writer's struct. The file is unfolded (a continuation line starts with a space or a tab), the `VTODO` is found, and a changed property is replaced in the raw text. Newlines stay CRLF or LF, matching the input. Lines are not refolded. Unknown properties, `X-` properties, `VALARM`, and other child components stay byte for byte.

The `icalendar` crate is used only to build a new task: an empty calendar, `VERSION`, and `PRODID:-//Isyour Brainfoss//Tikk//EN`.

Reading, sorting, and drawing never change `LAST-MODIFIED`, `DTSTAMP`, or `CREATED`. A real edit bumps `LAST-MODIFIED` and `DTSTAMP`. `SEQUENCE` increments only when it is already present. Completing writes `STATUS:COMPLETED`, `COMPLETED:<utc>`, and `PERCENT-COMPLETE:100`. Uncompleting removes `COMPLETED`, sets `STATUS:NEEDS-ACTION`, and sets `PERCENT-COMPLETE:0`. An all-day due date is written `DUE;VALUE=DATE:YYYYMMDD`.

A `RELATED-TO` is a parent only when it is a property of the `VTODO` and `RELTYPE` is absent or `PARENT`. The same property inside a `VALARM` is ignored. A parent that is missing, that is the task itself, or that is part of a cycle is treated as top-level. Sibling order is `X-APPLE-SORT-ORDER` ascending. When it is missing, the order is seconds since 2001-01-01T00:00:00Z of `CREATED`, else `DTSTAMP`.

A resource with several top-level `VTODO`s is split into one calendar per task. They share the href and the etag. A later edit of one task writes that href back as a single `VTODO`, so the siblings that lived in the same resource are no longer in that file.

### Why

Rebuilding a component from a struct drops properties the struct does not know, and it rewrites timestamps. Errands bug 473 is a timestamp change on a read. Errands bug 454 is a `RELATED-TO` inside a `VALARM` treated as a parent. Errands bug 449 is an all-day `DUE` written without `VALUE=DATE`. The fixtures under `tests/fixtures/` are Nextcloud Tasks, Tasks.org / DAVx⁵, Apple Reminders (alarm plus `RELATED-TO`), and Thunderbird.

### Files

- `src/ics.rs`
- `src/model.rs`
- `tests/fixtures/`

### sha256

Filled in after `cargo fmt`, in the table at the bottom of this file.

### Off switch

None.

### Rollback

Revert the iCalendar module. Existing rows keep the `raw_ics` already stored.

## 2026-12-02 — Check-off stays put, then moves to Done

### What

Checking a row does not write SQLite while the toast is up. The row stays in the open list, struck through and dimmed. The toast lasts five seconds and has an Undo button. Undo restores the previous check state and does not sync. When the toast is dismissed, the task is completed and moves into a collapsed "Done (N)" section at the bottom. The same toast covers delete: the row is hidden at once, and the database write waits for the toast. A task that has an href, or whose list has an href, becomes a tombstone. A task that was never synced is removed.

Checking a parent completes that parent and every incomplete descendant. They stay in the tree until the toast ends, then they all move to Done. Undo restores the whole set. Checking a child does not complete the parent. Unchecking a row that is already in Done writes `NEEDS-ACTION` immediately, with no second toast. Unchecking a parent does not reopen its children. A child whose parent is still complete shows as a top-level row in the open list, because the parent is not in that tree.

Expand and collapse are remembered only in the window. New lists start expanded so the nested demo is visible.

Quick add: under 600 px (the split view is collapsed) the field is the bottom bar. Wider than that, it is above the list, outside the scrolled region, so it does not scroll away. Enter creates a top-level task at the top of the open list (`X-APPLE-SORT-ORDER` is one below the current minimum) and keeps focus. "Add a subtask" on the row does the same among that task's children.

The default window is 800×600. `TIKK_SIZE=WIDTHxHEIGHT` overrides it for screenshots. Phosh sizes the window itself. The 600 px breakpoint collapses the sidebar.

A task title is a wrapping label aligned to fill the row. Aligned to the start, that label keeps its minimum width, which with `WORD_CHAR` is one character, and the rest of the row is blank.

### Why

Errands moves a checked row immediately, which jumps the list under the finger. Keeping the row until the toast ends, and not writing the database until then, means Undo does not sync a completion that the user rejected. A crash during the toast leaves the task open.

### Files

- `src/ui/list_page.rs`
- `src/ui/task_row.rs`
- `src/ui/done_section.rs`
- `src/ui/quick_add.rs`
- `src/ui/window.rs`
- `src/model.rs`
- `src/style.css`

### sha256

See the table below.

### Off switch

None.

### Rollback

Revert the list page. Stored tasks are unchanged by a toast that never committed.

## 2026-12-02 — Scroll anchor

### What

Before a check or a delete rebuilds the list, the shell records the adjustment value and the height of rows that sit fully above the viewport and are about to leave. A fresh `ListBox` reports `compute_bounds` in the wrong place for a frame (a row that was at y 650 came back at y −4), so the value is restored from those two numbers, not from a second measurement. A bottom spacer's height request is the previous scroll upper bound, so the range cannot shrink and clamp the value. The first visible row is still what `capture` would pick; the unit tests cover that choice and the removal arithmetic.

The arithmetic is `src/scroll_anchor.rs` and has unit tests. GTK cannot run that check as `#[test]`, because cargo's test threads are not the GTK thread. `TIKK_SCROLL_TEST=1` runs it on the process main thread: 40 rows, scroll to 700, check the row at index 30 (below the fold), commit the toast, and require the adjustment and the first visible row to stay within 1 px. CI runs:

```sh
xvfb-run -a -s "-screen 0 1280x800x24" env GDK_BACKEND=x11 GSK_RENDERER=cairo GTK_A11Y=none TIKK_SCROLL_TEST=1 target/debug/tikk
```

It prints `scroll-test: ok`. On this desk the same binary was run without Xvfb, on the existing display, and printed `scroll-test: ok value=700 anchor=11`.

Manual check, on a machine with a display:

1. `cargo build` and run `tikk` with `TIKK_SEED_DEMO=1`, or add enough tasks to scroll.
2. Scroll until the top row is not the first task. Note which row is at the top.
3. Check a row. It stays struck through. The row at the top does not move, during the toast and after it disappears.
4. Press Undo on a second check. The row returns, unchecked, and the top row still has not moved.

### Why

Rebuilding a `ListBox` drops the scroll position. Moving a row into Done shortens the document and GTK clamps the adjustment. Both look like a jump. Anchoring the first visible row, and refusing to let the upper bound shrink, keeps the finger's place.

### Files

- `src/scroll_anchor.rs`
- `src/ui/list_page.rs`

### sha256

See the table below.

### Off switch

None. `TIKK_SCROLL_TEST=1` only runs the self-test and does not open the database.

### Rollback

Revert the anchor. Lists still check off. They may jump.

## 2026-12-02 — Accounts, and sync

### What

Two account kinds. `goa` stores the Online Accounts object path, the username (`Identity`), and the CalDAV base (`Calendar.Uri` with userinfo removed). `manual` stores the server URL and the username. Neither stores a password.

Online Accounts: session bus `org.gnome.OnlineAccounts`, `GetManagedObjects` on `/org/gnome/OnlineAccounts`. An account is listed when `ProviderType` is `owncloud` and the calendar is not disabled. If the service is missing, the row says so. `AttentionNeeded` shows a banner. The password comes from `PasswordBased.GetPassword("password")` at sync time, after `EnsureCredentials` when attention is needed. The proxies are written in this repo. `oo7`'s zbus 6 is not used for Online Accounts.

A manual password is an `oo7` 0.7 item, attributes `app=io.github.isyourbrainfoss.Tikk` and `account=<id>`. `Keyring::new` uses the host Secret Service, or the Flatpak Secret portal file backend when the app is sandboxed. The Flatpak manifest does not talk to `org.freedesktop.secrets` and does not see the home directory.

A new list is attached to the first account when one exists, with a null href, so the next sync creates the calendar. With no account, the list is local only.

Deleting a list that has an href sets `deleted` and does not send `DELETE` for the collection. Discovery will not bring that list back. Deleting a local list removes its rows. Renaming a list changes the local display name. The next sync of a list that already has an href copies the server's display name back over it. A list that has not been created on the server yet is created under the new name.

The sync worker, the 412 merge, and the token fallback are described in `docs/sync.md`. Server list creation (`MKCALENDAR`) is implemented for a list that has an account and no href. Drag-to-reorder and exporting `.ics` are not implemented.

The ignored test `nextcloud_round_trip` talks to a Nextcloud at `TIKK_IT_URL`. CI runs it against the `nextcloud:31-apache` image with the admin user `tikk` and the password `tikk`. Those values exist only in that job.

### Why

The password must not land in the database, in a settings file, or in a log. Online Accounts already has it. A manual login still has to survive the sandbox, which blocks the Secret Service bus, so the portal backend is the one that works in Flatpak.

Errands bug 501 pushes tasks the user did not change. Errands bug 525 creates a second copy after a 412. This sync pushes `dirty` and tombstones only, and a 412 refetches and merges.

### Files

- `src/accounts/`
- `src/sync/`
- `src/merge.rs`
- `src/store.rs`
- `src/ui/accounts.rs`
- `src/ui/window.rs`
- `docs/sync.md`

### sha256

See the table below.

### Off switch

Do not add an account. Local lists never sync. There is no variable that disables the worker: with no accounts it returns without a request.

### Rollback

Revert the sync and account modules. The database from this version is schema 1. An older binary refuses a newer `user_version`.

## sha256

Computed with `sha256sum` after `cargo fmt`.

| File | sha256 |
| --- | --- |
| `src/ics.rs` | `599909ff6a90f47803fe914d678b75f6324cb9aae10c0499e6be3569068c3dc3` |
| `src/model.rs` | `f3eb6c0a1731fea569dc44eb611265e381369c73ea860c4128c25ea311cf58ba` |
| `src/merge.rs` | `1863caf47d70dc0811610ee625e4fe10b1c816a5fc6cd4a5305149ebf8b18072` |
| `src/store.rs` | `5389e1af15ab18b354d1994c397486539400b29e79a79492818a809c5c7d2416` |
| `src/scroll_anchor.rs` | `ddcd6a710dd42d0bac2b77b097da6889dde65dae07f5473624af6dfd34660b8b` |
| `src/sync/caldav.rs` | `efb4f9de7a102a921f801b12a3e01981afdd512d869b623ade64e96649d542b0` |
| `src/sync/engine.rs` | `f49f1f0ed48ac4a540595e592da0acbfb8c4b7104f4bf65d4e961437ffa94064` |
| `src/sync/plan.rs` | `9f9343539949b095ccf2d22a514de59cffa9ccf34b5124f629839e3db76f05f1` |
| `src/ui/list_page.rs` | `da73df6b6c0d3d57dcb35094e1453fb2cfafd2d8a2c8a3fc9cfe83f76cc10ce0` |
| `src/ui/task_row.rs` | `2328d1e79344f960b3d041034cf3ff967f20175d84bf0d8e75ef9dbfab505e55` |
| `src/ui/window.rs` | `fa6a04be0b4c5ebd167e7d53c37654a227fb2d14c3482b620ab6b3bf197b3ee4` |
| `src/accounts/goa.rs` | `45250b27d79ec28efb39e36ccc7737c0ec24f1ca694c4c75ff583f33dfae89b0` |
| `src/accounts/secrets.rs` | `47550a728d935cf6e0ad91655302e94a77c7cad2ac6b49b9da2130fcf9d5aaed` |
