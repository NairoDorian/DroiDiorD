# DroiDiorD

Mirror, control and manage Android devices from one native window. DroiDiorD drives the
official [scrcpy](https://github.com/Genymobile/scrcpy) and `adb`, and is written in Rust with
GPUI.

## What it does

- **Devices**: live list (`adb track-devices`, no polling), USB and Wi-Fi, per-device nickname,
  default preset, auto-mirror on connect, and per-device overrides (codec, hardware decoding,
  audio codec, encoder). Android emulators and WSA already on this PC are offered with Connect, and
  stopped Android Virtual Devices of an installed SDK start without a window from the list.
- **Wireless**: connect by IP, Android 11+ pairing by code or by QR (the QR is painted natively),
  LAN scan over mDNS, and one-click USB → Wi-Fi.
- **Mirror**: every scrcpy 5.0.1 option, generated from one schema, filterable, with advanced
  options hidden by default and device-detected encoders, displays, cameras and apps. Presets
  (save, rename, update, default), most-used history, live command preview with copy and
  `.bat` / `.sh` export, a Record toggle, screenshots, and drag-and-drop APK install or file push.
- **Recovery**: when a session fails, the log tail is classified into a plain message; a broken
  Opus encoder is retried with AAC; a device that drops is reconnected if it comes back within 60 s.
- **Desktop**: a DeX-like desktop where each Android app opens in its own scrcpy window on its own
  virtual display. Form factors, folders, taskbar pins, wallpapers (including one synced from the
  phone), window tiling (grid, side by side, cascade, show desktop), media and navigation keys.
- **Apps**: installed packages with mirror-with-app, open-in-window, launch, force-stop, clear data
  and uninstall.
- **Device wall**: every device at once: screenshots as previews, tile-and-mirror all, broadcast
  keys, batch screenshot / install / push, and one shell command run on all.
- **Settings**: ten themes, scrcpy + adb install and update (verified against GitHub's
  `SHA256SUMS`), custom tool folder, update lanes, per-user install, backup and restore, and a
  diagnostics console limited to adb and scrcpy.

## Quick start

```sh
cargo xtask setup      # checks rustup, installs scrcpy + adb into the data folder, sets the git hook
cargo run              # starts DroiDiorD
```

The toolchain is a dated nightly (`rust-toolchain.toml`); rustup installs it on the first `cargo` call.

## Updates and lanes

| Lane | What it ships |
|---|---|
| Stable | Releases cut by hand. Recommended. |
| Weekly | The newest Dev build, once a week. |
| Nightly | The newest Dev build, once a day. |
| Dev | Every commit that passed every gate. |

A build made with plain `cargo build` is a *local build* and never updates itself. Lane builds
check their lane's manifest, download in the background, and install on "Restart to update"
after checking the SHA-256 **and** a minisign Ed25519 signature from a key compiled into the app.
A failed start after an update rolls back to the previous files. Details: `docs/PLAN.md`.

## Install

Settings › Updates › **Install on this computer** copies the running build to
`%LOCALAPPDATA%\Programs\DroiDiorD`, adds a Start menu shortcut and an entry in
Settings › Apps (no administrator rights). `droidiord --install` does the same from a terminal.

## Repository tools

```sh
cargo xtask gate                         # fmt --check, clippy -D warnings, tests
cargo xtask release --lane dev           # build, zip, SHA-256, sign, <lane>.json in target/release-out/
cargo xtask release-keygen <folder>      # new release key; never inside the repository
cargo xtask install-dev                  # release build installed for this user
cargo xtask repos                        # fetch + fast-forward ../repos (reference projects)
cargo xtask bump                         # newest compatible dependency versions
```

## Layout

```text
apps/droidiord            GPUI app (the only crate that uses GPUI)
crates/droidiord-core     adb, scrcpy, sessions, desktop mode, discovery, storage — no UI
crates/droidiord-update   lanes, manifests, verification, staging, swap/rollback, install — no UI
xtask                     repository tooling
docs/PLAN.md              the port plan, status and next steps
docs/REFERENCES.md        what was learned from the reference projects
```

Licence: Apache-2.0.
