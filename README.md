> **Note**
> This is very experimental. Assume nothing here is written, or necessarily read through or fully understood, by a human unless stated, and that includes this text. Use it at your own risk, but you're encouraged to reuse any parts you find useful. The human work here is mainly ideas, testing in reality, and persistence with a vision.

# Tikk

Tikk is a small GTK 4 / libadwaita app for tasks and shopping lists. The command is `tikk`. The app id is `io.github.isyourbrainfoss.Tikk`. It targets a Fairphone-sized Phosh window (360×720) and a normal desktop.

It is written for GTK 4.12 and libadwaita 1.5 so a GNOME 51 Flatpak stays in range.

## What 0.1.0 does

- Several lists. On a wide window they sit in a sidebar. Under 600 px the sidebar becomes the previous page. Create, rename, and delete a list. Deleting a list that already exists on the server removes it from Tikk and leaves the calendar on the server. The dialog says so.
- Tasks with nested subtasks. A child is a `VTODO` with `RELATED-TO` pointing at the parent (no `RELTYPE`, or `RELTYPE=PARENT`). Order among siblings is `X-APPLE-SORT-ORDER`. A `RELATED-TO` inside a `VALARM` is not a parent.
- Quick add. On a wide window the field sits above the list and does not scroll away. On a phone it sits in the bottom bar. Enter adds the item and leaves the cursor in the field. A row's menu adds a subtask.
- Check-off with an Undo toast. The row stays where it is, struck through and dimmed, while the toast is up. When the toast goes away, the task moves into a collapsed "Done (N)" section. Undo puts it back, unchecked. Checking a parent also completes its incomplete subtasks. They follow the same toast. Checking a subtask does not complete the parent. Unchecking something in Done happens at once.
- The scroll position stays put when you check a row and when that row later moves to Done. See `docs/AVVIK.md` for the anchor and for how to test it.
- Delete a task with the same kind of undo toast. Delete a list only after a confirm dialog.
- Rows are at least 56 px tall, with a large checkbox. The list does not scroll sideways at 360 px.
- An offline SQLite database under `$XDG_DATA_HOME/tikk` (or `TIKK_DATA_DIR`).
- Two-way CalDAV sync with Nextcloud. The rules are in `docs/sync.md`.
- Accounts in Preferences. A Nextcloud account from GNOME Online Accounts, when that service is on the session bus, or a server URL, username, and app password. The app password goes to the system keyring. Create one in Nextcloud under Settings → Security → Devices & sessions. Tikk never writes the password into SQLite.

Drag to reorder, and exporting a list as `.ics`, are not in this version.

This has not been tried on a phone. Online Accounts has not been tried against a real GNOME session. The Flatpak secret portal has not been tried inside a Flatpak.

## Build and run

Dependencies: Rust (1.95 or newer in practice; `Cargo.toml` says 1.85 so the resolver stays conservative), GTK 4.12, libadwaita 1.5, and a session bus if you want Online Accounts. OpenSSL headers (`libssl-dev`, `pkg-config`) are needed to build the HTTP stack.

```sh
cargo run
```

Release build and install with Meson, once `meson` and `ninja` are installed:

```sh
meson setup _build
meson compile -C _build
sudo meson install -C _build
```

`meson` and `xvfb-run` are not installed on the desk this was built on. CI runs the Meson-less checks (fmt, clippy, tests, appstream, desktop file, screenshots).

Tests:

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The Nextcloud round trip is ignored unless `TIKK_IT_URL`, `TIKK_IT_USER`, and `TIKK_IT_PASSWORD` are set:

```sh
cargo test --locked --no-default-features -- --ignored
```

Screenshots of the demo lists (needs a display, or `xvfb-run`):

```sh
xvfb-run -a -s "-screen 0 1920x1200x24" build-aux/screenshots.sh
```

The scroll self-test, also under a display:

```sh
xvfb-run -a -s "-screen 0 1280x800x24" env TIKK_SCROLL_TEST=1 target/debug/tikk
```

It prints `scroll-test: ok` and exits 0.

## Flatpak

Not published yet. When a `v*` tag is published through [isyourbrainfoss/flatpak](https://github.com/isyourbrainfoss/flatpak), install from the `isyourbrainfoss` remote:

```sh
flatpak remote-add --if-not-exists --user isyourbrainfoss https://isyourbrainfoss.github.io/flatpak/isyourbrainfoss.flatpakrepo
flatpak install --user isyourbrainfoss io.github.isyourbrainfoss.Tikk
```

Until that happens, build a bundle locally. The finish arguments and the generator command are in `build-aux/flatpak/README.md`.

## Data

`TIKK_DATA_DIR`, when set and non-empty, is the directory for `tikk.db`. Otherwise the file is `$XDG_DATA_HOME/tikk/tikk.db`, or `~/.local/share/tikk/tikk.db`.

`TIKK_SEED_DEMO=1` fills an empty database with a shopping list (Handleliste) and a work list. `TIKK_SIZE=360x720` and `TIKK_COLOR_SCHEME=light|dark` are for screenshots. `TIKK_CAPTURE=<path>` writes a PNG of the window and closes it. `TIKK_CAPTURE_LIST=handleliste|work` selects which list is showing.

License: GPL-3.0-or-later.
