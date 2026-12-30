# DroiDiorD plan

Started 2026-12-11.

## Decisions

- **UI**: GPUI through `gpui-kit = "=1.2.0"` only (official `gpui 0.3.0` + `gpui-component 1.2.0`). Pinned
  exactly; GPUI moves only with gpui-kit (NodeVibeCode D-13).
- **Layering**: `droidiord-core`, `droidiord-update`, `droidiord-mirror`, and `brand` (all UI-free) below `apps/droidiord` (GPUI).
- **One root view** (`DroidApp`) whose render code is split across `ui/*` modules; child entities only
  for kit text inputs. The backend owns a 2-thread tokio runtime (`Core::spawn`); the UI awaits its
  `JoinHandle`s from GPUI tasks and drains one `CoreEvent` channel (replaces Tauri events).
- **Storage**: SQLite (rusqlite) with numbered migrations; backups are one JSON file.
- **Tools**: still the official `scrcpy` + `adb`, installed into the per-user data folder and
  checked against the release's `SHA256SUMS`; scrcpy below 3.3.4 is flagged (CVE-2025-34449).
- **Updates** (NodeVibeCode D-78/D-82): lanes `dev`, `nightly`, `weekly`, `stable` + `local-build`;
  one `<lane>.json` per lane on GitHub Releases (tag `lane-<lane>`, Stable on "latest"); SHA-256 +
  minisign Ed25519 signature whose trusted comment names file, lane, commit and time; staged unpack;
  helper copy swaps files with `.previous/` rollback after a 15 s start watch; outcome shown next start.
- **Install**: per-user, no admin: `%LOCALAPPDATA%\Programs\DroiDiorD`, Start menu shortcut,
  Settings › Apps entry, `--uninstall`.
- **Goal (2026-12-21)**: the best open-source Samsung DeX alternative. The closest product,
  Android-Dex (Shrey113), is closed source; `docs/ANDROID-DEX-GAP.md` lists its 47 features and
  where DroiDiorD stands. No root, and no companion APK unless a feature truly needs one.
- **Built-in mirror engine (2026-12-21)**: `crates/droidiord-mirror` (no UI) speaks the scrcpy
  protocol itself: pushes the installed `scrcpy-server`, `adb forward` tunnel, video + control
  sockets, Media Foundation H.264 decode to BGRA (GPUI's `RenderImage` order on Windows), every
  control message the desktop needs (tests ported from upstream's byte tests). The app draws
  frames in its own windows (`apps/droidiord/src/phone_window.rs`); app windows run on a
  `new_display` with `flex_display`, and resizing the window resizes the display
  (`ResizeDisplay` then `ResetVideo`, 250 ms settle, sides capped at 4096). `droidiord-mirror` also
  includes built-in 48 kHz stereo WASAPI raw PCM audio (`src/audio.rs`); `scrcpy.exe` remains the
  engine for the classic mirror, recording, and dedicated Audio / Mic streaming.
- **The name is temporary (2026-12-22)**: every name-derived identity comes from `crates/brand`;
  see `docs/RENAME.md`.

## Status (2026-12-30)

| Part | State |
|---|---|
| `droidiord-mirror` | Protocol, decoder, session, and built-in 48 kHz WASAPI audio with drift resampling, decoder parking, stall watchdog, and clean socket teardown. |
| Built-in windows | `PhoneWindow`s and Desktop Mode panes: touch/keys/wheel/pinch zoom, clipboard, OCR (`Alt+C`/`Alt+R`), gaming keymapper (`Alt+K`), touch macro recorder/replay, Ghost click-through mode (`Ctrl+Alt+Shift+G`), screen-off, always-on-top & opacity. |
| Audio / Mic & SAR | Dedicated `scrcpy` audio streaming tab (`Tab::Audio`, `Ctrl+6`) + pinned, bundled `Synchronous Audio Router v0.14.0` MSI for Windows x64 offline install, live rename, DSP (gain/gate/mute), and 16-segment peak/RMS VU meter. |
| Gates & deps | `nightly-2026-12-30`, `gpui-kit =1.2.0` (`gpui 0.3.0`), `windows 0.101.0`, `tray-icon 0.29.0`, `scrcpy 5.2`. |

## Status (2026-12-22, historical baseline)

| Part | State |
|---|---|
| `droidiord-mirror` | Protocol, decoder, session: 20 tests (byte layouts, NV12 conversion, opening the Media Foundation decoder, decoder feed). Phase A done: control socket gets TCP_NODELAY; one server jar per session (the server's cleanup deletes its own jar at start, so a shared path broke windows opened together); forward and jar removed on every failure path; stop waits 1 s off the UI thread before killing adb; decoder rebuilt on error (3 tries), frames dropped until a key frame or new config, `ResetVideo` sent to get one; config prepended to every stream start; `SCAN_FILE` (22). **Never run against a device yet.** |
| Built-in windows | "Mirror in app window" (Mirror tab) and "In app" (Apps tab) open `PhoneWindow`s. Input: left drag = touch, right = Back, middle = Home, wheel, keys (text for printable keys, keycodes otherwise), clipboard from the device. **Untested on a device.** |
| `brand` | Name, slug, env prefix, repo, previous names; data folder adopted after a rename. |
| Gates | Green on 2026-12-22: 102 tests. |

## Status (2026-12-11)

| Part | State |
|---|---|
| `droidiord-core` | Done, 64 tests. |
| `droidiord-update` | Done, 17 tests. |
| `apps/droidiord` | Builds and runs; screenshots checked for Mirror and Settings. scrcpy + adb install from the app verified end to end (5.0.1). Device-dependent flows not yet exercised against a phone. |
| `xtask` | setup, gate, release, release-keygen, release-sign, install-dev, repos, bump. |
| Gates | `cargo fmt --check`, `cargo clippy --workspace --all-targets -D warnings`, `cargo test --workspace`: green. |
| Release key | None yet: `crates/droidiord-update/release-keys.pub` is empty, so update installs are refused by design until `cargo xtask release-keygen` runs. |
| CI lanes | `.github/workflows/ci.yml` and `lanes.yml` (moved into this repository 2026-12-22); publishing runs only when the repository variable `DROIDIORD_PUBLISH` is `true`. Releases must live in a public repository (default `NairoDorian/DroiDiorD`) for installed apps to download them. |

## Roadmap (2026-12-22)

Device testing is deferred by the owner: a real phone (and later an emulator) will be connected
later, so new device code is written against upstream sources and the research notes, with unit
tests for every parser and message. Each phase ends with `cargo xtask gate` green.

**A. Built-in engine hardening** (no device needed) — done 2026-12-22, gate green (105 tests)
1. Review `droidiord-mirror/src/session.rs` against `docs/research/MIRROR-ENGINE-NOTES.md`
   (dummy byte only on the first socket, 64-byte name, codec id, socket order video then control).
2. Decoder recovery: on a decode error rebuild the decoder, replay the last config packet, drop
   frames until a key frame. Prepend config to key frames as scrcpy 5.1 does.
3. Add `SCAN_FILE` (22) to `proto` (used after pushing media files).

**B. DeX desktop on the built-in engine** — done 2026-12-22
1. Registry of open built-in windows in `DroidApp` (serial, package, label, window handle): the
   Desktop taskbar lists them, clicking focuses, closing stops the session.
2. Setting "App window engine: built-in / scrcpy.exe" (default built-in); the Desktop, Apps and
   start menu launch paths honour it.
3. Remember each app window's size per package; reopen windows after a reconnect.
4. "Running on this display": parse `dumpsys activity activities` (`Display #N` blocks).

**C. Phone integration without an APK** (new core module per feature, polled over adb) — done 2026-12-22
1. Notification center: `dumpsys notification --noredact` parser (see `another`), new-item toasts,
   "Open" launches the app in a built-in window.
2. Media island: `dumpsys media_session` parser (package, state, title, artist); controls by media
   keycodes; volume by `cmd media_session volume --stream 3 --set N`.
3. Quick settings: Wi-Fi, mobile data, Bluetooth, airplane, rotation, location, DND, brightness,
   volume, each read with `settings get` / `dumpsys` and set with `svc` / `cmd` / `settings put`.
4. File manager: `ls -la` parser, browse, pull, push queue with progress, delete, rename.

**D. Desktop polish**
1. Global hotkeys (`RegisterHotKey` on a backend thread with its own message loop; AGENTS.md rule 6) — done
   2026-12-22.
2. Fast / Balanced / Quality profiles for app windows (bit rate, fps) — done 2026-12-22.
3. Per-app audio mute (`cmd appops set <pkg> PLAY_AUDIO ignore`) — done 2026-12-22 (entry below).
4. scrcpy launch fallback ladder remembered per device (SCRCPY-Studio's idea) — done 2026-12-22 for
   the scrcpy mirror (entry below).
5. Virtual list for big folders in the Files tab — done 2026-12-22 (entry below).
6. Command palette (Ctrl+K): tabs, devices, quick actions — done 2026-12-22 (entry below).
7. Tray icon: show/hide, devices, quit — done 2026-12-22 on Windows (entry below).

**E. Later**
- D3D11 zero-copy NV12 decode & GPU conversion + oldest-first frame pacing.
- Keymap Studio (QtScrcpy JSON); phone-as-webcam (`IMFVirtualCamera`).
- Optional iOS 27+ support via pure-Rust `idevice` (MIT).
- Completed in 2026-12-30: built-in WASAPI audio with smooth ±0.5% drift resampling, synced wall tap, virtualized `uniform_list` live logcat viewer, scrolling screenshot stitcher, Ghost click-through mode (`Ctrl+Alt+Shift+G`), Work Profile / multi-user app picker, live FPS/resolution telemetry, local stdio MCP server (`--mcp [--readonly]`, 25 tools), off-screen decoder parking, automatic `SCAN_FILE` media indexing, built-in gaming keymapper (`Alt+K` + WASD/tap/swipe HUD), touch macro recorder + fleet replay, live CPU/RAM/mA profiler sparkline, broadcast clipboard & auto-refresh wall previews, `Ctrl+Alt+Shift+N` global device switcher, `scrcpy.exe` DeX auto-reconnect, Audio / Mic tab with pinned bundled SAR `v0.14.0` virtual mic driver, and `scrcpy 5.2` auto-update + custom path picker.

- adb host protocol instead of process spawns.

**Needs the owner**
- Real-device pass over every flow (classic mirror, built-in windows, DeX, wall, pairing).
- Release key (`cargo xtask release-keygen <folder outside the repo>`), public releases repository,
  `DROIDIORD_PUBLISH=true` and the `DROIDIORD_RELEASE_KEY` secret.

## Progress 2026-12-22 (after the Noodle study; plan phases 1 and 3)
- Safety: `--uninstall` only deletes a folder holding a valid install record (it deleted whatever folder
  the exe ran from); the scrcpy installer fails closed without SHA256SUMS; a database with a newer schema is
  refused unchanged and an older one is copied (`*.schemaN.bak`) before migrating; backups with a newer
  format are refused; scrcpy and mirror-server children join a kill-on-close Job Object (the adb server
  does not); session log files in `<data>/logs` (10 kept); crash.log gets a backtrace; release builds
  unwind and keep line tables.
- Gate: rules step (no GPUI in UI-free crates, no product-name literals outside `brand`; each check has a
  planted-violation test), `--locked`, `--no-fail-fast`, test floor (`MIN_TESTS` in xtask).
- Phone windows: window-level move/up listeners end every touch (also on window deactivation); no kit Root,
  so Tab reaches the phone; mirror events batched with one repaint; replaced wall previews released.
- Engine verified on an Android 15 emulator; see `docs/TESTING.md` (three fixes came from it).
- Gate green, 112 tests.

## Progress 2026-12-22 (plan phase 4: desktop on the built-in engine)
- Desktop setting "Built-in windows" (`DesktopShell::builtin_windows`, default on): Desktop grid, folders,
  taskbar and Apps "Window" open `PhoneWindow`s instead of scrcpy.exe windows. Off keeps the scrcpy path.
- Window registry: `DroidApp::app_windows` lists open built-in windows (filled through `phone_window::open`'s
  `on_open`, removed when the window's view is released). The side panel lists them with Show (activates the
  window) and close; "Close all" closes both kinds.
- Window size per app: a resize of an app's virtual display is stored in `dex_app_profiles`
  (`Store::set_app_size` / `app_size`), and the next launch with the same form factor reuses it.
- Reconnect: when a device comes back online, its ended built-in windows start a new session
  (`PhoneWindow::reconnect`). Seen on the emulator after `adb reconnect`: a new virtual display was created
  and the window kept showing frames.
- `droidiord_core::tasks`: tasks per display from `dumpsys activity activities` (fixture from the emulator).
- Found by running the real GUI against the emulator:
  - gpui-pre resolves the window of `WeakEntity::update_in` from the window that last rendered the entity.
    The taskbar read `PhoneWindow` state while rendering the main window, so the phone window's resize ran
    against the main window's size (the display became 2560x1464) and every phone frame repainted the main
    window. The taskbar now keeps its own `live` flag from `PhoneEvent::Live`; never read a phone window's
    entity from another window's render.
  - Without kit Root, `img().size_full()` drew the frame at its natural size (cropped). The screen and the
    picture now get explicit sizes from the viewport (the same geometry as `device_position`), and the window
    has a black background so the nav bar labels show.
- Gate green, 114 tests.

## Progress 2026-12-22 (plan phase 5, part 1: adb-only readers in core)
- `droidiord_core::files`: `list_dir` (`ls -la`, names with spaces, links, dirs first) and `sh_quote`.
- `droidiord_core::notifications`: current notifications from `dumpsys notification --noredact` (title, text,
  package, post time, ongoing, group headers left out). Read-only: adb cannot dismiss or act on them.
- `droidiord_core::media`: now playing from `dumpsys media_session` (package, state, title, artist).
- `cargo run -p droidiord-core --example probe -- <serial> [dir]` runs all of them; checked on the emulator.
- Not done yet: UI for these (notification panel, now playing, file browser with push + `ScanFile`), quick
  settings.
- Gate green, 119 tests.

## Progress 2026-12-22 (plan phase 5, part 2: UI for the readers)
- Desktop side panel: a Notifications card (newest 8, app label from the device's app list, post time,
  Refresh) and a "now playing" line in the Media & keys card (shown only when a session has a title).
  Both are read while the Desktop tab shows an online device, at most every 30 s (checked on the 10 s clock
  tick, device select and tab switch), and right after a play / next / previous key.
- Files tab: breadcrumbs, Up, Refresh, folders open on click, "Save to PC" per file, "Save folder to PC",
  "Copy files here…" (file picker) and files dropped on the window while the tab shows go into the folder
  shown (APKs are copied, not installed). Copies to the PC land in `Downloads/<app name>` and never
  overwrite (`name (1).ext`). Rows stop at 1000 (no virtual list yet).
- Core: `files::pull`, `join`, `parent`, `crumbs`, `human_size`, `free_path`; `paths::downloads_dir`.
- Checked on the emulator in the real GUI: two notifications listed; `/sdcard` listed; a folder opened; a file
  named with a space saved twice (second copy got ` (1)`). Not checked: drop and picker push (no way to post
  an OLE drop), now playing (the emulator plays nothing).
- No media scan after a push: on the Android 15 emulator a PNG pushed to `/sdcard/Pictures` was in
  MediaStore two seconds later without one. Older Android versions (before 11) may need a scan; not checked.
- Gate green, 121 tests.

## Progress 2026-12-22 (plan phase 5, part 3: quick settings without an APK)
- `droidiord_core::quick`: Wi-Fi, Bluetooth, mobile data (`svc`), airplane mode (`cmd connectivity`),
  location (`cmd location`), do not disturb (`cmd notification set_dnd`), auto-rotate and auto brightness
  (`settings put`), brightness, media volume. One adb call reads them all (`settings get` per key plus
  `cmd media_session volume --get`). Airplane and location need Android 11+.
- Every setter was run on the Android 15 emulator and changed the value the reader shows, and back.
- Desktop side panel: a Quick settings card (on = filled button, brightness −/+ in steps of 25 of 255),
  read with the notifications feed. A click shows the new state at once and re-reads after 2 s because
  `svc` / `cmd` return before the radio settles.
- Checked in the real GUI: the card shows the emulator's state; Auto-rotate on and off; brightness + set
  102 → 127. With the emulator busy (load 9) the first feed read took about 15 s.
- Gate green, 123 tests.
- Later the same day: the feed is polled on every tab (not only Desktop). Notifications that are new since
  the last read and not ongoing become PC toasts (at most 3 per read) and log-dock lines (source "phone").
  Not checked in the GUI: the emulator was stopped by the low-memory reaper before a toast was seen.
  Gate green, 124 tests.

## Progress 2026-12-22 (phone helper jar: tier 1 of the companion plan)
- Survey of what the reference projects run on the phone: `docs/research/COMPANION-NOTES.md`.
- Tiers, from that survey:
  0. Plain adb (done: files, notifications by polling, now playing, quick settings).
  1. A helper jar run with `app_process` as the shell user, nothing installed. Can do clipboard, input,
     audio capture, app list with labels and sizes, accessibility-tree dumps, app icons.
  2. An optional companion APK, installed from the app, for what needs Android services: live
     notifications with reply / dismiss (`NotificationListenerService`), media artwork, "Share to PC",
     a quick settings tile, camera / mic. Its PC-only entry points get `android:permission="DUMP"`;
     `WRITE_SECURE_SETTINGS` by `pm grant` after a signature check. Started 2026-12-22 (entry below).
- Tier 1 started: `android/helper/src/deskhelper/Icons.java` draws every launcher app's icon to PNG.
  `cargo xtask helper` builds it with the Android SDK (javac `--release 11`, d8 `--min-api 21`) into
  `crates/droidiord-core/assets/helper.jar` (3 KB, embedded with `include_bytes!`, so building the app
  needs no SDK). `droidiord_core::helper::fetch_icons` pushes it to `/data/local/tmp`, runs it, pulls the
  PNGs into `<data>/icons/<serial>` and removes its files from the phone.
- The app shows the real icons (desktop grid, folders, taskbar, Apps tab, notifications) and keeps the
  colour badge when there is none. Cached icons show at once; fresh ones are drawn once per run per device.
- Checked on the Android 15 emulator: 18 of 18 launcher apps drawn, the desktop shows them. First try drew
  2 of 18: `AdaptiveIconDrawable` needs `ActivityThread.mInitialApplication`, now filled.
- Gate green, 125 tests.
- Real app names: the same helper run writes `labels.tsv` (`package<TAB>launcher label`) next to the
  icons. `helper::label_apps` swaps the guessed names (`humanize_package_label`) for these in
  `apps::list_installed` and again when a fresh helper run lands. Apps the phone names (the ones with a
  launcher entry) sort first: on the emulator, 18 real apps ahead of 223 overlay and service packages.
- Checked on the emulator: Apps tab shows "YouTube", "YT Music", "Voice Search" with their icons, first.
  Notification feed checked live: two `cmd notification post` messages each gave a `[phone]` log line on
  the next poll. The toast itself was not caught on a screenshot (it closes after a few seconds).
- Gate green, 126 tests.

## Progress 2026-12-22 (companion app: tier 2 started)
- `android/companion`: a 13 KB APK with no activity and no launcher icon. It holds a
  `NotificationListenerService` (`Listener`) and a receiver (`Commands`) guarded by
  `android.permission.DUMP`, which the adb shell holds and apps cannot get. The PC calls it with
  `am broadcast -f 32 -n deskhelper.companion/.Commands -a list|dismiss|action|reply` and reads the answer from
  the broadcast result (code 1 + JSON, or 0 + an error). No socket, no port, nothing other apps can reach.
- The package id `deskhelper.companion` is neutral (survives the rename); the label comes from `brand::NAME`.
- `cargo xtask companion` builds it without Gradle: aapt2 link (manifest only), javac + d8, the dex appended with
  the `zip` crate, zipalign, apksigner. Signed with a per-machine dev key made by keytool in
  `<data>/companion-dev.jks` (outside the repository; needs `JAVA_HOME`). The APK is committed in
  `crates/droidiord-core/assets/` and embedded like the helper jar. zipalign prints "header mismatch"
  warnings for the appended entry; apksigner verifies (v2 + v3) and Android installs it.
- `droidiord_core::companion`: `install` (`adb install -r`; on a signature or version clash it uninstalls and
  installs again, the app keeps no data), then `cmd notification allow_listener` turns notification access on
  with no tap on the phone. `read_notifications`, `dismiss`, `press`, `reply`, `uninstall`, `VERSION`.
- Android 15 hides "sensitive" notification text and button titles from listeners ("Sensitive notification
  content hidden"; an SMS counted). `dumpsys notification --noredact` still shows them, so the companion's list
  is merged with dumpsys by key: text and titles from dumpsys, keys and reply fields from the companion. The
  dumpsys parser now also reads the `actions={` block.
- UI: the Notifications card offers "Install companion"; once active, each notification shows its buttons
  ("Reply…" opens a text box), and Dismiss for the ones that can be swiped away; "Remove companion" uninstalls.
  When the companion fails (access turned off), it says so with a Repair button and dumpsys stands in.
- Checked on the Android 15 emulator through the GUI: install, reply to an SMS, Mark as read, Dismiss.
- Gate green, 131 tests.
- Next for the companion: live push instead of the 30 s poll (done 2026-12-22, entry below), media artwork, "Share to PC", clipboard without focus tricks. A release key for the companion once releases
  ship it.

## Progress 2026-12-22 (roadmap C4: delete, rename, new folder in the Files tab)
- `droidiord_core::files`: `delete` (`rm -rf`; refuses `/`, top-level folders such as `/sdcard`, and paths with
  `.` or `..`), `rename` (same folder, never replaces an entry), `make_dir`. Names are trimmed and may not be
  empty, `.`, `..` or contain `/`. A taken name gives "<name> already exists in this folder".
- Files tab: "New folder" in the toolbar; Rename and Delete on every row. Delete asks first with a native dialog
  ("… and everything in it will be gone" for folders). Folder rows open on click, so the row buttons stop it.
- Checked on the Android 15 emulator through the GUI: rename a folder, the name-clash error, delete a folder with
  files in it, create a folder with a space in its name.
- Gate green, 132 tests.
- Still open in C4: a push queue with progress (done later the same day, see below).

## Progress 2026-12-22 (roadmap D3: per-app mute)
- `droidiord_core::apps::set_muted` sets the PLAY_AUDIO app op: `ignore` to mute, `allow` to unmute.
  `list_installed` fills `InstalledApp::muted` from `cmd appops query-op PLAY_AUDIO ignore`.
- Checked on the Android 15 emulator with Chrome playing a ringtone: `dumpsys audio` shows the playing player go
  from `mutedState:none` to `mutedState:appOps` at once, and back with `allow`. Setting `default` instead of
  `allow` left the player muted, so unmuting always writes `allow`.
- Apps tab: a Mute / Unmute button on each app card; the state survives Refresh (read back from the phone).
- Gate green, 132 tests.

## Progress 2026-12-22 (roadmap D2: app window quality)
- `DesktopShell::quality` (`fast` | `balanced` | `quality`, default `balanced`) and `DesktopShell::stream()`:
  fast = 3 Mbps at 30 fps, balanced = 8 Mbps at the shell's fps (60), quality = 20 Mbps with no frame cap.
- Used by every app window: built-in windows (`MirrorOptions`), scrcpy.exe windows and the phone desktop
  (`DexLaunch::video_bit_rate`, new, emitted as `--video-bit-rate`). Before this, built-in windows ignored the
  shell's fps.
- Desktop toolbar: a select next to the codec.
- Checked on the emulator: with Fast picked, the server on the phone ran with `video_bit_rate=3000000 max_fps=30`.
- Gate green, 132 tests.

## Progress 2026-12-22 (roadmap D1: system-wide shortcuts)
- `droidiord_core::hotkeys`: Ctrl+Alt+Shift+D shows the main window, +M starts or stops mirroring the selected
  phone, +S saves a screenshot of it. `RegisterHotKey` with no window on a `hotkeys` thread that runs its own
  `GetMessageW` loop; presses arrive as `CoreEvent::Hotkey` (no Win32 call on the UI thread). Ctrl+Alt alone
  was avoided: it is AltGr on many keyboard layouts. A combination another program holds is skipped with a
  log line. Nothing happens off Windows.
- "Show" uses GPUI's `Window::activate_window`, which restores a minimized window.
- Settings › Keyboard shortcuts lists them.
- Checked with injected key presses: the minimized window came back to the front, a screenshot was saved,
  mirroring started and then stopped.
- Gate green, 133 tests.

## Progress 2026-12-22 (roadmap D4: start-failure fallback, remembered per device)
- `droidiord_core::fallback`: after a failed start the app relaunches one step safer. Audio encoder errors:
  AAC, then no audio. Video errors and unknown errors: the default encoder, H.264, 1280 px, 30 fps. An unknown
  error is first retried once unchanged. An unauthorized phone, a busy port and similar errors are not retried.
- A failed start is exit code 1, or exit code 2 within 10 s of the launch with a `[server] ERROR` line.
  scrcpy 5.0.1 reported an unknown video encoder once with code 2 and once with code 1. Before this change,
  code 2 started the 60 s reconnect.
- Only the current attempt's log lines are classified (lines after the previous exit line).
- The steps are saved into the device profile's overrides only after a session on them ran: it was stopped,
  ended normally or disconnected. New override fields: `maxSize`, `audioEnabled`. The Device profile card
  lists overrides that have no control there ("Also locked: …").
- New diagnosis: "Video encoder not found".
- Checked on the emulator: profile encoder `OMX.bogus.encoder` failed, the retry with the default encoder
  mirrored, and Stop saved it. A toast confirmed it, the override was cleared and the CLI no longer had
  the encoder.
- Not covered: desktop-mode app windows and the built-in engine.
- Gate green, 138 tests.

## Progress 2026-12-22 (own repository; companion live push)
- DroiDiorD is now its own repository, https://github.com/NairoDorian/DroiDiorD (public, Apache-2.0).
  The pre-commit hook runs the gate from the repository root.
  `.gitattributes` keeps LF line endings.
- Companion version 2: the notification listener also listens on the abstract socket
  `deskhelper.companion`. It accepts only uid 2000 (adb shell) and 0, and writes the line `changed` when a
  notification is posted or removed. No notification data goes over the socket.
- `companion::watch`: it first updates an older companion, then opens `adb forward tcp:0 localabstract:…`,
  connects and removes the forward. Each `changed` line becomes `CoreEvent::PhoneChanged`. The app batches
  pushes that arrive within 400 ms into one re-read. The 30 s poll stays: it is the fallback, and it also
  reads media and quick settings. A dropped connection is opened again by the next read that finds the
  companion active.
- A notification whose text changes under the same key (a new message in the same conversation) is now
  announced on the PC too. Before, only new keys were.
- Checked on the Android 15 emulator: the installed version 1 was updated to 2 on its own. One shell
  client was connected and no forward was left. Two SMS from the same number each showed a PC toast within
  3 s.
- Gate green, 138 tests.


## Progress 2026-12-22 (roadmap C4 done: copy queue with progress)
- Copies from the PC to the phone go through a queue: files dropped on the Files tab, "Copy files here…",
  and non-APK files from the Install APK / push file button (into the push target, else
  `/sdcard/Download`). One copy runs per device at a time. APKs still install at once, without the queue.
- `adb push` prints no progress when its output is not a terminal. `files::push_tracked` therefore polls
  the size on the phone every 700 ms (`find … -exec stat -c %s`) against the size measured on the PC. For a
  folder that already exists, the size it had before is subtracted. Percent stays below 100 until adb exits.
- The Files tab lists the device's copies with a bar, bytes copied, Cancel, and Clear once all are
  finished. Cancel kills adb. A cancelled copy is deleted only if nothing was at that path before; if the
  check failed, nothing is deleted.
- `device::push_file` was removed; its only caller now queues.
- Checked on the Android 15 emulator with a temporary test: a 300 MB file showed progress from 0 to 95 %, a
  folder with a subfolder arrived whole, and a copy cancelled after 1.5 s left no file behind. Not checked:
  the panel on screen (drag and drop cannot be scripted here).

## Progress 2026-12-22 (companion version 3: Send to PC)
- The companion has a "Send to PC" entry in the phone's share sheet (activity `Share`, SEND and
  SEND_MULTIPLE, any type). It copies what is shared into
  `Android/data/deskhelper.companion/files/shared/<time>/`. Each file is written as `.part`, then renamed.
  It then writes the line `shared` on the socket. Shared text becomes the file `.text`. A file name without
  an extension gets one from its MIME type. The phone shows a toast: sent, saved for later, or the error.
- `companion::take_shared` pulls every finished file into `Downloads/<app name>` on the PC, never
  overwriting. It reads `.text` and deletes each item on the phone once the PC has it. Share folders that
  are empty and older than a minute are removed. The app puts shared text on the PC clipboard and shows a
  toast. `watch` also takes what waited while no PC listened, right after it connects.
- The adb shell belongs to `ext_data_rw`, so it can read and delete in the companion's
  `Android/data` folder on Android 15 (checked on the emulator).
- Checked on the Android 15 emulator. The installed version 2 updated itself to 3. A shared link arrived
  on the PC clipboard. A shared image arrived in Downloads with its extension, and the phone copy was
  deleted. After the companion was reinstalled, the next poll reconnected the socket.
  Not checked: sharing from a real app's share sheet, and several files at once. `am start` from the shell
  cannot grant another app's MediaStore URIs, so the tests used `android.resource://` URIs.

## Progress 2026-12-22 (companion version 4: clipboard both ways)
- Phone to PC: a Quick Settings tile "Clipboard to PC" (`ClipTile`). A tap opens the `Share` activity for
  a moment. Android 10+ lets an app read the clipboard only while it has focus, so the activity reads it
  once it has focus. It sends the text through the Send to PC path, and the PC puts it on its clipboard.
  Installing or updating the companion adds the tile with `cmd statusbar add-tile`; the user can remove
  it.
- PC to phone: the companion's receiver has a `clip` command. Apps may set the clipboard from the
  background, and this command works with notification access off. The app's "send clipboard" button
  uses it first and falls back to the old adb tricks without the companion.
- Checked on the Android 15 emulator: version 3 updated itself to 4, and the tile was added. Text with an
  apostrophe went PC to phone with `clip`. `cmd statusbar click-tile` then brought it back to the PC
  clipboard. Not checked: a finger tap on the tile on a real phone, and Samsung One UI.

## Progress 2026-12-22 (companion version 5: media cover)
- The companion's receiver has a `media` command (`Media.java`). It reads the active media sessions
  through its notification access: the playing one, else the first with a title. It answers with the
  same fields as `media::MediaSession`. Titles keep their commas; the `dumpsys` reader splits them.
- The cover (the description's icon bitmap) is scaled to at most 256 px and saved as
  `files/art/<hash>.png`. The name comes from a 16×16 thumbnail of its pixels, so the PC copies each
  cover once. The PC keeps it in `<data>/art/<serial>/` and drops older covers.
- The feed asks the companion first wherever it was seen, and falls back to `dumpsys`. The Media card
  shows the cover in place of the app badge.
- `paths::device_dir` now names per-device cache folders (icons, art).
- Checked on the Android 15 emulator with a Chrome page that sets `navigator.mediaSession` metadata
  and artwork. Version 4 updated to 5, the card showed the cover, "Hello, World" and "The Band".
  Not checked: covers given only as a URI (`METADATA_KEY_ART_URI`), which the companion does not load,
  and real music apps.

## Progress 2026-12-22 (roadmap D5: virtual list in the Files tab)
- The Files tab draws its rows with GPUI's `uniform_list`, so only the rows in sight are built. The
  1000-row cap and its "Showing the first …" note are gone.
- Rows now set `w_full()`; inside a uniform list they otherwise shrink to their content.
- Checked on the Android 15 emulator with a folder of 3000 files: it opened and scrolled past row 1200.

## Progress 2026-12-22 (roadmap D6: command palette)
- Ctrl+K (also Ctrl+Shift+P) or the header's "Commands" button opens a palette built on
  gpui-component's `Command`. It filters as you type; Enter or a click runs the row; Escape clears the
  query, then closes.
- Groups: Actions (start/stop mirroring, screenshot, send files, clipboard both ways, refresh devices,
  Wi-Fi connect, show/hide logs), Devices (use or mirror/stop each online device; the selected one is
  checked), Tabs (go to each tab; the current one is checked). Rows that need a device are disabled
  without one. Rows bound to an existing action show its shortcut.
- Code: `apps/droidiord/src/ui/palette.rs`. Rows are rebuilt on every render; a row's group index and
  position map back to what it does.
- Checked in the app on the emulator: filtering to "Go to Files" and pressing Enter switched tabs,
  "Show logs" ran through its action, Escape closed the palette. The Ctrl+K key itself was not driven
  (posted test keys carry no modifier state).

## Progress 2026-12-22 (roadmap D7: tray icon)
- Windows: a tray icon (`tray-icon` 0.28 with its `muda` menus, as NodeVibeCode's Noodle uses it).
  Left click shows the window, or hides it when it is in front. The menu: Show/Hide window, a Mirror
  submenu with each online device (checked while it mirrors; a click starts or stops it), Quit.
- Clicks reach the app through a channel; the menu is diffed against the last state shown and synced
  on every render. Show and hide are `ShowWindow` calls run on the backend runtime, never inside a
  GPUI update (AGENTS.md rule 6). The system-wide "show app" shortcut also brings back a hidden window.
- Code: `apps/droidiord/src/tray.rs`; `dex_wm::set_shown` and `dex_wm::in_front` in core. Other OSes
  log "no tray icon" and run without one.
- Checked in the app: tray left clicks (posted to tray-icon's own window) hid and showed the main
  window four times in a row. Not checked: the right-click menu itself (Mirror, Quit), and a dark menu
  (Noodle's undocumented uxtheme ordinals were left out).

## Progress 2026-12-22 (release pipeline)
- Workflows live in this repository now: `.github/workflows/ci.yml` (the gate on pushes to main, pull
  requests and by hand) and `lanes.yml` (dev, nightly, weekly, stable). They had never run
  before. Actions are pinned to release commits: checkout v7.0.1, rust-cache v2.9.3.
- The lanes build without the key and sign in a step of their own; only that step reads the
  `DROIDIORD_RELEASE_KEY` secret, which `cargo xtask` takes from the environment as the key text (a
  key file path still works locally), so it never lands on disk. Publishing still needs the
  `DROIDIORD_PUBLISH` variable set to `true`; it defaults to this repository with the run's token.
- The version is `0.0.N`, N the commit's number (git's count to HEAD; `DROIDIORD_COMMIT_NUMBER`
  overrides it), stamped by `apps/droidiord/build.rs` and written into the lane manifest. The Cargo
  workspace version is 0.0.0 and is not shown. A stable tag must be `v0.0.N` of its own commit.
- Windows executable: icon (16 to 256 px) and version resource (product, publisher, file version)
  through `embed-resource`. The icon is drawn in code (`brand::icon_rgba`, now 4x4 supersampled) and
  written as an `.ico` at build time (`brand::icon_ico`), so the tray, window, taskbar and file share it.
- Checked: a debug build shows version 0.0.9, publisher and an embedded icon in its file properties.
  Not checked: the workflows on GitHub before this push; the lanes have never published.

## Progress 2026-12-22 (desktop mode: apps as windows inside one desktop)
- New mode (`apps/droidiord/src/ui/deskmode.rs`): "Desktop mode" in the Desktop tab, Ctrl+Shift+D or
  the command palette turns the main window into a full-screen desktop (wallpaper, icons, start menu,
  taskbar), the way Android-Dex's window becomes the desktop. Apps opened there become panes inside
  the window instead of separate OS windows: each on its own virtual display through the built-in
  engine, with a title bar (Back, minimize, maximize, close; double click maximizes), a resize grip,
  dragging, stacking (a click brings a pane to the front and gives it the keyboard) and a taskbar
  button per pane (click: front, or minimize when already in front). Exit returns to the normal
  layout and the window's previous size; the panes keep running and show again on the way back.
- `PhoneWindow` serves both cases: embedded, its screen size comes from the pane (`set_area`, which
  resizes the virtual display after the same 250 ms pause), input is relative to where the screen was
  painted (a canvas records the origin), and the navigation bar and window title are left to the pane.
- Performance: one GPUI surface for every app. Each pane is a cached view (`Entity::cached`), so a
  video frame re-renders its own pane; the desktop and the other panes are reused. Maximized panes
  follow the window; others are kept reachable after a size change. A device that comes back
  reconnects its panes as it does its windows.
- Checked on the emulator (debug build): Settings and Chrome open as panes and stream together;
  dragging the title bar moves a pane; the grip resized Settings and the app re-laid out to the new
  display; a tap inside opened "Network & internet"; the taskbar raised a covered pane and minimized
  the front one; maximize resized Chrome's display to the full desktop; Exit restored the window. No
  warnings in the session log; about 2.5% of one core with two idle panes.
- Not yet: the root view still renders once per frame of any pane (cheap with cached panes, not
  measured under a busy video); Tab and Shift+Tab stay with the kit's focus cycling inside panes;
  snapping to halves, pane positions remembered across runs, and audio.

## Progress 2026-12-22 (desktop mode: snapping, remembered panes, phone screen, Tab)
- Snapping: a title-bar drag that brings the pointer to the left or right edge snaps the pane to that
  half, the top edge maximizes; a tinted preview shows the target while dragging. A snapped pane comes
  loose after a 6 px drag, back at its own size and held at the same point. Maximize and double click
  use the same snap (`Snap::Full`), so a resized window keeps snapped panes filling their part.
- Each app's pane rectangle and snap are kept in the `desk_layout` setting (per package; the phone
  screen under `@screen`) on drag end, snap and close; the next pane of that app opens there.
- Opening an app that already has a pane brings that pane forward instead of starting a second session
  (a second virtual display would take the activity from the first).
- "Phone" on the taskbar mirrors the phone's own screen in a pane (one per device).
- Alt+` sends the front pane to the back and brings the next one forward.
- Tab and Shift+Tab reach the phone: the phone screen has its own key context (`PhoneScreen`) where
  the kit Root's Tab bindings are replaced by `NoAction`.
- Checked on the emulator (debug build): Settings snapped left and Chrome snapped right, each app
  re-laid out to its half; dragging Settings off the edge restored its size; closing and reopening
  Settings put it back at the same rectangle; the Phone pane streamed the home screen and taps landed
  at the right device coordinates; `dumpsys input` showed TAB key events on the Settings display.
- Not checked: Alt+` (the test tool sends no Alt combinations). A busy picture (a running stopwatch)
  cost noticeably more CPU in the debug build, most of it with the pane minimized, so frame decoding
  and conversion dominate over drawing; numbers were taken on a busy machine and are only rough.

## Progress 2026-12-22 (desktop mode stays windowed; hidden panes skip frame work)
- Desktop mode no longer switches the window to full screen; it fills the normal window, which
  keeps its title bar and size (owner's request: always windowed like a traditional app).
- A pane that nobody can see (minimized, wholly under another pane, or desktop mode left) tells its
  session so (`MirrorHandle::set_hidden`): frames are still decoded, so the stream stays in step,
  but are no longer converted to BGRA, published or uploaded. Shown again, the session asks for a
  key frame (`ResetVideo`) so a current picture arrives even on a still screen.
- `droidiord-mirror` is built with `opt-level = 3` in debug builds too, so local tests show the real
  per-frame conversion cost.
- Checked on the emulator (debug build): desktop mode inside the normal window; the Phone pane
  streamed, was minimized for over a minute and showed the phone again after a taskbar click; no
  warnings in the session log.
- Research on running Android without a phone (SDK emulator, WSA-Next, WSA community builds,
  apksim and others) is in `docs/research/NO-PHONE-ANDROID.md`, with an ordered plan.

## Progress 2026-12-22 (Android emulators and WSA on this PC)
- The device list now offers "Connect" for Android targets already running on this PC. At start,
  on Refresh and on a LAN scan, `discovery::local_targets` opens and closes one TCP socket on each
  default adb port: 58526 (Windows Subsystem for Android, including WSA-Next), 6520 (Google Play
  Games developer emulator), 16384 and 16416 (MuMu Player), 5555, 5557 and 5559 (BlueStacks,
  LDPlayer), 62001 (Nox) and 21503 (MEmu). Ports adb already lists (`127.0.0.1:port`,
  `localhost:port`, or an SDK emulator's `emulator-<port - 1>`) are skipped, so a running emulator
  never sees a stray connection.
- WSA-Next is only detected (`%ProgramFiles%\WSA-Next\WSA-Next.exe`). When it is installed but its
  adb port is closed, the device list says to run `WSA-Next developer-mode on` and press Refresh.
  The app never downloads or installs WSA-Next or any emulator.
- Emulators and loopback targets get a "PC" chip instead of "USB" or "Wi-Fi", and are not offered
  the USB-to-Wi-Fi switch.
- Checked on the SDK emulator (debug build) with a stand-in listener on port 6520: the offer
  appeared, `emulator-5554`'s port 5555 was not probed, Connect added `127.0.0.1:6520` (offline,
  as the stand-in speaks no adb), the offer then disappeared, and after the listener stopped a
  Refresh showed no offer. No real WSA, MuMu, BlueStacks or LDPlayer was tested.

## Progress 2026-12-22 (Android Virtual Devices from the device list; one-colour name)
- New `droidiord-core::emulator`: finds an Android SDK already on this PC (`ANDROID_HOME`,
  `ANDROID_SDK_ROOT`, then the Android Studio default folder), lists its AVDs
  (`emulator -list-avds`), starts one with `-no-window -no-audio -no-boot-anim` and shuts one down
  with `adb emu kill`. Nothing is downloaded or installed. A started emulator is tied to the app
  like a mirror, so quitting the app stops it; its output goes to `logs/emulator-<avd>.log`, and if
  it ends within 5 s the error shows its last line.
- `discovery::this_pc` gathers open emulator and WSA ports, stopped AVDs (running ones are matched
  by `adb emu avd name`) and WSA-Next. The device list shows each stopped AVD with Start, and an
  emulator row's ✕ shuts it down. The list is looked up again whenever adb's device set changes.
- The header shows the product name in one colour from `brand::NAME` (it was split into three
  hard-coded parts in two colours).
- Docs and code comments no longer describe the earlier Tauri app; the backup and database import
  code stays.
- Checked on the SDK emulator (debug build): ✕ shut `droid_test_35` down cleanly, the list then
  offered it with Start, Start booted it headless (about 50 s on this busy machine), the offer
  disappeared, and "Mirror in app window" showed its home screen. No warnings in the session log.

## Progress 2026-12-30 (reference-driven features, live visual QA, README showcase)
- **Per-stream volume controls** (`droidiord_core::quick::VolumeStream`, `ui/feed.rs`): Media (with mute
  toggle), Ring, Notification, and Alarm sliders/buttons in both the Desktop side panel and the Desktop
  Mode Control Center. Verified live on the Android 15 emulator (`Media 5/15`, `Ring 5/7`,
  `Notification 5/7`, `Alarm 6/7`).
- **Rich battery telemetry** (`droidiord_core::device::DeviceTelemetry`, `ui/sidebar.rs`): parses voltage
  (with µV normalization), health, technology, and plug state (`AC`/`USB`/`Wireless`/`Battery`).
- **Connection & Environment Doctor + Platform-Tools policy** (`droidiord_core::system`, `main.rs`
  `--doctor`, `ui/settings.rs` **Run Doctor**, `ui/palette.rs`): checks `scrcpy` (3.3.4 floor), `adb` &
  Platform Tools (36.0.2 floor, 36.0.1 blocked for Windows push/pull truncation), `127.0.0.1:5037`, data
  folder writability, and connected devices without killing the shared `adb` server. Auto-runs once on
  opening Settings.
- **Desktop Mode quarter-snapping, keyboard snaps & instant captures** (`ui/deskmode.rs`, `app.rs`,
  `phone_window.rs`, `dex.rs`, `ui/desktop.rs`, `ui/apps.rs`): added corner quarter-snapping
  (`TopLeft`/`TopRight`/`BottomLeft`/`BottomRight`), `Alt+Shift+Arrow` snap shortcuts, zero-overhead
  `PhoneWindow::save_screenshot_async` (reads `RenderImage::as_bytes(0)` only on click), `Rotate` /
  `Notifications` / `Reset video` buttons in `PhoneWindow`, and per-window recording
  (`DexLaunch::record_file` -> `--record=<path>`, "Record in window").
- **Real bugs found & fixed during live Android 15 emulator GUI screenshot QA**:
  - `main.rs` registered `gpui_kit::assets::Assets` (106 default icons) instead of `AllAssets`, leaving
    dozens of Lucide icons blank app-wide — switched to `AllAssets`.
  - `ui/deskmode.rs` called `.hover(...)` on a `Button` (`close`), which panicked on opening any Desktop
    Mode pane (`hover style already set` in `gpui-pre 0.3.16`) — wrapped in a plain `div().hover(...)`.
  - `ui/desktop.rs` folder icon 2×2 mini-grid wrapped vertically over the folder label (`icon/2 - 5`
    exceeded inner box width by 2 px) — changed to `(icon - 16.0) / 2.0` centered with `overflow_hidden`.
  - `ui/sidebar.rs` `Default preset` dropdown overflowed the Device Profile card — stacked vertically
    with `"None (current)"`.
  - `ui/desktop.rs` desktop toolbar clipped `Wallpaper`/side-panel toggle at `1360x820` — tightened to
    compact `xsmall` + `flex_wrap()`.
  - `app.rs` `load_tab_data` now auto-loads installed apps on first visit to the Apps tab.
- **README & showcase**: captured and visually inspected 11 real PNG screenshots in `docs/screenshots/`
  (Desktop Mode with live Android 15 Settings + home screen side by side, Control Center, Start Menu,
  Desktop tab, Mirror workspace, Command Palette, Apps Manager, Files browser, Device Wall, Settings
  themes, Diagnostics Doctor) and rewrote `README.md` with comparison matrix, 3-tier architecture,
  shortcuts, and CLI docs.

## Progress 2026-12-30 (Round 4 Android & iOS survey + zero-new-crate upgrades)
- **Research**: audited 30+ Nov–Dec 2026 Android desktop/DeX, `scrcpy v5.2`, audio/camera, OCR, MCP, and
  iPhone/iOS (`iOS 27+` CoreDevice `displayservice`/`UniversalHID`, AirPlay 2) repos via `gh api`; saved
  source-cited report in `docs/research/DEC-2026-ECOSYSTEM-SURVEY.md` and linked from `docs/REFERENCES.md`.
- **Built-in 48 kHz stereo WASAPI audio** (`droidiord-mirror/src/audio.rs`, `session.rs`, `phone_window.rs`,
  `ui/deskmode.rs`): bounded 60–250 ms whole-frame PCM jitter queue (`AudioJitterQueue`), per-device single
  audio holder (`has_audio_for`), mute toggles in `PhoneWindow` bar and pane context menu. Errors end only
  the audio thread without tearing down video/control.
- **In-process Windows WinRT OCR copy (`Alt+C`) with scroll-stitching** (`droidiord-core/src/ocr.rs`,
  `phone_window.rs`, `ui/deskmode.rs`): feeds `RenderImage::as_bytes(0)` BGRA8 directly into
  `OcrEngine::TryCreateFromUserProfileLanguages()` off the UI thread, merges overlapping scrolled captures
  within 30 s (`Alt+R` resets buffer), copies straight to clipboard.
- **Pinch-to-zoom, Screen-off, Always-on-top & Opacity** (`phone_window.rs`, `dex_wm.rs`, `ui/deskmode.rs`):
  `Ctrl+Wheel` 2-finger pinch synthesis (`POINTER_ID_GENERIC_FINGER` / `-1` with 300 ms idle lift),
  `SetDisplayPower` screen-off toggle, and standalone-window `HWND_TOPMOST` / `WS_EX_LAYERED` opacity
  dispatched off the UI thread via `core.spawn_blocking` (AGENTS.md rule 6).
- **Concurrent Device Wall fan-out + normalized Sync Tap** (`device.rs`, `ui/wall.rs`): upgraded broadcast
  keys, screenshots, and shell-on-all to concurrent `tokio::task::JoinSet` (order preserved); added
  `Sync tap` toggle mapping normalized preview clicks across heterogeneous device resolutions.
- **`scrcpy v5.2` flags & privacy-redacted diagnostics** (`scrcpy/mod.rs`, `schema.rs`, `parity.json`,
  `system.rs`, `ui/settings.rs`): added `--vd-name` and `--vd-desktop-mode` (suppressed when
  `--no-vd-system-decorations` is set), SDL3 `--render-driver` options (`direct3d11`/`direct3d12`/`vulkan`/
  `gpu`), and `redact_diagnostics` + **Copy redacted report** button next to **Run Doctor**.
- **Zero new Cargo crates** (`--locked` preserved): only enabled already-locked `windows = "0.62.2"` features.

## Progress 2026-12-30 (Round 4 Wave 2 — zero-new-crate upgrades)
- **Smooth clock-drift audio resampling (±0.5%)** (`droidiord-mirror/src/audio.rs`): upgraded
  `AudioJitterQueue` to stereo `[i16; 2]` frames with deadband (`±15%`) and proportional linear
  interpolation capped at `±0.5%` to eliminate clock-drift cracks while preserving whole-frame overflow
  protection.
- **Multi-user / Work Profile support** (`droidiord-core/src/apps.rs`, `ui/apps.rs`, `ui/desktop.rs`):
  parses `pm list users`, adds `list_installed_for_user` / `launch_for_user` / `force_stop_for_user`, and
  surfaces a **Profile** picker in the Apps tab whenever more than one Android user/profile exists.
- **Virtualized live `adb logcat` viewer** (`droidiord-core/src/logcat.rs`, `events.rs`, `ui/logs.rs`):
  isolated 20,000-line `LogcatBuffer` with O(1) warn/error counts, 80 ms batched `adb logcat -v threadtime`
  streaming (`kill_on_drop`), `App logs` | `Logcat` pill toggle, `uniform_list` fixed `22 px` rows,
  Start/Stop/Pause/Clear-device (`-c`)/Copy controls, min-level picker, and tag/message/PID search.
- **Vertical scrolling screenshot stitcher** (`droidiord-core/src/scroll_shot.rs`, `app.rs`, `ui/mirror.rs`,
  `ui/palette.rs`): captures up to 7 downward-scrolled PNGs, strips duplicate static top headers and bottom
  navigation bars, detects best vertical overlap via subsampled row SAD, stops early at end of scroll, and
  saves a single tall PNG via **Scroll shot** or the Command Palette.
- **Click-through Ghost mode + global escape hotkey** (`dex_wm.rs`, `hotkeys.rs`, `phone_window.rs`,
  `app.rs`, `tray.rs`): `WS_EX_LAYERED | WS_EX_TRANSPARENT` + topmost toggled off the UI thread
  (`core.spawn_blocking`), global `Ctrl+Alt+Shift+G` (`Hotkey::ExitGhost`), and **Exit Ghost mode** in the
  Windows tray menu.
- **Live FPS & resolution telemetry pill** (`phone_window.rs`, `ui/deskmode.rs`): rolling 1-second FPS
  counter emitted via `PhoneEvent::Stats` into standalone `PhoneWindow` bar and Desktop Mode pane title
  bars (zero cross-window entity reads).
- **Local stdio MCP server (`--mcp [--readonly]`)** (`droidiord-core/src/mcp.rs`, `main.rs`,
  `ui/settings.rs`): pure `std::io` + `serde_json` JSON-RPC 2.0 server (`2024-11-05`) with 12 read-only
  tools and 8 guarded mutating tools, pure-Rust RFC 4648 base64, `uiautomator` XML parser with normalized
  bounds, password/OTP/card redaction, payment/banking/lockscreen foreground safety guard, and **Copy MCP
  config** button in Settings › Diagnostics.

## Progress 2026-12-30 (Round 4 Wave 3 — zero-new-crate upgrades)
- **Off-screen decoder parking & automatic `SCAN_FILE` indexing** (`droidiord-mirror/src/session.rs`,
  `droidiord-core/src/files.rs`, `phone_window.rs`, `ui/files.rs`): drops the Media Foundation decoder
  after 3 s hidden while keeping the control socket open and caching SPS/PPS configs; sends `SCAN_FILE`
  (or `MEDIA_SCANNER_SCAN_FILE` broadcast) after pushing media files.
- **Built-in gaming keymapper + HUD overlay** (`droidiord-core/src/keymap.rs`, `phone_window.rs`,
  `ui/deskmode.rs`): 3 built-in profiles (MOBA / FPS / Platformer) with normalized 8-way WASD joystick,
  tap/swipe bindings, disjoint pointer IDs, `Alt+K` cycling, and translucent active-glow keycaps.
- **Touch macro recorder & fleet replay** (`droidiord-core/src/macros.rs`, `phone_window.rs`, `app.rs`,
  `ui/deskmode.rs`, `ui/wall.rs`): records normalized touches/keys with 25 ms move throttling, persists
  up to 25 macros in SQLite settings, replays locally via scrcpy control socket or across the Device Wall
  via concurrent `JoinSet`.
- **Live performance profiler HUD** (`droidiord-core/src/perf.rs`, `app.rs`, `ui/sidebar.rs`): 3 s
  opt-in polling of CPU %, RAM used/total MB, battery current mA, and optional app jank % with a 20-bar
  CPU sparkline in the Device sidebar.
- **Device Wall fleet upgrade** (`app.rs`, `ui/wall.rs`): in-flight-guarded 4 s auto-refresh previews,
  broadcast PC → Fleet clipboard push, and fleet macro replay picker.
- **Global next-device hotkey, window rects & DeX auto-reconnect** (`hotkeys.rs`, `dex_wm.rs`,
  `reconnect.rs`, `app.rs`, `ui/desktop.rs`): `Ctrl+Alt+Shift+N` (`Hotkey::NextDevice`), Win32
  `get_window_rect_pid`, and `ReconnectAction::RestartDex` to relaunch `scrcpy.exe` DeX windows after a
  drop.
- **MCP Wave 3 tools** (`droidiord-core/src/mcp.rs`): expanded to 23 total tools (14 read-only / 9
  guarded mutating) by adding `get_perf`, `list_macros`, and `play_macro`.

## Progress 2026-12-30 (Synchronous Audio Router Virtual Mic & Micpy Suite)
- **Pure-Rust user-mode SAR bridge** (`droidiord-core/src/mic/sar.rs`): talks to a user-installed
  `SynchronousAudioRouter.sys` driver over Win32 IOCTLs (`SAR_SET_BUFFER_LAYOUT`, `SAR_CREATE_ENDPOINT`,
  `SAR_WAIT_HANDLE_QUEUE`, `SAR_SEND_FORMAT_CHANGE_EVENT`) with zero GPL code vendored. Creates an
  internal `<brand> Loopback` render endpoint and a custom-named recording endpoint (up to 63 UTF-16
  code units), runs the 10 ms shared-memory ring-buffer transport loop (`timeBeginPeriod(1)`, channel
  remapping, late-generation checks), and supports **live renaming** (tears down old endpoint, creates
  the renamed endpoint, and re-routes the active mic stream PID seamlessly).
- **Windows per-app audio routing & WASAPI volume** (`droidiord-core/src/mic/{com,routing,volume}.rs`):
  enumerates active/all render & capture devices via `IMMDeviceEnumerator`, resolves SWD paths, routes
  only the mic `scrcpy` process via WinRT `AudioPolicyConfig` + `HKCU\...\DefaultEndpoint\scrcpy_0|1`
  (cleaned up on stream stop and `Core::shutdown`), controls live volume/mute via `ISimpleAudioVolume`,
  and launches Windows Volume Mixer (`ms-settings:apps-volume`).
- **Audio / Mic GPUI tab (`Tab::Audio`, `Ctrl+6`, Settings `Ctrl+7`)** (`apps/droidiord/src/ui/audio.rs`):
  full `Micpy` feature set including SAR driver status + download/re-check, custom virtual mic naming &
  live rename, detected Windows microphones strip, 4 latency presets (`10ms RAW`, `25ms Game`, `50ms Bal`,
  `120ms Hi-Fi`), all 11 `--audio-source` modes, codec/bitrate/buffer controls, all 6 stream switches,
  quick timestamped `--record` path generator, live WASAPI volume slider + mute, output device override,
  Windows Volume Mixer launcher, Command Palette actions, `--doctor` SAR check, and MCP tools
  `get_mic_status` (read-only) + `configure_mic` (mutating; 15 read-only / 25 total).

## Progress 2026-12-30 (SAR v0.14.0 Auto-Installer/DSP/VU Meter & scrcpy Auto-Update/Path Picker) *(SAR auto-update superseded by pinned/bundled model below)*
- **SAR v0.14.0 alignment & auto-installer** (`crates/droidiord-core/src/mic/sar_installer.rs`,
  `paths.rs`, `events.rs`): detects installed SAR version via Windows Uninstall registry, checks latest
  `eiz/SynchronousAudioRouter` release (`v0.14.0`, WHCP-signed, Secure Boot compatible, MIT Rust kernel
  driver), caches & verifies the official MSI against `SHA256SUMS.txt` (fail closed), stops any active
  `SarBridge` before upgrading, and launches `msiexec /i <msi> REQUIREADMINUSER=Any`. Removed deprecated
  `SAR_SEND_FORMAT_CHANGE_EVENT` (dropped in v0.14.0).
- **SAR transport DSP, format & live VU meter** (`crates/droidiord-core/src/mic/sar.rs`, `ui/audio.rs`):
  configurable `48 kHz` / `44.1 kHz` sample rate and stereo/mono recording endpoints, lock-free atomic
  **mic boost / gain (`0–200%` with smooth `tanh` soft-limiting)**, **noise gate (`0–100%`, 80 ms hold)**,
  immediate transport mute, live `Phone Audio In` / `Windows App Listening` activity LEDs, and a 16-segment
  peak/RMS VU meter driven by a lightweight 120 ms atomic UI ticker.
- **`scrcpy` auto-update checks & custom `.exe`/folder picker** (`scrcpy/mod.rs`, `binaries.rs`,
  `system.rs`, `ui/settings.rs`, `ui/mod.rs`): added `BinarySource` tags (`Custom path` / `Managed install`
  / `System PATH`), direct `scrcpy.exe` OR folder path resolution (with automatic sibling `adb.exe`
  lookup), native **Browse scrcpy…** / **Browse folder…** / **Reset** buttons, semver-aware
  `is_newer_version` (handles `5.2` vs `5.2.0`), startup update checks, opt-in **Auto-update managed
  scrcpy on start** toggle, and header **Update scrcpy** CTA.
- **Overall app polish** (`tray.rs`, `ui/mod.rs`, `ui/sidebar.rs`, `ui/palette.rs`, `mcp.rs`):
  header **Mic** status pill, system tray **Phone mic stream** toggle, sidebar right-click **Use as PC
  microphone**, Command Palette update/install commands, richer `--doctor` SAR version check, and
  enriched MCP `get_mic_status` (`sarInstalledVersion`, `scrcpyPath`, `scrcpySource`).

## Progress 2026-12-30 (Full Dependency, Toolchain & scrcpy 5.2 Upgrade)
- **Rust toolchain**: upgraded `rust-toolchain.toml` from `nightly-2026-12-11` (`rustc 1.102.0-nightly`)
  to `nightly-2026-12-30` (`rustc 1.103.0-nightly`).
- **All direct & transitive crates updated to latest**: `gpui-kit 1.2.0` (official `gpui 0.3.0` replacing
  `gpui-pre 0.3.16`), `windows 0.101.0`, `tray-icon 0.29.0`, `mdns-sd 0.23.1`, `tokio 1.55.1`,
  `reqwest 0.13.6`, `zip 9.10.1`, `flate2 1.2.0`, `tar 0.4.47`, `rand 0.10.5`, `serde 1.0.230`,
  `serde_json 1.0.157`, `anyhow 1.0.105`, `thiserror 2.0.27`, `tracing 0.1.45`,
  `tracing-subscriber 0.3.24`, `chrono 0.4.46`, plus 184 transitive packages refreshed in `Cargo.lock`.
- **Compatibility fix**: updated `HSTRING::to_string()` → `HSTRING::to_string_lossy()` in
  `crates/droidiord-core/src/ocr.rs` for `windows-strings 0.101.0`, and updated `[profile.dev.package]`
  specs in `Cargo.toml` from `gpui-pre*` to official `gpui*` crates.
- **Managed tools**: upgraded local `scrcpy` to **`5.2`** (SHA-256 verified against `SHA256SUMS.txt`).

## Progress 2026-12-30 (Pinned Bundled SAR v0.14.0 & Maintainer-Only Upstream Check)
- **Single pinned & bundled SAR driver** (`crates/droidiord-core/src/mic/sar_installer.rs`,
  `crates/droidiord-update/src/install.rs`, `xtask/src/main.rs`): pinned `v0.14.0`
  (`SynchronousAudioRouter-0.14.0.433-x64.msi`, SHA-256 verified) and packed it at
  `drivers/SynchronousAudioRouter-0.14.0.433-x64.msi` in Windows x64 releases and `cargo xtask install-dev`.
  `install_from` copies and rotates `drivers/*.msi` in `.previous/drivers/`.
- **Offline install & zero user-facing SAR update checks** (`events.rs`, `app.rs`, `ui/audio.rs`,
  `ui/settings.rs`, `ui/mod.rs`, `ui/palette.rs`, `mcp.rs`, `system.rs`): renamed `SarDownload` →
  `SarInstall`, replaced `SarUpdate`/`check_sar_update()` with offline `SarInstallStatus`/`local_sar_status()`,
  and kept user-facing update checks focused exclusively on `scrcpy` (+ custom path picker). Dev builds
  without `drivers/` download the exact pinned MSI into the per-user cache.
- **Maintainer-only tracking**: added `cargo xtask deps [--strict]` (also called advisory from
  `cargo xtask bump`) and weekly `.github/workflows/deps-check.yml` so maintainers spot new SAR releases
  without interrupting end users.

## Progress 2026-12-30 (Full Audit, Bug/Leak Fixes, Rustdoc, Workflows & Hygiene Pass)
- **Mirror & update fixes**: RAII COM guard + silent-frame flush + clamped jitter target in
  `droidiord-mirror/src/audio.rs`; audio socket teardown, parked-feed P-frame guard, and hidden-pane
  watchdog guard in `session.rs`; `refresh_registration()` + `.previous.<pid>` fallback + cross-platform
  test paths in `droidiord-update`.
- **Core fixes & security hardening**: RAII COM guard in `ocr.rs`; SAR register alignment/bounds checks,
  `endpoint_count` cap, modulo `old_pos`, and stereo-to-mono i32 averaging in `mic/sar.rs`;
  `MIC_STREAM_GEN` cancellation race guard and format-aware bridge reuse in `mic/mod.rs`; 30 s chunk
  timeouts and rename retry in `binaries.rs`/`sar_installer.rs`; quote-aware XML tag scanner, fail-closed
  multi-display foreground safety check, case-insensitive logcat level parsing, finite numeric guards,
  and non-blocking stdio in `mcp.rs`; scroll-stitcher `last_bottom_bar` & blank-top fixes in
  `scroll_shot.rs`; `plan_replay` (`NaN`, long-press, orphan UP, key delay) in `macros.rs`; opposing
  stick lift in `keymap.rs`; `Override size:` preference in `device.rs`; plus `system.rs`, `discovery.rs`,
  `adb.rs`, `files.rs`, `reconnect.rs`, `dex_wm.rs`, `dex.rs`, `session.rs`, and dead-code/rustdoc cleanup.
- **UI & app shell fixes**: fixed `PhoneWindow` overlay z-order (drawn above video frame) and mute
  restoration on reconnect; fixed Command Palette sidebar double-toggle and desktop-mode focus steal;
  fixed Audio / Mic auto-load (`audio_env_loaded`), inverted Peak/RMS VU meter, live `mic_serial` display,
  and `SliderEvent::Release` persistence; fixed taskbar `"Focus window"` duplicate launches, floating
  taskbar work area, focused pane 2 px stripe overflow, Escape dismissal, Settings duplicate shortcuts,
  Device Wall letterboxed Sync tap mapping, and desktop-mode online guard.
- **Tooling, workflows & docs**: removed unused `sha2` from `xtask`, raised `MIN_TESTS`, bailed on unknown
  `xtask` commands, fixed Windows `core.hooksPath` case sensitivity, hardened `.github/workflows/deps-check.yml`,
  removed `cargo build` from `lanes.yml`'s `Sign` step, updated `.gitignore`/`.gitattributes`/configs/docs,
  normalized CRLF→LF, removed empty `assets/`, and redacted local paths from research notes.
