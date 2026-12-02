# Avvik

Deviations and decisions for Tikk. Each entry records what changed, why, which files, the sha256, the off switch, and the rollback.

The app id is `io.github.isyourbrainfoss.Tikk`. The binary is `tikk`. The developer id is `io.github.isyourbrainfoss`.

A safety snapshot job on this desk also runs `git push origin mvp:main`. That fast-forward is what updated `main` and made GitHub mark pull request 1 merged. The workflow therefore also runs on a push to `mvp`, so a later fix still starts CI. This session pushes `mvp`, and fast-forwards `main` only after a fully green CI run on `mvp`.

This app has not been run on a phone. GNOME Online Accounts has not been tried against a real session bus on a device. The Flatpak secret portal has not been tried inside a Flatpak. `meson`, `ninja`, and `xvfb-run` are not installed on this desk, and installing packages needs a password that was not available. The scroll self-test and the screenshots were run here on the existing display (`GDK_BACKEND=x11`). Sway tiles every window, so when `SWAYSOCK` is set the capture floats the Tikk window at `TIKK_SIZE` and exits if the size is still more than 16 px off. Under Xvfb the realized window is about 10 px smaller than the request (360×720 came back 350×710 on the Ubuntu runner). The PNGs in `screenshots/` were taken on this desk and are 360×720 and 1280×800. CI runs the same binary under Xvfb, plus fmt, clippy, the unit tests, and appstream and desktop-file validation.

`Cargo.toml` sets `rust-version = "1.85"` so dependency resolution stays conservative. The practical floor is Rust 1.95, because `oo7` 0.7.3 requires it. The desk compiler is rustc 1.100.1. The Flatpak build uses `org.freedesktop.Sdk.Extension.rust-stable` 26.08. Crates were kept on versions that compiler can build (`icalendar` 0.17.6, `gtk4` 0.10, `libadwaita` 0.8, `libdav` 0.11.2). If the SDK rejects a crate, pin an older release of that crate. Do not drop `oo7` 0.7 first.

## 2026-12-02 — Developer name in Bazaar is isyourbrainfoss

### What

The AppStream `<developer>` name is `isyourbrainfoss` (lowercase), so Bazaar shows that under the app title. The developer id is unchanged: `io.github.isyourbrainfoss`. Cargo.toml authors and the iCalendar `PRODID` for newly written tasks are also `isyourbrainfoss` (`-//isyourbrainfoss//Tikk//EN`). Existing CalDAV rows keep the PRODID already stored in their raw text.

### Why

The signed Flatpak repo's other apps should all show the same developer name in Bazaar. This metainfo had `Isyour Brainfoss`.

### Files

- `data/io.github.isyourbrainfoss.Tikk.metainfo.xml.in`
- `Cargo.toml`
- `src/ics.rs`
- `CHANGELOG.md`
- `docs/AVVIK.md`

### sha256

| File | sha256 |
| --- | --- |
| `data/io.github.isyourbrainfoss.Tikk.metainfo.xml.in` | `178b20d6b056e80d38bce68356ef918b2d83b722cb0b81489adf0f7894ed3939` |

Also added to the table at the bottom of this file.

### Off switch

None.

### Rollback

Revert this entry's commit.

## 2026-12-02 — Calendar text is patched, not rebuilt

### What

Parsing and editing iCalendar does not round-trip through the `icalendar` writer's struct. The file is unfolded (a continuation line starts with a space or a tab), the `VTODO` is found, and a changed property is replaced in the raw text. Newlines stay CRLF or LF, matching the input. Lines are not refolded. Unknown properties, `X-` properties, `VALARM`, and other child components stay byte for byte.

The `icalendar` crate is used only to build a new task: an empty calendar, `VERSION`, and `PRODID:-//isyourbrainfoss//Tikk//EN`.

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

Superseded for what the user sees by "Checked items leave, and the list does not follow focus" below. The database write still waits for the toast. The always-visible Done section is gone.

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

The sync worker, the 412 merge, and the token fallback are described in `docs/sync.md`. Server list creation (`MKCALENDAR`) is implemented for a list that has an account and no href. The list menu can attach a local list to an account; the next sync creates the calendar and uploads the tasks. Drag-to-reorder is implemented (see below). Exporting `.ics` is not.

Keyring and Online Accounts calls run on a worker thread (`accounts::spawn_off_main`). The GTK thread only receives the result. A runtime or thread failure is shown as an error. There is no `expect` on that path. An `http://` server URL reveals a banner in the account dialog and asks for confirmation before the app password is stored, because Basic authentication would send it in clear text. Account subtitles are plain text (`use-markup` is false), so a username with `&` does not trip the markup parser.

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

Revert the sync and account modules. The database from this version is schema 2. An older binary refuses a newer `user_version`.

## 2026-12-02 — Checked items leave, and the list does not follow focus

### What

Checking an item hides that row with a 200 ms slide. The database write waits for the toast, which names the item (`«Melk» done`) and replaces any toast already on screen. Undo rebuilds the row in the same place and does not sync. Show completed, in the list menu, is off by default and stored per list. When it is on, completed items sit in a Completed section at the bottom. There is no always-visible Done section.

The task list sits in an explicit `GtkViewport` with `scroll-to-focus` off. Before the focused checkbox is destroyed, focus moves to a neighbouring checkbox, or to the list. The scroll value is restored only after the adjustment's upper bound has settled, and the bottom spacer is forced back to zero. A check, an undo, an uncheck, a reorder, and a reload during the toast keep the value. `TIKK_SCROLL_TEST=1` grabs focus on the checkbox and activates it, the same path as a click. It requires the value to stay within 1 px after the check, after the row has left, after undo, and after uncheck, and it requires the upper bound to return to the natural content height after four check/undo cycles.

A sync reload calls the same list again and does not commit or cancel the toast. It also does not call `set_show_content`. On a phone, only a row activation (a tap or Enter) opens the list. The first row can be preselected; the tap still fires.

Tapping the title expands a parent or renames a leaf. The checkbox is the only toggle. Its minimum size is 48 px. The expander slot is always 28 px, and each depth indents 26 px, so the checkboxes line up and a depth-3 title still wraps at 360 px. Dragging starts on the handle. A drop in the top or bottom 28% of a row reorders among siblings. A drop in the middle reparents the item as a subtask, unless that would make a cycle. Move up and Move down do the sibling reorder without a pointer. `X-APPLE-SORT-ORDER` is rewritten with gaps of 10, and only rows whose value changed are marked dirty.

Checking a parent hides its incomplete descendants. Checking the last open child does not complete the parent.

A simple repeat (`FREQ` of `DAILY`, `WEEKLY`, `MONTHLY`, or `YEARLY`, with `INTERVAL`, `BYDAY`, `UNTIL`, and `COUNT` within the limits in `ics::finish`) moves `DUE` and `DTSTART` and stays open, so the row does not hide. The toast says when it is due next. Anything else, including `HOURLY`, `TZID`, an ordinal `BYDAY`, and `MONTHLY` or `YEARLY` with `BYDAY`, is completed once and the toast says the rule was not moved. The `rrule` crate is not a dependency.

Sort by store, learned categories, and the bot extension point are documented in `docs/stores.md`. Layouts are edited in the Stores window. Popovers are used instead of `AdwBottomSheet`, because that widget is libadwaita 1.6 and the cargo test job is Ubuntu 24.04 with libadwaita 1.5. The GNOME 51 runtime is newer, and the features flag stays `v1_5` so the test job still builds.

The header spinner runs while a sync is in flight. A failure leaves a warning icon with the same text as the banner.

### Why

Rebuilding the list destroyed the focused checkbox. GTK then focused the first widget, and the implicit viewport scrolled it into view, which is the jump to the top. Hiding the row in place, and refusing scroll-to-focus, keeps the finger's place. The owner does not want checked items on screen. The blank space under the list came from re-adding the old upper bound before layout; the spacer is no longer inflated.

A programmatic selection during sync was opening the task page on a phone, and the same path committed an undo. Activation and selection are now different events.

### Files

- `src/ui/list_page.rs`
- `src/ui/task_row.rs`
- `src/ui/window.rs`
- `src/ui/nav.rs`
- `src/ui/text.rs`
- `src/ui/accounts.rs`
- `src/ui/stores_dialog.rs`
- `src/accounts/mod.rs`
- `src/order.rs`
- `src/stores/`
- `src/store.rs`
- `src/style.css`
- `docs/stores.md`

### sha256

See the table below.

### Off switch

Show completed puts the completed rows back, per list. There is no switch that turns the viewport flag back on.

### Rollback

Revert the list page and the window. Schema 2 still opens: `show_completed` defaults to off, and store tables can sit unused.

## 2026-12-02 — Screenshot states

### What

`TIKK_CAPTURE_VIEW` forces a frame after the window is the right size: `syncing`, `synced`, `error`, `menu`, `settings`, `lists`, or `lists-synced`. The startup sync is skipped while `TIKK_CAPTURE` is set, so it does not clear that line. The menu popover is a separate surface; the capture draws it onto the window snapshot. When GTK will not report the popover's bounds inside the window, it is placed under the menu button using the popover's own size. A phone capture exits if the Handleliste title is ellipsized. `build-aux/screenshots.sh` writes the plain grid plus these states. The sync mark is a drawn arc rather than `GtkSpinner`: a window snapshot leaves a CSS spinner blank, and the arc still turns every 80 ms while a sync runs.

### Why

Demo data has no account, so a real sync never shows a status, and a popover does not appear in a snapshot of the window.

### Files

- `src/ui/window.rs`
- `build-aux/screenshots.sh`
- `data/io.github.isyourbrainfoss.Tikk.metainfo.xml.in`
- `screenshots/`

### sha256

See the table below.

### Off switch

Leave `TIKK_CAPTURE_VIEW` unset. The plain screenshots are unchanged in how they are named.

### Rollback

Revert this commit. The extra PNGs and the metainfo entries go away with it.

## 2026-12-02 — App icon

### What

The full-colour icon is one rounded square, green to teal (`#5EE0A8` to `#14A37A` to `#0C6E66`), with one white check. The symbolic icon is the same two strokes in `#bebebe`, with no mask. The AppStream primary colours match the new green. Previews at 512, 128, and 48 px are not in the repo.

### Why

The old icon stacked a sheet of paper and a check that crossed it. At 48 px the paper and the check fought each other.

### Files

- `data/icons/hicolor/scalable/apps/io.github.isyourbrainfoss.Tikk.svg`
- `data/icons/hicolor/symbolic/apps/io.github.isyourbrainfoss.Tikk-symbolic.svg`
- `data/io.github.isyourbrainfoss.Tikk.metainfo.xml.in`

### sha256

See the table below. These files are not in that table.

### Off switch

None.

### Rollback

Revert this commit. The previous icon is still in git history.

## 2026-12-02 — Radio rows instead of a clipped dropdown

### What

Sort by store and Move to account used a `GtkDropDown`. On a phone the popup opened inside the dialog and was clipped, so the other store was hard to reach. Both dialogs now list `CheckButton` radios in a scrolled box, capped at 280 px tall. The last store used by that list is still preselected.

### Why

The owner hits Sort by store from the list menu on a 360 px wide phone. The popup did not fit.

### Files

- `src/ui/window.rs`

### sha256

See the table below.

### Off switch

None.

### Rollback

Revert this commit. The dialogs go back to dropdowns.

## 2026-12-02 — A drag does not re-file the aisle

### What

Dropping an item among another aisle's items used to call `learn_category` with the target row's aisle. A banana dropped under household goods then sorted as household goods forever. The drop now writes `X-APPLE-SORT-ORDER` only. Set category in the row menu is still the way to learn an aisle. Making the item a subtask (`DropZone::Into`) never learned an aisle, and that is unchanged.

### Why

The owner sorted a list by store and dragged Banan among Husholdning. The item stayed under that heading after the next rebuild, because the learned map wins over the grocery dictionary.

### Files

- `src/ui/list_page.rs`
- `docs/stores.md`

### sha256

See the table below.

### Off switch

None. Set category still writes the learned map.

### Rollback

Revert this commit. A drop onto a sibling learns that sibling's aisle again.

## 2026-12-02 — One header menu

### What

The content header used to pack a refresh button, a list menu, and the app menu. At 360 px that cut a title such as Handleliste down to a few letters. There is now one `view-more` menu button. On the lists page it holds Ny liste, Kontoer, Butikker, Synkroniser nå, and Innstillinger. Inside a list the same button adds the list actions above those: Gi nytt navn, Vis fullførte, Sorter etter butikk…, Flytt til konto… (or a note when the list is already on the server), and Slett. The menu is rebuilt when it opens. Each sidebar row still has its own list menu. The new-list button stays on the lists header.

### Why

Two menus plus a refresh icon left no room for the title on a phone, and Synkroniser nå was easy to miss from the lists page.

### Files

- `src/ui/window.rs`
- `src/ui/text.rs`
- `docs/sync.md`

### sha256

See the table below.

### Off switch

None. The actions are the same ones as before.

### Rollback

Revert this commit. The content header goes back to a refresh button and two menus.

## 2026-12-02 — Sync status that does not move the list

### What

Each header's title widget is a title plus a status line. The line is 18 px tall from the first frame. While a sync runs it shows a spinner and «Synkroniserer…». After a success it shows «Synkronisert nå», then «Synkronisert for N min siden», «1 time», «N timer», or «N dager». A one-minute timer refreshes that phrase. A failure puts the Norwegian text on the line (class `error`) and reveals an `AdwBanner` on both pages. The banners are overlays, so they do not change the scrolled window's allocation. The old warning icon, which only had a tooltip, is gone.

### Why

The spinner was hidden until a sync started and had no label. On the phone the error banner lived only inside the open list, so the lists page looked idle. Growing or shrinking that area also moved the task list.

### Files

- `src/ui/window.rs`
- `src/ui/text.rs`
- `src/style.css`
- `docs/sync.md`

### sha256

See the table below.

### Off switch

None. The line stays reserved even when it is blank.

### Rollback

Revert this commit. The header goes back to a spinner and a warning icon.

## 2026-12-02 — Sync interval in the database

### What

Schema 3 adds a `settings` table (`key`, `value`). The only key is `sync_interval_secs`. Allowed values are 0, 60, 300, 900, 1800, and 3600. Missing or unknown values read as 300 (5 minutes). Zero is manual. A write whose key contains `password` is refused. Innstillinger is a combo in an `AdwPreferencesDialog`. Changing it drops the current timer and starts one with the new period, or stops it when the choice is manual. Startup, the button, edits, a new account, and attaching a list still sync when the timer is off.

### Why

The old timer was a fixed 240 seconds with no way to change it. The owner wanted a visible choice, including manual, that applies without restarting the app.

### Files

- `src/store.rs`
- `src/ui/settings.rs`
- `src/ui/window.rs`
- `src/ui/text.rs`
- `docs/sync.md`

### sha256

See the table below.

### Off switch

Choose Manuelt. The timer stops. The button still syncs.

### Rollback

Revert this commit. A schema 3 database will not open in an older binary, which refuses a newer `user_version`. Delete `tikk.db` to go back, or stay on this binary.

## 2026-12-02 — Sync when an account is added

### What

The accounts dialog tells the window whether the user added or removed an account. Adding one, either with the Online Accounts "Bruk" button or by saving an app password, calls `request_sync` after the lists reload. Removing one only reloads. Attaching a local list still syncs. `sync::should_sync` is the rule, and it is unit tested: a new account syncs even when the interval is manual, and removing an account never does.

### Why

Sync used to run one second after startup and then every four minutes. The accounts dialog only reloaded the sidebar, so a Nextcloud account added from GNOME Online Accounts sat there with no lists until the next timer tick.

### Files

- `src/sync/policy.rs`
- `src/sync/mod.rs`
- `src/ui/accounts.rs`
- `src/ui/window.rs`
- `docs/sync.md`

### sha256

See the table below.

### Off switch

Do not add an account. `should_sync(AccountRemoved)` is always false.

### Rollback

Revert this commit. The dialog goes back to reloading without a sync.

## 2026-12-02 — Norwegian Bokmål in the shell

### What

Every string the user sees in the GTK shell is Norwegian Bokmål, and they all live in `src/ui/text.rs`. That includes menus, dialogs, toasts (`«Melk» fullført`, button `Angre`), the empty state, accounts, stores, and the errors the shell itself writes. A server or keyring failure still appends the underlying message, because that text comes from the library. The desktop file's generic name and comment are Norwegian. The AppStream metainfo stays English so the existing English captions remain valid. Code, commits, and docs stay in English. There is no gettext catalogue.

### Why

The owner uses the app in Norwegian. Shipping English menus on a Bokmål phone made the sync controls and the empty state harder to trust.

### Files

- `src/ui/text.rs`
- `src/ui/window.rs`
- `src/ui/accounts.rs`
- `src/ui/list_page.rs`
- `src/ui/task_row.rs`
- `src/ui/stores_dialog.rs`
- `data/io.github.isyourbrainfoss.Tikk.desktop.in`

### sha256

See the table below.

### Off switch

None. The strings are the program.

### Rollback

Revert this commit. Stored tasks are unchanged.

## sha256

Computed with `sha256sum` after `cargo fmt`.

| File | sha256 |
| --- | --- |
| `src/ics.rs` | `3e0f9e6a97569ed517ccd6666dfead762f07697abcdc6cc627c7b1b533d22388` |
| `src/model.rs` | `f3eb6c0a1731fea569dc44eb611265e381369c73ea860c4128c25ea311cf58ba` |
| `src/merge.rs` | `1863caf47d70dc0811610ee625e4fe10b1c816a5fc6cd4a5305149ebf8b18072` |
| `src/store.rs` | `e0c1e9bc0ac69e42bc8d131118e9715cba25af704d7f04e0e00123800fd9bc6d` |
| `src/scroll_anchor.rs` | `ddcd6a710dd42d0bac2b77b097da6889dde65dae07f5473624af6dfd34660b8b` |
| `src/sync/caldav.rs` | `efb4f9de7a102a921f801b12a3e01981afdd512d869b623ade64e96649d542b0` |
| `src/sync/engine.rs` | `f49f1f0ed48ac4a540595e592da0acbfb8c4b7104f4bf65d4e961437ffa94064` |
| `src/sync/plan.rs` | `9f9343539949b095ccf2d22a514de59cffa9ccf34b5124f629839e3db76f05f1` |
| `src/sync/policy.rs` | `7f37332968c4c7712fbff30e2523d975fddfd699297d33d0926b41237f74e1e5` |
| `src/sync/mod.rs` | `d08e1f85e2a85fff2890f70e96e485cf3260b41f0374a7d332168948752c5a84` |
| `src/order.rs` | `ade0ecd4ab46c76da00daf30bdb4e41f506e47b2c09805266a4f1436a215c504` |
| `src/ui/list_page.rs` | `a405e7dc09cbd8187b15c402a0f89ca0a8f43ee831d3af1caf90c53dcbff0cfd` |
| `src/ui/task_row.rs` | `5368f547da95ba712363ec3d563a0a6c43d51830d4400bc0ae272b1cb3bc2d46` |
| `src/ui/window.rs` | `9cbb68d778e74a2d0c93355553e9f8be946226c4897d27bf9891775af8e753e9` |
| `src/ui/nav.rs` | `58c7c6341f66177b3247efb506a12d5e3f034acb95be1f9eb032a81c56d7c172` |
| `src/ui/text.rs` | `e785e49060af1b21bb3c8e2bcad1aea9abfdf1c94e9a1427ecac9707bec7b353` |
| `src/ui/settings.rs` | `f9a13550c94917feb5f119b66f5365a0eb0e11a394e2f25bfdcb3ff4b0635688` |
| `src/ui/mod.rs` | `40461bd605d03d269ec293d671cca1c2f7b3f9426bbbd4a6b83ea8b48fb258d2` |
| `src/ui/accounts.rs` | `a6ea7637e17f7486e2f0881dd6a9ef5fcc92a46e73073c8090d95b28d89a0409` |
| `src/ui/stores_dialog.rs` | `d2aa12f2089dae9002fa15b43c45a9ca0114524f51f05cea6a16ce49741f00dd` |
| `src/accounts/mod.rs` | `022a281bd7b6540e2920188aa2473aa96e4f5ad5d333b324d7b61444c53e2599` |
| `src/accounts/goa.rs` | `45250b27d79ec28efb39e36ccc7737c0ec24f1ca694c4c75ff583f33dfae89b0` |
| `src/accounts/secrets.rs` | `47550a728d935cf6e0ad91655302e94a77c7cad2ac6b49b9da2130fcf9d5aaed` |
| `src/app.rs` | `51650d8a62c4e1471351c538eff58018dfb054df03074b8ac8fa54360944ab98` |
| `src/style.css` | `69a3fd522b7eabca260a7db14b9e0bd95a87e968b9bf6b86dc5f3718566e9bc7` |
| `Cargo.toml` | `7d969fc9aea6c69c690702d71bd3d6383f8be2916d73449a71db77dbfa242ba2` |
