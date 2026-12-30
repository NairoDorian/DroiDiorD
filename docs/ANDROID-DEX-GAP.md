# Android-Dex vs DroiDiorD: feature gap

> **Historical baseline (2026-12-21).** Many items marked `no` or `partial` below have since shipped
> (built-in WASAPI audio, MCP server, Work Profile apps, Ghost click-through mode, gaming keymapper,
> touch macros, live logcat viewer, scrolling screenshots, SAR virtual microphone). See
> [`../README.md`](../README.md) and [`PLAN.md`](PLAN.md) for current status.

Dated 2026-12-21. Android-Dex (Shrey113, closed source, Flutter host + `androiddex.jar` run through
`app_process` + `AndroidDex.apk` companion) publishes only docs, screenshots and release notes, so
every Android-Dex row below rests on that documentation, not on code. DroiDiorD rows were checked
against the source in this repository on the same date.

Path prefixes used below:

- `AD/` = `../repos/Android-Dex/`; `ADM` = `../repos/Adb-Device-Manager-2/README.md`;
  `ASC` = `../repos/App-Scrcpy/README.md` (same author).
- `DEEP` = `../docs/analysis/ANDROID_DEX_COMPLETE_RELEASES_AND_TECH_DEEPDIVE.md` (our copy of the
  Android-Dex and ADM release notes); `ANA` = `../docs/analysis/Android-Dex.md`.
- `core/` = `crates/droidiord-core/src/`; `ui/` = `apps/droidiord/src/ui/`; `app.rs` =
  `apps/droidiord/src/app.rs`.
- Control message ids are scrcpy's `ControlMessage.TYPE_*`
  (`../repos/scrcpy/server/src/main/java/com/genymobile/scrcpy/control/ControlMessage.java:10-32`;
  the local tree is tagged v5.1 and keeps the 5.0.1 ids 0-22).

"Route" says how DroiDiorD can do it without root and, where possible, without a companion APK.

## 1. Feature matrix

### Desktop shell

| # | Android-Dex feature | Evidence | DroiDiorD | Route |
|---|---|---|---|---|
| 1 | Desktop home screen with wallpaper | AD/README.md:37-38, AD/doc/ARCHITECTURE.md:42 | yes: `ui/desktop.rs:321`, wallpaper from phone `ui/desktop.rs:151` | - |
| 2 | App dashboard / drawer | AD/README.md:42-44 | yes: start menu `ui/desktop.rs:674`, `core/apps.rs:69` | - |
| 3 | Real app icons in drawer and taskbar | AD/Data/App_list.png | no: initials badges `core/desktop.rs:249` | Push a small dex and run it with `app_process` (the scrcpy-server model, nothing installed) to dump `PackageManager.getApplicationIcon` as PNG; or `pm path <pkg>`, pull `base.apk`, decode the launcher icon on the PC. |
| 4 | System helper apps hidden from launcher ("Boot Menu") | DEEP:65 (v1.2) | partial: system toggle `core/apps.rs:69` | `cmd package query-activities -a android.intent.action.MAIN -c android.intent.category.LAUNCHER` lists only launchable apps. |
| 5 | Taskbar with running apps | AD/doc/ARCHITECTURE.md:42 | yes: `ui/desktop.rs:773` | - |
| 6 | Taskbar thumbnails / Recents panel (`WindowThumbnailService`) | ANA:93, DEEP:55 (#159) | no | `DwmRegisterThumbnail` on each scrcpy HWND (live, GPU-side); fallback `adb exec-out screencap -d <id> -p`, the id taken from scrcpy's log `New display: WxH/dpi (id=N)` (`NewDisplayCapture.java:256`). |
| 7 | Boot screen with staged progress | AD/doc/BOOT_FLOW.md:22-39 | n/a: nothing is deployed to the phone | - |

### Windows

| # | Android-Dex feature | Evidence | DroiDiorD | Route |
|---|---|---|---|---|
| 8 | One app per virtual display, desktop DPI | DEEP:36-37, ANA:33 | yes: `core/dex.rs:180-256` (`--new-display=WxH/dpi --start-app`), `auto_dpi` `core/dex.rs:153` | - |
| 9 | App windows embedded in the host frame (`SetParent`) | AD/doc/MODULES.md:207-213, ANA:33 | partial: separate top-level `scrcpy.exe` windows placed by `core/dex_wm.rs` | Own scrcpy-server client: video socket, decode, draw into GPUI; or keep top-level windows (they get Win11 Snap and Alt-Tab for free). |
| 10 | Live resize changes the display size | DEEP:50, DEEP:68 | yes: `--flex-display` `core/dex.rs:217`; scrcpy's client sends RESIZE_DISPLAY (21) (`../repos/scrcpy/app/src/screen.c:405`) | In an own client: debounce, send 21, then RESET_VIDEO (17). |
| 11 | Window geometry saved per app | DEEP:69 (v1.1) | no: tile placement only `core/dex.rs:166` | On close read `GetWindowRect` for the pid, store per serial+package, replay with `--window-x/-y/-width/-height`. |
| 12 | Snapping, minimize to dock, focus and Z-order | DEEP:70 | partial: grid / side-by-side / cascade / show desktop `core/dex.rs:451-457`; focus, minimize `core/dex.rs:442-447`, buttons `ui/desktop.rs:887-912` | Add half/quarter tiles to `core/dex_wm.rs:161`. |
| 13 | Fullscreen (Ctrl+F, Esc) | AD/README.md:65-66 | yes: scrcpy MOD+f per window, `--fullscreen` `core/dex.rs:226` | - |
| 14 | Force-stop / close app | AD/doc/ARCHITECTURE.md:80 | yes: `core/apps.rs:77`, `core/dex.rs:390` | - |
| 15 | Global show/hide hotkey (Ctrl+Alt+Up/Down) | AD/README.md:67 | no (`docs/PLAN.md:51`) | `RegisterHotKey` on the backend runtime thread (AGENTS.md rule 6). |
| 16 | Device switcher hotkey (Ctrl+Alt+Left/Right) | AD/README.md:68 | partial: picker `ui/sidebar.rs:41`, no hotkey | Same hotkey thread; focus that device's windows. |
| 17 | Customizable hotkeys | DEEP:71 | no: fixed list `ui/settings.rs:42-48` | Key table in the store. |
| 18 | Performance profiles Fast / Balanced / High quality | DEEP:72, DEEP:83 | partial: form factors `core/dex.rs:34`, codec/fps/hwdec per launch `core/dex.rs:208-216`, mirror presets `core/presets.rs` | Three DeX presets mapping to `-b`, `--max-fps`, `--video-codec`, `--max-size`. |
| 19 | Loading overlay that waits for the first frame | DEEP:53 (#139, #173) | no: the window simply appears | Wait for the HWND (`core/dex_wm.rs:77`) and the `New display` log line; on timeout offer relaunch with H.264. |

### Device state and companion-APK features

| # | Android-Dex feature | Evidence | DroiDiorD | Route |
|---|---|---|---|---|
| 20 | Battery: level, charging, temp, voltage, current, health, technology, plug | AD/doc/DATA_MODEL.md:23-36 | partial: level, status, temp, charging `core/device.rs:75-79`, `ui/sidebar.rs:464` | `dumpsys battery` already holds voltage, health, technology, plugged; current from `cat /sys/class/power_supply/battery/current_now` where readable. |
| 21 | Device state and toggles: Wi-Fi + SSID, Bluetooth + name, mobile data, airplane, mute, rotation lock, location, torch | AD/doc/DATA_MODEL.md:55-68, AD/doc/ARCHITECTURE.md:123 | no | Read `settings get global wifi_on / bluetooth_on / airplane_mode_on / mobile_data`, `settings get system accelerometer_rotation`, `settings get secure location_mode`, `dumpsys bluetooth_manager`. Set `svc wifi|data enable|disable`, `cmd bluetooth_manager enable|disable`, `cmd connectivity airplane-mode enable|disable` (Android 11+), `settings put system accelerometer_rotation 0|1`, `cmd location set-location-enabled true|false`. SSID may be redacted. Torch has no shell route outside camera mode (msg 18 needs `--video-source=camera`). Open the panel with msg 6 EXPAND_SETTINGS_PANEL. |
| 22 | Per-stream volume (music, ring, notification, alarm) with levels | AD/doc/DATA_MODEL.md:40-51, AD/doc/ARCHITECTURE.md:78, DEEP:111 | partial: blind Vol-/Mute/Vol+ keys `ui/desktop.rs:998-1001` | `cmd media_session volume --stream <n> --get` / `--set <v>`; levels from `dumpsys audio`. |
| 23 | Screen wake / sleep | AD/doc/ARCHITECTURE.md:81 | yes: WAKEUP/SLEEP `core/device.rs:24-25`, `--turn-screen-off` `core/dex.rs:229` | msg 10 SET_DISPLAY_POWER in an own client. |
| 24 | Device metadata (model, Android, SDK) | DEEP:97 | yes: `core/device.rs:75-84` | - |
| 25 | Notification mirroring with action buttons | AD/doc/ARCHITECTURE.md:120, DEEP:61-63 | no | Poll `dumpsys notification --noredact` every 2-3 s (package, `android.title`, `android.text`, post time), diff, show a Windows toast and a panel. Click opens the app (`monkey -p <pkg> 1` or msg 16 START_APP) or msg 5 EXPAND_NOTIFICATION_PANEL. Action buttons and inline reply need a NotificationListener, so an optional APK tier. |
| 26 | Media Island: art, title, artist, state, scrubber, volume | DEEP:79, AD/README.md:46-48 | partial: blind prev/play/next keys `ui/desktop.rs:985-992` | `dumpsys media_session` gives package, state, position and metadata description (title, artist, album). Control with `cmd media_session dispatch play-pause|next|previous` or keys 85/87/88. Artwork and seeking need an APK. |
| 27 | Calls, SMS, contacts, call log | DEEP:88, DEEP:93, ADM:75-77, ADM:93-94 | no | `content query --uri content://com.android.contacts/data/phones`, `content://call_log/calls`, `content://sms/inbox` (shell permission varies by Android version, check per device). Dial `am start -a android.intent.action.CALL -d tel:<n>`; answer/hang up keys 5/6; SMS composer `am start -a android.intent.action.SENDTO -d sms:<n> --es sms_body <t>`. |
| 28 | Permission status report | AD/doc/DATA_MODEL.md:72-79 | n/a: no companion | - |

### Files, clipboard, recording, audio, input

| # | Android-Dex feature | Evidence | DroiDiorD | Route |
|---|---|---|---|---|
| 29 | File manager: browse, copy, share | DEEP:59 (v1.2), ADM:90-91 | partial: drop to push / install `app.rs:1279`, `core/device.rs:63-68` | `adb shell ls -la` / `stat -c`, `adb pull`, `adb push`, then msg 22 SCAN_FILE or `am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file://<path>`. |
| 30 | Transfer queue with progress and resume | DEEP:96 (v0.6) | partial: one-shot push | Queue in core, parse adb's percent output, resume by skipping files whose remote size matches. |
| 31 | Clipboard sync | inherited from scrcpy windows (AD/doc/scrcpy.md is the bundled scrcpy README) | yes: automatic in each scrcpy window; manual pull/push `core/device.rs:163-204`, `ui/sidebar.rs:499` | msgs 8/9 in an own client. |
| 32 | One-click screen and per-window recording (Taskbar, Quick Settings, Record) | DEEP:60 (v1.2) | partial: mirror only `ui/mirror.rs:204` | Add `--record=<file>` to `core/dex.rs` `build_args`. |
| 33 | Audio on the PC | AD/README.md:10, ADM:68 | yes, one stream per device; extra DeX windows get `--no-audio` `core/dex.rs:314-327`, `:232` | - |
| 34 | Per-app audio toggle | AD/README.md:10, ADM:137-139 | no | scrcpy has no per-app capture; mute one app on the device with `cmd appops set <pkg> PLAY_AUDIO ignore` (`allow` to undo), keep the one playback stream. Verify per Android version. |
| 35 | Keyboard and mouse forwarding, smart key routing | DEEP:55 (#146), DEEP:92 | yes: `--keyboard=uhid` `core/dex.rs:236`, mouse by scrcpy | - |
| 36 | Gaming keymapper: tap spots, WASD stick, FPS mouse lock, right-click ADS, swipe skills, macros, per-game profiles | AD/README.md:72-84 | no: Keymap Studio not ported (`docs/PLAN.md:49`) | A second scrcpy-server session with `video=false audio=false control=true display_id=<n>` and our own control socket; msg 2 INJECT_TOUCH_EVENT with distinct pointer ids for multi-touch. Android-Dex uses an AccessibilityService instead (DEEP:77). Gyro emulation needs an APK: skip. |

### Connection, devices, platforms

| # | Android-Dex feature | Evidence | DroiDiorD | Route |
|---|---|---|---|---|
| 37 | USB and Wi-Fi ADB, IP entry | ANA:108, AD/download.html:482 (requirements) | yes, plus QR pairing and mDNS: `core/discovery.rs:142`, `:169`, `ui/sidebar.rs:168` | - |
| 38 | Device picker, several devices at once, aliases | AD/doc/ARCHITECTURE.md:44, DEEP:54 (#144), DEEP:89 | yes: `ui/sidebar.rs:41`, device wall `ui/wall.rs`, nickname `ui/sidebar.rs:426` | - |
| 39 | USB authorization detection | DEEP:93 | yes: `ui/sidebar.rs:53` | - |
| 40 | Two-phase reconnect watchdog with frozen-desktop overlay | AD/doc/RECONNECTION.md:34-60 | partial: `core/reconnect.rs` restarts the mirror within 60 s; DeX windows are not relaunched | Remember open `DexLaunch` values per serial and relaunch them; `adb connect <ip>` for Wi-Fi devices. |
| 41 | Phone's own desktop launcher on a virtual display | DEEP:82 (v0.9), ADM:72 | yes: `core/dex.rs:371` | - |
| 42 | Camera view, APK installer | ADM:73-74 | yes: `core/schema.rs:377`, `core/device.rs:63` | - |
| 43 | Windows, Linux and macOS builds | AD/README.md:27-29, AD/download.html:482 | partial: Windows only; CI `../.github/workflows/droidiord-ci.yml:17`; window manager is a no-op stub elsewhere `core/dex_wm.rs:137` | GPUI runs on Linux and macOS; placement needs per-OS code or in-window video. |
| 44 | Hardware decoding (D3D11, NVDEC, VideoToolbox, VA-API) | AD/download.html:482 | yes: scrcpy `--hwdec` `core/dex.rs:208` | - |
| 45 | Non-ADB streaming (MediaProjection + Accessibility) | ASC:25-41, DEEP:123 | no | Needs an APK by design; out of scope. |
| 46 | Bluetooth audio from phone to PC | ADM:105 | no | Windows `AudioPlaybackConnection` (A2DP sink, Windows 10 2004+), no phone APK. Low priority. |
| 47 | Local-only, no telemetry | AD/SECURITY.md | yes: network only for update and binary downloads (`app.rs:699`) | - |

DroiDiorD already has things Android-Dex does not document: in-app updater with lanes
(`crates/droidiord-update`, `ui/settings.rs:215`), the full scrcpy option surface for mirroring
(`core/schema.rs`), desktop folders and pins (`core/desktop.rs:181`), QR/mDNS pairing, a
multi-device wall with broadcast keys and shell (`ui/wall.rs`), backups, and open source.

## 2. Top 15 to build next

| Rank | Feature | Approach | Size |
|---|---|---|---|
| 1 | Notification center + Windows toasts (#25) | Poll `dumpsys notification --noredact`, diff by key, toast new ones, click opens the app. | M |
| 2 | Media Island (#26) | Parse `dumpsys media_session` every 1-2 s; buttons send `cmd media_session dispatch`. | M |
| 3 | Quick settings panel (#20-22) | `settings get/put`, `svc`, `cmd connectivity`, `cmd location`, per-stream `cmd media_session volume`, full `dumpsys battery`. | M |
| 4 | Per-app window geometry (#11) | `GetWindowRect` on exit, store per serial+package, replay as `--window-*` flags. | S |
| 5 | DeX windows survive reconnect (#40) | Keep the `DexLaunch` list per serial in `core/reconnect.rs`, relaunch on return. | S |
| 6 | Global hotkeys (#15-17) | `RegisterHotKey` on the backend thread: show/hide, device switch, user-defined launches. | S |
| 7 | Taskbar live thumbnails (#6) | `DwmRegisterThumbnail` from the scrcpy HWND into a taskbar hover popup. | M |
| 8 | Per-window recording (#32) | `--record=<Videos>/<app>-<time>.mp4` in `build_args`, toggled from the taskbar menu. | S |
| 9 | DeX performance profiles (#18) | Fast / Balanced / Quality presets over bitrate, fps, codec, max size. | S |
| 10 | File manager + transfer queue (#29-30) | `ls`/`stat` browse, `pull`/`push` queue with progress, SCAN_FILE (22) after push. | M |
| 11 | Real app icons (#3) | `app_process` helper dumping launcher icons as PNG, cached per package+versionCode. | M |
| 12 | Per-app audio mute (#34) | `cmd appops set <pkg> PLAY_AUDIO ignore|allow` from the taskbar menu. | S |
| 13 | Own scrcpy-server client (#9, #10, #19) | Video into GPUI; 21 then 17 on resize; 16 START_APP to open an app on an existing display; first-frame gate. | L |
| 14 | Gaming keymapper (#36) | Control-only server session on display N, multi-touch via msg 2, port Keymap Studio profiles. | L |
| 15 | Linux build (#43) | CI lane, X11 placement or wait for in-window video from rank 13. | L |

Left out on purpose: calls/SMS (#27, permission varies, little desktop value), non-ADB streaming
(#45), torch and gyro (APK-only), Bluetooth A2DP sink (#46).

## 3. Android-Dex bugs and limits to avoid

| Issue (source) | What went wrong | What DroiDiorD does / should do |
|---|---|---|
| Qualcomm encoder stall on resize, #103 (DEEP:50; `../docs/repos-sync-and-updates-review.md:272`) | RESIZE_DISPLAY alone stalls some Qualcomm encoders; sending RESET_VIDEO (17) right after un-stalls them. | Exposed today: scrcpy's client sends 21 on flex resize (`screen.c:405`) but 17 only on MOD+Shift+R (`input_manager.c:549`). Document MOD+Shift+R now; in an own client debounce about 120 ms and always follow 21 with 17. |
| MediaCodec 4096 px limit, #132/#133 (DEEP:51) | An aspect multiplier pushed widths to 4185 px: black screen, broken phone gestures. | `sanitize_dimensions` clamps to 320-3840 x 320-2160 and to even sizes (`core/dex.rs:146-150`). Never multiply aspect ratios; note the 2160 cap also clips tall portrait windows. Flex resizes bypass it, so an own client must clamp too. |
| One UI `display_ime_policy=local` SecurityException, #153 (DEEP:52) | Passing `--display-ime-policy=local` on Samsung One UI virtual displays throws. | Handled: omitted when `ro.build.version.oneui` is set (`core/dex.rs:197`, `:259`). |
| Spurious Back key at session start, #154 (DEEP:52) | A stray BACK closed or confused the app just launched. | Never inject keys while a window starts; DroiDiorD sends none today. |
| First-frame race and blind 6 s overlay, #139/#173 (DEEP:53) | The frame listener was attached after decoder start and missed fast first frames; the overlay hid after 6 s even with no frame. | When in-window video lands: subscribe before start, hide the overlay only on a real frame, then offer an H.264 / software-decode retry. |
| Multi-device resize and persistence crashes, #144 (DEEP:54) | Window state keyed too loosely across devices. | Key geometry and sessions by serial + package (+ display id). |
| Taskbar preview maximize state inverted, #159 (DEEP:55) | Own flag drifted from the real window state. | Read state from Win32 (`IsZoomed`, `IsIconic`) instead of caching it. |
| Linux bundled libraries leaking into child `adb`/`scrcpy`, #158/#170/#174/#176 (DEEP:56) | `LD_LIBRARY_PATH` from the bundle broke host binaries. | On a Linux build, clear the bundle's library path in `process::scrcpy_command`. |
| Notification and media listeners dropping, v1.2 (DEEP:61-63) | Long-lived WebSocket listeners died on connection hiccups and needed auto-refresh. | Polling `dumpsys` has no socket to lose; re-arm polling after reconnect. |
| Boot depends on two 15 s handshakes (AD/doc/BOOT_FLOW.md:36-37) | JAR and APK must both connect before the desktop unlocks. | Keep the zero-deploy start; any helper (icons) must be optional and lazy. |
| macOS "app is damaged" (AD/download.html:566) | Unsigned build blocked by Gatekeeper. | Sign and notarize if a macOS build ever ships. |
