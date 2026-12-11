# Changelog

## 0.5.0 — 2026-12-11

- Lists that are shared with you read-only are detected. Discovery reads `DAV:current-user-privilege-set` for each calendar (a privilege of `all`, `write`, `write-content` or `bind` counts as writable) and keeps the result in a new `lists.read_only` column (schema 4). A read-only list has no quick add, no check-off, no edit, delete, reorder, category or subtasks, and says «Denne listen er delt med deg som skrivebeskyttet». The overview shows a lock and «Skrivebeskyttet». Rename and Sort by store are hidden too.
- A write the server refuses no longer retries forever. Nextcloud answers 404 (not 403) to a PUT into a read-only share, and 0.4.0 retried that every sync and showed the error on every list. Now a PUT or DELETE answered 403, 404 or 405 is taken back: a new item is removed, an edit is restored from the last synced text, a deleted item comes back. There is one toast per change, with no undo, and the change leaves the queue. A refused write also marks the list read-only until discovery says it is writable. A 412 refetches the server's version and keeps it. A transient error (5xx, network) still keeps the change queued.
- Items stuck in the queue by 0.4.0 clear themselves. The first sync after the upgrade learns that the list is read-only and takes back its queued changes, so no manual step is needed.
- Sync errors belong to a list. A failing list shows the warning icon in the overview and its own short status («Serveren svarte med feil», «Ingen kontakt med serveren», …) in its header. The other lists keep syncing and keep their own state. The same error is shown once, not repeated, and the banner's **Detaljer** button opens the full text, with **Lukk** to dismiss it. The overview header only counts failing lists («1 liste feilet»).
- **Del liste…** shares a list on a Nextcloud account with people or groups. Each person is either **Les** (read-only) or **Skriv** (read-write), and can be changed or removed. The dialog lists who the list is shared with, and a search box finds users and groups through Nextcloud's sharee search (OCS). Tapping a hit adds it as read-only. Shares are read from the calendar's `oc:invite` property and changed with the `oc:share` POST (`oc:set` with or without `oc:read-write`, and `oc:remove`), as in Nextcloud's `apps/dav` sharing plugin. Sharing needs the server and is never queued: offline, the dialog says the change was not made. Only the owner can share, so the item is missing for lists shared with you (read-only or not). The owner comes from `DAV:owner` (schema 5, `lists.owned`). A local list asks to be moved to an account first, and a list that is not on the server yet asks for a sync.
- **Ny liste** asks where the list goes when an account exists: on an account (a VTODO-only calendar, created by MKCALENDAR on the next sync, so it also works offline) or only on this device.
- Tests: privilege parsing, rollback on 403/404/405, error scoping, the 0.4.0 queue upgrade, the sharing XML, and ignored integration tests in the Nextcloud CI job: a read-only share between two users, and a new list shared read-only, then read-write, with a user and with a group.

## 0.4.0 — 2026-12-03

- Tikk opens in the list that was open last. The list id is kept in the local `settings` table (schema 3, no schema change) and never goes to Nextcloud or CalDAV. On a phone it opens straight into that list, and Back still reaches the list overview. If the list is gone (deleted, or its account was removed), the app starts on the overview. Deleting a list forgets it.
- Each list has a **Visning…** (View) setting: grouping by category on or off, and a sort mode: own order, by store, by category, last added, or alphabetical. It is stored per list in the local `settings` table (`list_view_<id>`, no schema change) and never goes to Nextcloud. Lists with a store keep the old aisle headers until you change the view. Items never move when you check them off, and the undo toast stays. The view only arranges top-level items (subtasks stay under their parent) and never rewrites the saved order. Drag handles and Move up/down show only in own order.
- Categories are real now: Tikk reads, keeps and writes the `CATEGORIES` property on tasks (shown as tags in Nextcloud Tasks). Set category writes it, and an explicit category wins over the keyword guess. Grouping and category sort use the first tag, matched without regard to case against the store's aisle names. Commas in a category name are replaced by spaces.
- The app icon follows the GNOME app-icon style. It is a rounded tile on the 128×128 grid with a darker front edge, a soft green gradient, a faint top highlight and one white check, with no shadow outside the shape. The symbolic icon is now 16×16 filled shapes (a solid rounded square with the check cut out) in the standard `#222222`, so GTK recolours it in light and dark themes. The old one used strokes, which GTK does not recolour. The window also sets the app id as its default icon name.

## 0.3.1 — 2026-12-02

- The AppStream developer name shown in Bazaar is `isyourbrainfoss`. The About-related Cargo authors and the PRODID on newly written tasks use the same name (`-//isyourbrainfoss//Tikk//EN`).

## 0.3.0 — 2026-12-02

- Screenshots show the Norwegian shell, the single menu, the sync status, and the interval setting. The sync mark is a drawn arc, so a still image shows it, and it turns while a sync runs. If GTK will not report the menu's position, the shot places it under the menu button.
- The app icon is a green rounded square with one white check. The symbolic icon matches.
- Sort by store and Move to account list the choices as radio rows. The dropdown popup was clipped on a phone.
- Dragging an item next to another aisle no longer re-files it into that aisle. Order still changes. The category changes only from Set category.
- One menu in the header. The list title stays whole at phone width. Synkroniser nå, accounts, stores, and settings are in that menu on the lists page and inside a list. The list actions (rename, show completed, sort by store, move to an account, delete) are in the same menu when a list is open, and still on each row in the sidebar.
- Sync status sits in both headers: a spinner and «Synkroniserer…» while it runs, «Synkronisert nå» or «Synkronisert for 3 min siden» afterwards, and the Norwegian error text if it fails. The status line keeps its height, and the error banner is an overlay, so the list does not jump. The relative time updates every minute.
- The sync interval is a setting: Manuelt, 1 min, 5 min, 15 min, 30 min, or 1 time. The default is 5 minutes. It is stored in SQLite (schema 3, `settings` table, no passwords) and takes effect without a restart. Manual syncs on the button, at startup, and after edits.
- Adding an account syncs immediately. That covers the Online Accounts "Bruk" button and a saved app password. Removing an account does not sync. Attaching a local list to an account still syncs, including when the timer is manual.
- The whole interface is Norwegian Bokmål. Strings live in `src/ui/text.rs`. Menus, dialogs, toasts, the empty state, accounts, and stores use those strings. The desktop entry's generic name and comment are Norwegian too. The metainfo stays English.

## 0.2.0 — 2026-12-02

- Checking a second item while an undo toast is up no longer crashes the app (the replaced toast's `dismissed` handler re-borrowed the list state). The xvfb scroll test now checks two items in a row.
- On the phone, quick add appends the item at the end of the list, scrolls to it, and keeps the keyboard focus for the next item. Before, only the first item of a quick series was added. The desktop entry still adds at the top.
- Task rows: the checkbox column sits right after the tree column, the drag handle uses the drag-handle icon at the end of the row, and a drag shows the row under the finger.
- Newly written iCalendar lines fold at 75 octets, on UTF-8 character boundaries (RFC 5545 §3.1).
- `STATUS:CANCELLED` is closed, the same as a completed task, so it stays out of the open list.
- Completing a task with a simple `RRULE` (`DAILY`, `WEEKLY`, `MONTHLY`, `YEARLY`, plus `INTERVAL`, `BYDAY`, `UNTIL`, and `COUNT`) moves `DUE` and `DTSTART` to the next occurrence and leaves the task open. Other repeat rules are completed once, and the app says they were not moved.
- Sibling order is stored in `X-APPLE-SORT-ORDER` with gaps. A move rewrites only the rows whose value changed.
- A list can be sorted by a store layout. Built-in guesses for Coop Mega and Rema 1000 ship with the app. A Norwegian keyword list categorises items, and a learned name wins over that list. Unknown items stay in their relative order at the end. Layouts, learned names, the per-list "Show completed" switch, and the last store used are stored in SQLite (schema 2). A local list can be attached to an account so the next sync uploads it.
- Checking an item hides it at once. The named undo toast brings it back in the same place. Completed items stay hidden unless that list's menu turns on Show completed. The scroll position does not jump, and the scroll range returns to the content height after check and undo.
- A sync reload does not commit or cancel a pending undo, and it does not open a list on a phone. The first list opens with a tap even when it is already selected.
- A new toast replaces the previous one. The text names the item.
- Drag the handle, or use Move up and Move down, to reorder siblings. Dropping on the middle of a row makes a subtask. The order is `X-APPLE-SORT-ORDER`.
- The list menu sorts by store, shows completed items, uploads a local list to an account, and renames or deletes the list. Store layouts are edited under Stores. `tikk --sort-by-store` sorts a list in the local database without opening a window.
- Account lookups run off the GTK thread. An `http://` server warns that the app password would be sent in clear text and asks before saving it.
- An empty database shows a status page with New list and Add account. List rows show how many tasks are open. The header shows a spinner while syncing and a warning icon when sync fails.
- Menus stay popovers. Ubuntu 24.04's libadwaita 1.5, which the test job uses, has no bottom sheet.

## 0.1.0 — unreleased

- Several lists, nested subtasks, and a quick-add field that stays focused.
- Checking an item keeps it in place, struck through, until the undo toast ends. Then it moves into Done.
- Offline SQLite store, and two-way CalDAV sync with Nextcloud.
- A Nextcloud account from GNOME Online Accounts, or a manual app password kept in the keyring.
