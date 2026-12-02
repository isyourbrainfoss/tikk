# Flatpak packaging

GNOME 51 runtime, with the `org.freedesktop.Sdk.Extension.rust-stable` 26.08 SDK extension.
The checked-in `cargo-sources.json` is generated from `Cargo.lock` by
[flatpak-cargo-generator](https://github.com/flatpak/flatpak-builder-tools). Regenerate it
after changing Cargo dependencies:

```sh
uv run https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py Cargo.lock -o build-aux/flatpak/cargo-sources.json
```

The build is offline (`CARGO_NET_OFFLINE`, `cargo --offline`). The task database stays in
the app's XDG data directory (`$XDG_DATA_HOME/tikk`, which inside Flatpak is the sandbox
data dir). `TIKK_DATA_DIR` overrides that path for tests and screenshots.

```sh
flatpak install --user flathub org.gnome.Platform//51 org.gnome.Sdk//51 org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --force-clean --repo=flatpak-repo flatpak-build build-aux/flatpak/io.github.isyourbrainfoss.Tikk.json
flatpak build-bundle flatpak-repo tikk-x86_64.flatpak io.github.isyourbrainfoss.Tikk
```

## Finish arguments

- `--socket=wayland` — draw the window on Wayland, which is what Phosh uses.
- `--socket=fallback-x11` — draw on X11 when Wayland is not there. Screenshots use this under Xvfb.
- `--share=ipc` — share the sandbox IPC namespace so Wayland and X11 sockets work.
- `--share=network` — CalDAV sync to a Nextcloud server.
- `--device=dri` — GPU rendering. The Cairo renderer still works without it.
- `--talk-name=org.gnome.OnlineAccounts` — read Nextcloud accounts from GNOME Online Accounts and ask for the password at sync time. The password is not written to the database.

There is no `--filesystem=home`. The database lives in the sandbox data directory.
There is no `--talk-name=org.freedesktop.secrets`. A manual app password is stored with
the `oo7` crate, which uses the host Secret Service outside the sandbox and the
Secret portal file backend inside it (`org.freedesktop.portal.Secret` is reachable
without a secrets talk-name).

## Publishing

Pushing a `v*` tag makes CI build both arches, attach
`io.github.isyourbrainfoss.Tikk-{x86_64,aarch64}.flatpak` (and `.sha256`) to the
GitHub Release, and notify [isyourbrainfoss/flatpak](https://github.com/isyourbrainfoss/flatpak)
when `FLATPAK_DISPATCH_TOKEN` is set. That repo signs and serves them at
https://isyourbrainfoss.github.io/flatpak/ (remote `isyourbrainfoss`).

This app is not published yet. Do not create the tag until the release is intentional.
