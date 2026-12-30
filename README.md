# DroiDiorD

**An open-source Samsung DeX alternative and native Android control center, built in Rust and GPUI.**

Mirror, manage, and run Android apps as resizable desktop windows — with zero Electron, zero root, zero telemetry, and a zero-deploy baseline that works over plain `adb` and official [scrcpy](https://github.com/Genymobile/scrcpy).

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/Rust-Edition%202024-orange.svg)](https://www.rust-lang.org/)
[![UI: GPUI](https://img.shields.io/badge/UI-GPUI%20%28gpui--kit%200.13%29-0ea5e9.svg)](https://github.com/longbridge/gpui-kit)
[![scrcpy 5.x](https://img.shields.io/badge/scrcpy-5.0%2B%20%28floor%203.3.4%29-22c55e.svg)](https://github.com/Genymobile/scrcpy)
[![Platform: Windows](https://img.shields.io/badge/platform-Windows-6366f1.svg)](#status--roadmap)

<p align="center">
  <img src="docs/screenshots/desktop-mode.png" alt="DroiDiorD Desktop Mode running Android 15 Settings and the live phone home screen side by side inside one native GPUI window" width="100%">
  <br>
  <em>Desktop Mode running Android 15 <strong>Settings</strong> on its own virtual display (left) alongside the live phone screen (right) inside a single native Rust + GPUI window.</em>
</p>

> All screenshots in this README were captured directly from the live Windows app connected to an Android 15 emulator (`sdk_gphone64_x86_64`, API 35) — no mockups or generated images.

---

## Why DroiDiorD?

Most Android-desktop suites fall into one of two camps: **closed-source** apps that require installing bundled background services up front, or **Electron / WebView wrappers** around `scrcpy`. **DroiDiorD** takes a different path:

- **Native Rust + GPUI, single GPU surface:** Desktop Mode renders every Android app window as a cached GPUI view on one GPU surface — so a video frame repaints only its own pane while the desktop and sibling panes are reused.
- **No forced installs on the phone:** Connect any Android device with USB or Wi-Fi debugging and start immediately. Optional phone-side helpers are strictly progressive and transparent (see [3-Tier Device Architecture](#3-tier-device-architecture)).
- **Dual-engine pragmatism:** DroiDiorD includes its own built-in scrcpy-server protocol client (`droidiord-mirror`, Media Foundation H.264 decode to BGRA) for embedded Desktop Mode panes and instant frame screenshots, while keeping official `scrcpy.exe` for full CLI parity, audio forwarding, and video recording.
- **Built-in safety & reliability:** Enforces the `scrcpy` **3.3.4** security floor (`CVE-2025-34449`), flags known-bad Platform Tools **36.0.1** (Windows push/pull truncation), verifies downloads against GitHub `SHA256SUMS`, never kills the shared `adb` server, and supports Ed25519-signed update lanes with automatic `.previous/` rollback.
- **Local-only privacy:** Zero accounts, zero analytics, zero cloud relays. Network traffic happens only when checking updates or downloading official `scrcpy`/`adb` releases.

---

## Visual Feature Showcase

### Desktop Mode (Open-Source DeX)

Press **`Ctrl+Shift+D`** (or click **Desktop mode**) to turn the main window into a DeX-style workspace with wallpaper, pinned apps, folders, taskbar, Start Menu, and floating Control Center. Each app runs on its own Android virtual display with `--flex-display`-style live resizing, half/quarter edge snapping, double-click maximize, `Alt+Shift+Arrow` keyboard snap shortcuts, remembered per-app geometry, and right-click context menus on panes, title bars, desktop icons, folders, and taskbar items.

| Control Center Flyout | Apps Start Menu |
| :---: | :---: |
| <img src="docs/screenshots/desktop-control-center.png" alt="Desktop Mode Control Center flyout with Quick Settings toggles, Brightness, 4-stream Volume bars, Media controls, and Notifications" width="100%"> | <img src="docs/screenshots/desktop-start-menu.png" alt="Desktop Mode Start Menu showing 21 Android apps with real icons, Quick Launch bar, search input, and battery footer" width="100%"> |
| Toggle **Wi-Fi, Bluetooth, Mobile data, Airplane mode, Location, DND, Auto-rotate, and Auto brightness**; adjust **Brightness** and per-stream **Media / Ring / Notification / Alarm** volume; control media playback; act on or dismiss live notifications. | Launch or pin installed apps with **real Android launcher icons and labels**, filter instantly, toggle system apps, jump straight to **Phone screen** or **Phone desktop (DeX)**, and monitor battery state from the footer. |

#### Desktop Tab (Workspace + Live Side Panel)

Prefer keeping your device sidebar and live phone feed visible? The **Desktop** tab embeds the same desktop surface, 2×2 folder grids, taskbar, and consolidated **Display / Wallpaper** menus alongside the live **App Windows**, **Media & Keys**, **Quick Settings**, **4-Stream Volume**, and **Notifications** side panel.

<p align="center">
  <img src="docs/screenshots/desktop-tab.png" alt="DroiDiorD Desktop tab showing app icons, 2x2 Workspace folder, taskbar, and side panel with Quick Settings, Brightness, 4-stream Volume bars, and Notifications" width="100%">
</p>

---

### Mirror Workspace & Rich Device Telemetry

The **Mirror** tab exposes the full `scrcpy 5.0.1` option surface generated from a single typed schema — searchable, grouped, with advanced flags hidden until toggled, device-detected encoders/displays/cameras/apps, presets, history, automatic start-failure fallback ladder (saved per device), and a live CLI command preview with `.bat`/`.sh` export.

The collapsible **Device Sidebar** (`Ctrl+B`) provides live `adb track-devices` updates, local emulator/AVD/WSA detection and headless AVD start/stop, Wi-Fi pairing (IP, pairing code, native QR code, LAN mDNS scan, USB → Wi-Fi), per-device nicknames and overrides, **rich battery telemetry** (charge %, temperature, AC/USB/Wireless plug state, voltage, health, technology), and two-way clipboard actions.

<p align="center">
  <img src="docs/screenshots/mirror-workspace.png" alt="DroiDiorD Mirror tab showing live device telemetry, presets, scrcpy 5.0.1 schema-driven controls, and live CLI preview" width="100%">
</p>

---

### Command Palette (`Ctrl+K`) & Context Menus

Jump to any tab, start/stop mirroring, snap or arrange windows, launch the connection doctor, open Downloads/Screenshots, switch devices, or toggle any of the **10 themes** without touching the mouse. Every command displays its icon and shortcut hint.

<p align="center">
  <img src="docs/screenshots/command-palette.png" alt="DroiDiorD Command Palette opened over the Mirror workspace" width="100%">
</p>

---

### Apps Manager & Per-App Controls

Auto-loads installed packages with **real Android icons and launcher names** sorted ahead of internal overlays. Open any app in its own virtual-display window, mirror with `--start-app`, **Record in window** (`--record=<path>`), pin to desktop/taskbar, toggle **per-app audio mute** (`cmd appops set <pkg> PLAY_AUDIO ignore|allow`), launch on phone, force-stop, clear data, or uninstall.

<p align="center">
  <img src="docs/screenshots/apps-manager.png" alt="DroiDiorD Apps Manager showing 18 Android launcher apps with real icons and Window, Mirror, Pin, Mute, and overflow controls" width="100%">
</p>

---

### Virtualized File Browser & Transfer Queue

Browse device storage cleanly with GPUI's virtualized `uniform_list` (handles thousands of files without capping), Quick Folder jump menu, live filename filter, breadcrumbs, folder creation, rename, guarded delete, drag-and-drop push, and a tracked transfer queue with real-time progress and cancel.

<p align="center">
  <img src="docs/screenshots/files-browser.png" alt="DroiDiorD Files tab browsing /sdcard/Download with Quick folders menu, filter input, file sizes, and row actions" width="100%">
</p>

---

### Multi-Device Wall

Select multiple online devices to preview live screen captures, tile & mirror all at once, broadcast navigation/media/volume/power keys, run batch screenshots/APK installs/pushes, or execute a single `adb shell` command across every selected device.

<p align="center">
  <img src="docs/screenshots/device-wall.png" alt="DroiDiorD Device Wall showing live Android 15 screenshot preview, broadcast controls, and batch shell" width="100%">
</p>

---

### 10 Themes, Updates & Connection Doctor

Switch between **10 curated themes** with live mini window-preview swatches (`AMOLED Black`, `Ultraviolet`, `Emerald Matrix`, `Solar Amber`, `Deep Ocean`, `Cyber Rose`, `Dracula Dark`, `Desert Teal`, `Fluent Mica`, `Monochrome Pro`). Built-in **Diagnostics Doctor** checks `scrcpy` (3.3.4 security floor), `adb` & Platform Tools (36.0.2 floor, blocking 36.0.1), `adb` server port `5037`, data folder writability, and every connected device's authorization state — both in Settings and via `droidiord --doctor`.

| 10 Themes, Tools & Update Lanes | Connection Doctor & Diagnostics Console |
| :---: | :---: |
| <img src="docs/screenshots/settings-themes-doctor.png" alt="DroiDiorD Settings tab displaying 10 mini-preview theme swatches and scrcpy/adb management" width="100%"> | <img src="docs/screenshots/settings-doctor.png" alt="DroiDiorD Diagnostics Console with green Connection Doctor checks for scrcpy 5.0.1, Platform Tools 37.0.1, port 5037, data folder, and connected device" width="100%"> |

---

## How DroiDiorD Compares

Based on source reviews and published documentation in [`docs/ANDROID-DEX-GAP.md`](docs/ANDROID-DEX-GAP.md) and [`docs/REFERENCES.md`](docs/REFERENCES.md). (`Android-Dex` is closed-source, so its column reflects published docs/releases only.)

| Capability | **DroiDiorD** | Android-Dex | scrcpy CLI | escrcpy | QtScrcpy | Samsung DeX |
|---|:---:|:---:|:---:|:---:|:---:|:---:|
| Open source | **Yes (Apache-2.0)** | No (closed) | Yes | Yes | Yes | No (proprietary) |
| Runtime / UI | **Rust + GPUI (native)** | Flutter + JAR/APK | C + SDL | Electron + Vue | C++ + Qt | Android OS |
| Works on any Android 5.0+ device (no root) | **Yes** | Yes | Yes | Yes | Yes | Galaxy only |
| Per-app virtual-display desktop inside one window | **Yes (built-in engine)** | Yes (`SetParent`) | Separate windows | Separate windows | No | Yes (own OS) |
| Half & quarter snapping + `Alt+Shift+Arrow` | **Yes** | Partial | OS only | OS only | No | Yes |
| Zero-deploy baseline (no APK required) | **Yes** | No (JAR+APK boot) | Yes | Yes | Yes | N/A |
| Real app icons & labels | **Yes (3.6 KB `app_process` jar)** | Yes (JAR) | No | Partial | No | Yes |
| Quick settings + 4-stream volume + battery volts/health | **Yes (ADB, no APK)** | Yes (JAR/APK) | No | No | No | Yes |
| Live notification replies / dismiss / Share to PC | **Optional APK (`DUMP`-gated)** | Required APK | No | No | No | Yes |
| Full `scrcpy 5.x` schema UI + presets + fallback ladder | **Yes** | Partial | CLI flags | Partial | Partial | No |
| Per-window recording (`--record`) & instant PNG capture | **Yes** | Yes | CLI flag | Partial | Partial | Yes |
| Multi-device wall + broadcast keys & batch shell | **Yes** | Partial | Manual | Partial | Group control | No |
| Virtualized file manager + tracked push queue | **Yes** | Yes | Drag-drop | Yes | No | Yes |
| Connection doctor (`--doctor`) + Platform-Tools policy | **Yes** | No | No | Partial | No | No |
| Wireless QR pairing + mDNS + headless AVD start | **Yes** | Partial | Manual | Yes | Manual | Wireless DeX |
| Ed25519-signed update lanes + rollback | **Yes** | Auto-update | No | Yes | No | OS updates |
| Gaming keymapper (WASD / FPS mouse lock) | *Planned* | Yes | No | No | **Yes** | No |
| Audio inside embedded panes | *Via `scrcpy.exe` today* | Yes | Yes | Yes | Yes | Yes |
| Platforms | **Windows** *(Linux/macOS planned)* | Win / Mac / Linux | Win / Mac / Linux | Win / Mac / Linux | Win / Mac / Linux | Galaxy / Win |

---

## 3-Tier Device Architecture

DroiDiorD never forces an APK onto your phone to mirror or manage it. Each tier is strictly additive:

| Tier | What runs on Android | Installed? | Unlocks |
|---|---|:---:|---|
| **0 — Plain ADB & scrcpy** | Built-in `scrcpy-server` (pushed per session) + shell commands | **No** | Mirroring, Desktop Mode panes, File Manager & push queue, Quick Settings, **4-stream volume**, rich battery telemetry, Media controls, notification polling, per-app mute, Device Wall. |
| **1 — Helper JAR** (`3.6 KB`) | `android/helper` (`deskhelper.Icons`) via `app_process`, deleted after run | **No** | Real launcher app icons and localized app names cached per device in `<data>/icons/<serial>/`. |
| **2 — Optional Companion APK v6** (`20.9 KB`) | `android/companion` (`deskhelper.companion`), **no launcher icon, no sockets, no open ports**; PC commands gated by `android.permission.DUMP` | Optional (1-click) | Live notification push, action buttons, inline reply, dismiss, media cover artwork, **Send to PC** share-sheet target, Quick Settings **Clipboard to PC** tile, reliable background PC → Phone clipboard writes. |

---

## Keyboard Shortcuts

### Global Windows Hotkeys *(work anywhere, even when minimized)*

| Shortcut | Action |
|---|---|
| `Ctrl+Alt+Shift+D` | Show / bring main window to front |
| `Ctrl+Alt+Shift+M` | Start or stop mirroring the selected device |
| `Ctrl+Alt+Shift+S` | Save a screenshot of the selected device |

### App & Desktop Mode Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl+K` / `Ctrl+Shift+P` | Open Command Palette |
| `Ctrl+Shift+D` | Toggle Desktop Mode |
| `Alt+`` ` `` | Cycle to next desktop window |
| `Alt+Shift+←` / `Alt+Shift+→` | Snap front desktop window left / right |
| `Alt+Shift+↑` | Maximize front desktop window |
| `Alt+Shift+↓` | Restore or minimize front desktop window |
| `Ctrl+Shift+M` / `Ctrl+Shift+X` | Start / stop mirroring |
| `Ctrl+Shift+S` | Take screenshot |
| `Ctrl+B` | Toggle device sidebar |
| `Ctrl+1`–`6` | Switch tabs (Mirror, Desktop, Apps, Files, Device wall, Settings) |
| `Ctrl+`` ` `` | Toggle log dock |
| `Ctrl+,` | Open Settings |
| `Esc` | Close active overlay, menu, palette, or dialog |

*(Inside `scrcpy` windows, all standard `MOD+*` shortcuts apply — listed in **Settings › Keyboard shortcuts**.)*

---

## Quick Start & CLI Modes

```sh
cargo xtask setup      # checks rustup, installs scrcpy + adb into data dir, sets git hook
cargo run              # builds and launches DroiDiorD
```

The toolchain is pinned to a dated nightly (`rust-toolchain.toml`); `rustup` installs it automatically on the first `cargo` invocation.

### CLI Flags

```sh
droidiord --doctor     # read-only environment, scrcpy/adb policy, port 5037 & device check
droidiord --install    # per-user install (no admin) into %LOCALAPPDATA%\Programs\DroiDiorD
droidiord --uninstall  # removes the per-user install (verified against install record)
```

---

## Updates & Release Lanes

| Lane | What it ships |
|---|---|
| **Stable** | Releases cut by hand (recommended). |
| **Weekly** | Newest Dev build, once a week. |
| **Nightly** | Newest Dev build, once a day. |
| **Dev** | Every commit that passed all CI gates. |

Plain `cargo build` binaries report as **local builds** and never self-update. Lane builds verify both the manifest **SHA-256** and a **minisign Ed25519 signature** compiled into the binary before staging, swap via a helper copy, and roll back automatically from `.previous/` if startup fails.

---

## Repository Tools

```sh
cargo xtask gate                      # rules check, fmt --check, clippy -D warnings, tests
cargo xtask helper                    # rebuild embedded helper.jar (requires Android SDK)
cargo xtask companion                 # rebuild embedded companion.apk (requires Android SDK)
cargo xtask release --lane dev        # build, zip, SHA-256, sign, manifest in target/release-out/
cargo xtask release-keygen <folder>   # generate a signing key (keep outside the repo)
cargo xtask install-dev               # install a local release build for the current user
cargo xtask repos                     # fetch & fast-forward ../repos reference projects
```

---

## Layout

```text
apps/droidiord            GPUI desktop app (the only crate that depends on GPUI)
crates/droidiord-core     adb, scrcpy schema/args, dex, quick settings, files, notifications,
                          media, companion/helper bridges, discovery, emulator, storage — no UI
crates/droidiord-mirror   built-in scrcpy-server protocol client & Media Foundation decoder — no UI
crates/droidiord-update   lanes, signed manifests, verification, staging, swap/rollback — no UI
crates/brand              centralized product identity, paths, env prefix, and generated .ico
android/helper            zero-install app_process icon & label extractor (helper.jar)
android/companion         optional DUMP-gated notification/share/clipboard/media APK (companion.apk)
xtask                     gate, rules verification, SDK asset builds, release packaging
docs/screenshots          real showcase captures from the running Windows app
docs/PLAN.md              architecture decisions, dated progress log, and roadmap
docs/ANDROID-DEX-GAP.md   47-row comparison against closed-source Android-Dex
docs/REFERENCES.md        lessons learned from 60+ open-source reference projects
```

---

## Status & Roadmap

Active development, currently **Windows-first** with **163 passing unit tests**. Next major milestones tracked in [`docs/PLAN.md`](docs/PLAN.md):

- Audio playback directly inside built-in Desktop Mode panes (today audio streams via `scrcpy.exe`).
- Linux & macOS windowing/build lanes.
- QtScrcpy-compatible gaming keymapper and synchronized multi-device tap/swipe.
- Dedicated virtualized logcat tab.
- Release signing key generation and automated GitHub Releases publishing.

---

## Standing on Open Source

DroiDiorD is built on and inspired by the open-source Android mirroring ecosystem — especially [scrcpy](https://github.com/Genymobile/scrcpy), [gpui-kit](https://github.com/longbridge/gpui-kit), and lessons studied across dozens of community tools (`zenlink`, `handset`, `Droidsmith`, `linkandroid`, `another`, `SCRCPY-Studio`, `DX-Manager`, `tv-remote`, `QtScrcpy`, `escrcpy`, and more). Full notes and citations live in [`docs/REFERENCES.md`](docs/REFERENCES.md) and [`docs/ANDROID-DEX-GAP.md`](docs/ANDROID-DEX-GAP.md).

Licensed under the [Apache License, Version 2.0](LICENSE).
