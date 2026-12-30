# What DroiDiorD learned from the reference projects

Studied 2026-12-11. All clones live in `../../repos/` (shallow; `cargo xtask repos` updates them).
Paths below are relative to that folder.

## Version facts

- Upstream scrcpy in `scrcpy/` is **5.0.1** (`scrcpy/meson.build:2`); control message types run 0–22.
- gpui-kit 0.13 pinned GPUI 0.3 (`gpui-pre 0.3.16`) at the 2026-12-11 baseline; as of 2026-12-30, the workspace runs **`gpui-kit 1.2.0`** (official **`gpui 0.3.0`**). Sentinel, tv-assistant and LogAnalysis use gpui 0.2.2, rarebox_next gpui-pre 0.3.6, Argus gpui-kit 0.12 — their GPUI calls need translating.
- The scrcpy protocol changed at v4: the frame size moved from the codec header into a SESSION packet.

## The twelve lessons, ranked

1. **Pin the scrcpy-server version** (it rejects mismatches), embed it with a SHA-256 test, and
   enforce the **3.3.4 security floor** (CVE-2025-34449, UHID_OUTPUT overflow).
   `zenlink/ZenshiroDev/crates/zenlink-android/src/scrcpy.rs:1-31`, `Droidsmith/scrcpy-policy.json:4-13`.
   *Done:* DroiDiorD warns when the installed scrcpy is below 3.3.4.
2. **The adb server is shared**: probe `host:version`, never kill it on refresh, make spawned scrcpy
   use the same adb (`ADB` variable). `zenlink/.../zenlink-android/src/adb.rs:14-15, 427`,
   `linkandroid/electron/mapi/adb/list.ts:34-36`. *Done:* `ADB` is passed; adb is no longer killed on quit.
3. **Speak the adb host protocol directly** (`host:track-devices-l`, `sync:` push from memory,
   `reverse:` without spawning processes). `zenlink/.../zenlink-android/src/adb.rs:1-15, 296-388`.
4. **Wireless pairing UX**: QR `WIFI:T:ADB;S:<name>;P:<pw>;;`, then `host:mdns:services`,
   `host:pair:<code>:<ip>:<port>`, connect to `_adb-tls-connect`. `zenlink/.../wireless.rs:11-24, 98-176`.
   *Done* (over `adb pair`/`connect` and mDNS).
5. **Isolate sessions**: random scid, socket `scrcpy_<scid:08x>`, reverse tunnel first, forward as
   fallback, drop guards. `zenlink/.../mirror.rs:193-207, 364-440`, `Sentinel/crates/sentinel-core/src/mirror.rs:202-228, 438-447`.
6. **GPUI frame pipeline**: keep only the latest frame, decode to BGRA, `cx.drop_image` the replaced
   `RenderImage` one frame later or the atlas grows, wake the UI from a channel.
   `Sentinel/crates/sentinel-gui/src/app.rs:250-256`, `rarebox_next/src/app/bridge.rs:15-29, 97-108`.
7. **Low latency**: `video_codec_options=latency=1,priority=0,max-bframes=0`, SPS rewrite to no reorder,
   `MF_LOW_LATENCY`, merge CONFIG bytes into the next packet. `another/crates/another-core/src/scrcpy.rs:124-151`,
   `quest-scrcpy/src/decoder/mf.rs:53-58`, `scrcpy-mask/src/scrcpy/media.rs:136-165`.
8. **Robust launches**: probe encoders, keep a fallback ladder (default encoder, h264, lower fps,
   lower size) and remember what worked per device. `SCRCPY-Studio/src-tauri/src/session.rs:514-684`.
   *Partly done:* the AAC retry and the friendly error classes.
9. **Per-app virtual displays**: `new_display=WxH/dpi` + `start_app=+pkg`, `flex_display` with
   RESIZE_DISPLAY (type 21) on 5.x; back up and restore freeform settings.
   `zenlink/.../mirror.rs:228-262, 330-336`, `SCRCPY-Studio/src-tauri/src/desktop.rs:169-222`. *Done* for the CLI path.
10. **Update lanes**: signed manifests, signature bound to the version, download early, install on
    request, persist the pending download, explicit phases. `Argus/src-gpui/src/updater.rs:1-62`,
    `Argus/src-gpui/src/update_state.rs:26-79`, `handset/app/src/verify.rs`. *Done* (NodeVibeCode's design).
11. **Tool provisioning**: pin platform-tools by URL + SHA-256, keep a known-bad list
    (36.0.1 truncates push/pull on Windows), zip-slip-safe extraction, fixed lookup order.
    `Droidsmith/platform-tools-policy.json:4-29`. *Done:* scrcpy's static build, checked against `SHA256SUMS`.
12. **Multi-device wall**: stream only visible tiles, bound concurrent starts with backoff, mirror
    input to targets with a parallel cap. `Angonan/src-tauri/crates/stream/src/hub.rs:23-30`,
    `Angonan/src-tauri/crates/control/src/sync.rs:11-20`.

## Recipe: mirroring inside the GPUI window (next milestone)

1. Embed the pinned scrcpy-server (SHA-256 checked); push it to `/data/local/tmp/scrcpy-server.jar`
   before every launch. `quest-scrcpy/src/adb.rs:10-24, 104-122`.
2. Random 31-bit scid; socket `localabstract:scrcpy_<scid:08x>`.
3. Bind `127.0.0.1:0`, `reverse:forward:localabstract:scrcpy_<scid>;tcp:<port>`; fall back to
   `adb forward tcp:0 …` + `tunnel_forward=true`. `Sentinel/crates/sentinel-core/src/mirror.rs:222-228`.
4. Start `app_process / com.genymobile.scrcpy.Server <ver> scid=… video_codec=h264 audio=false
   control=true max_size=… [video_codec_options=latency=1,priority=0,max-bframes=0]`; keep stderr.
5. Connect video, (audio), control in order; read nothing until all are connected; remove the tunnel.
6. Read the 64-byte device name (`read_exact`), then the u32 codec id (`0x68323634` = h264).
7. Packets: `[u64 pts_flags][u32 len]`; bit63 SESSION (width/height, rebuild the decoder), bit62
   CONFIG, bit61 KEY, PTS in the low 61 bits. `scrcpy-mask/src/scrcpy/media.rs:72-125`.
8. Prepend CONFIG to the next frame; reset the decoder on SESSION (rotation).
9. Decode on its own thread: Media Foundation with `MF_LOW_LATENCY` (D3D11 when available), else
   openh264 (`Flush::NoFlush`: per-call flush leaks a picture per frame, `handset/app/src/stream.rs:77-82`).
10. Convert to BGRA, publish to a latest-only slot.
11. Signal the UI through a channel; build `Arc<RenderImage>`; `cx.drop_image` the old one next render.
12. Paint in a `canvas` with `window.paint_image(rect, rect, corners, image, 0, false)`; insert a hitbox.
13. Send TOUCH (32 B), SCROLL (21 B), KEYCODE (14 B), TEXT (≤300 B), BACK_OR_SCREEN_ON (2 B),
    always with the current frame size. `Sentinel/crates/sentinel-gui/src/screen.rs:123-179`.
14. Control socket writer thread with `TCP_NODELAY`; read CLIPBOARD / ACK / UHID device messages.
15. Teardown off the UI thread: sockets, shell child, tunnel.

Zero-copy alternative later: zenlink's child HWND with a D3D11 flip swapchain (`zenlink/ZenshiroDev/crates/zenlink-video/src/view.rs`).

## Can a Rust adb client replace adb.exe?

Not yet. adb_client (sync, server or direct, has `track_devices`), DroidMux (async, direct only,
SPAKE2 + TLS pairing, no server-style tracking, not on crates.io), ADBRClient (no Windows). Direct
USB conflicts with any running adb server. Keep the official adb server; talk to it over the host
protocol later; consider DroidMux for Wi-Fi-only devices.

## One idea per project

| Project | Idea worth copying |
|---|---|
| NodeVibeCode (cousin) | Lanes, signed manifests, helper swap with 15 s watch and rollback, per-user install, `cargo xtask` gates — adopted in `droidiord-update` and `xtask`. |
| Sentinel | Own agent jar over `app_process`; `adb forward tcp:0` and parse the port; forward guard on drop. |
| zenlink | Pure adb host protocol; per-session isolation; D3D11 zero-copy view; portable release script. |
| another | MCP server for agents driving Android; SPS rewrite for latency; signed test file. |
| linkandroid | Mirror diagnose dialog (who owns port 5037); file manager; scripting. |
| handset | Phone-bezel frame with alpha-mask hit-testing; `--doctor`; Ed25519-signed `SHA256SUMS` updater. |
| Angonan | Visible-tiles-only wall streaming; fake adb server with 24 devices for UI tests. |
| Droidsmith | scrcpy and platform-tools policies (security floor, known-bad versions); OEM quirk files. |
| SCRCPY-Studio | Launch fallback ladder remembered per device; freeform settings backup/restore. |
| scrcpy-desk | Per-profile desktop shortcuts via WScript.Shell. |
| MK_DroidScreenCast | Tool bootstrap with byte progress and a tested-version range warning. |
| FreeControl | Download channels in order, checksums from the channel actually used. |
| PhoneControl | Several adb servers (local + remote); tap/swipe broadcast with per-device scaling. |
| rust-ws-scrcpy | A 2,000-line README that documents the scrcpy protocol. |
| scrcpy-agent | Playwright-like MCP tools over HTTP for agents. |
| LogAnalysis | GPUI logcat viewer: `uniform_list`, 200k-line paged buffer — template for a logcat tab. |
| rarebox_next | gpui-pre adb/hdc toolbox; latest-frame bridge between threads and GPUI. |
| tv-assistant | GPUI 0.2 adb manager that downloads and SHA-256-checks platform-tools itself. |
| Argus | gpui-kit app with a signed updater and explicit update phases. |
| phoneport-scrcpy-gui | **Red flag**: the README promises features the source does not have; do not trust its releases. |

## Round 3 (2026-12-21)

Refreshed 47 clones the same day; none had local changes. 13 had new commits: Android-Dex, Argus,
FreeControl, gpui, gpui-kit, linkandroid, phone-farm, phoneport-scrcpy-gui, quest-scrcpy, scrcpy,
scrcpyt, tv-remote, zedis. Scrcpy-Manager-UI fails: the GitHub repository is gone (404). Upstream scrcpy is now
**5.1** (`scrcpy/meson.build:2`, commit 3d624f8 of 2026-12-12). Fifteen new shallow clones, read only.

### (a) Resizing a virtual display live

- Wire format: type 21, then u16 BE width, u16 BE height (5 bytes). `scrcpy/app/src/control_msg.c:188-190`,
  `zenlink/ZenshiroDev/crates/zenlink-android/src/control.rs:305-309`. RESET_VIDEO is type 17, one byte
  (`scrcpy/server/.../control/ControlMessage.java:27`, `Angonan/src-tauri/crates/stream/src/protocol.rs:10`).
- Needs `flex_display=true` at start; otherwise the server throws "Cannot resize a non-flex display".
  `scrcpy/server/src/main/java/com/genymobile/scrcpy/video/NewDisplayCapture.java:347-359`.
- The server constrains the asked size to the encoder (alignment, max size) and scales the dpi with the
  size: `NewDisplayCapture.java:154, 159, 341-345, 359`; alignment comes from the codec caps,
  `video/SurfaceEncoder.java:87-96`; per-axis limits from `getSupportedWidthsFor`, `model/Size.java:82-126`.
- Encoder failure before the first frame retries at 2560, 1920, 1600, 1280, 1024, 800 px
  (`SurfaceEncoder.java:36, 207-255`); that is the real "4096 limit" guard, not a fixed constant.
- The client keeps only the latest pending resize (latest-only slot, no queue):
  `scrcpy/app/src/controller.c:129-140`. It ignores the window-size echo of its own resize for 3 s:
  `scrcpy/app/src/screen.c:382-406`.
- zenlink debounces 250 ms after the window size settles, rounds down to multiples of 8, clamps
  160..3840, dpi = 160 × scale clamped 120..640: `zenlink/apps/desktop/src/appwin.rs:127-138, 340-358`.
- Caps seen elsewhere: DX-Manager limits each side to 4096 (Android overlay limit), dpi ≥ 120
  (overlay creation fails below), DeX wants ≥ 1600×900 (`DX-Manager/docs/KNOWN_ISSUES.md:170-178`);
  ai-background-screen rejects < 64 or > 4096 (`ai-background-screen/framesrv/src/com/dsh/framesrv/Main.java:111`).

### (b) IME / keyboard on virtual displays

- scrcpy `--display-ime-policy=local|fallback|hide` maps to 0/1/2 and calls
  `IWindowManager.setDisplayImePolicy` on the new display. `scrcpy/server/.../Options.java:708-713`,
  `wrappers/WindowManager.java:17-19`, `video/NewDisplayCapture.java:258-259`. Droidsmith gates it on
  scrcpy ≥ 3.2 and validates the value: `Droidsmith/src-tauri/src/scrcpy.rs:393, 1238-1254`.
- headless-android reads the previous policy, sets LOCAL, and keeps the old value to restore:
  `headless-android/app/src/main/java/com/bliss/headless/VirtualDisplaySession.java:67-79`.
- No clone sets a Samsung-specific key (searched `honeyboard`, `default_input_method`,
  `show_ime_with_hard_keyboard`): One UI behaviour is untested by any of them. Physical keys avoid the
  question: DX-Manager passes `-K`/`-M` (UHID keyboard/mouse) to per-app windows,
  `DX-Manager/DexManager.Core/Services/SingleWindowService.cs:623-624`.

### (c) Launching onto a display and listing tasks per display

- Launch: scrcpy `--new-display=WxH/dpi --start-app=[+]pkg [--flex-display]`
  (`DX-Manager/.../SingleWindowService.cs:599-631`, `appbridge-usb/src/AppBridgeForm.cs:594-599`), or
  START_APP (type 16) on the control socket (`zenlink/apps/desktop/src/appwin.rs:3-8`), or
  `am start --display <id> -n <pkg/activity>` (`swm/swm/cli.py:1232-1236`). On-device launchers use
  `ActivityOptions.setLaunchDisplayId` / `setLaunchBounds` (`Taskbar/app/src/main/java/com/farmerbb/taskbar/util/U.java:996, 1065`).
- Pitfall: if the app already runs on display 0, `am start --display N` only brings that task forward
  there; force-stop first or move the task (`ai-background-screen/screen/src/vd.js:2587-2589`).
- Move without restart: `cmd activity display move-stack <rootTaskId> <displayId>` keeps the PID
  (`vd.js:2919-2933, 2992-2996`). Never move a home/launcher package: it drags the gesture service
  with it (`vd.js:2718-2724`).
- List tasks per display: parse `dumpsys activity activities`, blocks `Display #N` with
  `Task{… #taskId type=standard A=uid:pkg … visible=…}` (`ai-background-screen/screen/src/occupancy.js:14-40`).
  Focus per display: `dumpsys window displays`, `mDisplayId` + `mFocusedApp` (`swm/swm/cli.py:306-321, 2633-2635`).
  `topResumedActivity` is global, do not use it for one display (`vd.js:5493-5499`). Recents:
  `dumpsys activity recents` (`tv-remote/app/shared/src/main/kotlin/dev/tvremote/core/ontv/Recents.kt:8-13`).

### (d) Notifications and media without a companion APK

- Read: `dumpsys notification --noredact`, cut on the phone with sed/grep to the Notification List and
  `NotificationRecord(`, `flags=`, `android.title/text/bigText=`, `mCreationTimeMs=`
  (`another/crates/another-core/src/adb.rs:356-363`). Skip ONGOING_EVENT, FOREGROUND_SERVICE,
  GROUP_SUMMARY and packages `android`, `com.android.systemui`; track ONLY_ALERT_ONCE
  (`another/crates/another-core/src/notifications.rs:14-16, 59-62`). Extras-bundle parser:
  `adb-notification-data-parser/testpy.py:32-42, 85`.
- Act on a notification: no clone dismisses or replies over shell. Android-Dex does all of it through
  its companion APK over WebSocket (`Android-Dex/doc/ARCHITECTURE.md:51-52`).
- Media: `dumpsys media_session` lacks duration and seek, so tv-remote pushes a helper jar and runs it
  with `app_process` as shell (no install): it lists `getActiveSessions` and drives
  `TransportControls` (play, pause, next, seek), one JSON line per change
  (`tv-remote/app/shared/src/main/java/dev/tvremote/core/Playing.java:18-23, 145, 244-250`,
  `.../core/ontv/NowPlaying.kt:50`). Volume: `cmd media_session volume --stream 3 --get|--set`
  (Android 10+), `tv-remote/.../core/scenes/Scenes.kt:332-337`. Plain transport keys: scrcpy
  INJECT_KEYCODE with AKEYCODE_MEDIA_PLAY_PAUSE 85 / NEXT 87 (`scrcpy/app/src/android/keycodes.h:221, 225`).

### (e) Taskbar, switching, snapping for phone-app windows

- One top-level window (zenlink: one process) per app gives one taskbar entry, so Windows draws the
  live thumbnail itself; title `<device> · ZenLink` so OBS can pick it; a "Merge" exit code returns
  the phone to the main window (`zenlink/apps/desktop/src/appwin.rs:3-8, 19-22, 122-125`).
- Per-window AppUserModelID, relaunch command and icon through `SHGetPropertyStoreForWindow`
  (`Argus/crates/argus-service/src/admin/links.rs:119-129`); process identity via
  `App::set_app_identity` (`gpui/crates/gpui/src/app.rs:2245`); per-window icon via `WM_SETICON`
  (`FreeControl/src-tauri/src/window_icon.rs:72`). Use the app's launcher icon per phone-app window.
- Snap layouts survive a custom title bar only if the caption buttons are native
  `WindowControlArea`s (`Argus/src-gpui/src/frontend/caption.rs:5-9`).
- Layout memory: swm saves/restores app window sessions and moves windows by title
  (`swm/swm/cli.py:34-38, 1786`). In-launcher task view with thumbnails: `Winlauncer/.../Menus.kt:81`.
  No clone uses `DwmSetIconicThumbnail`.

### One idea per new project

| Project | Idea worth copying |
|---|---|
| DX-Manager (C#, 129★) | Per-app window args with flex gated on runtime support; DeX limits written down (`KNOWN_ISSUES.md:170-178`). |
| ScrcpyDex (C#/Java, 58★) | Starts real Samsung DeX by a loopback Wi-Fi-display RTSP handshake on 7236 from an `app_process` jar, Samsung + SDK 30 only (`server/src/com/scrcpydex/server/DexActivator.java:26-36`, `CompatCheck.java:49-57`); display id by event, not polling (`DisplayWatch.java:14-22`). |
| dex-for-mac (Swift, 25★) | `overlay_display_devices "1920x1080/160,hdmi"` makes One UI 8.5+ treat it as a monitor (full DeX windowing); delete the setting on stop (`README.md:141-162`, `app/DeXBar.swift:270, 326-344`). |
| swm (Python, 14★) | Per-display focus parse; session save/restore of app windows. |
| Taskbar (Java, 1.3k★) | `setLaunchBounds`/`setLaunchDisplayId` options; desktop-mode setting toggles (`fragment/DesktopModeFragment.java:189`). |
| openh264-rs (133★) | `Decoder::decode` + SIMD `write_rgba8` (`openh264/src/decoder.rs:315, 585-605`): the software fallback. |
| phonecam (GPUI 0.2) | GPUI + openh264 preview; drops the `RenderImage` from two frames ago with `drop_image` (`crates/phonecam-ui/src/views/mod.rs:253-274`); D3D11VA only probed (`crates/phonecam-media/src/lib.rs:14-18`). |
| headless-android | Virtual-display flag ladder via reflection (`VirtualDisplaySession.java:28-30`); IME policy restore. |
| ai-background-screen | Battle notes on `am start --display`, `move-stack`, launcher guard, per-display focus. |
| DeXtop-mode | Reset `force_desktop_mode_on_external_displays` to 0 on exit (`dextop.py:1165-1166`). |
| adb-notification-data-parser | Bundle/extras parser for `dumpsys notification`. |
| adb-rs | TCP-only, shell + push (`README.md:7-10`): weaker than adb_client; no reason to switch. |
| Winlauncer | Freeform `setLaunchBounds` from a launcher (`AppRepo.kt:249`); task view thumbnails. |
| appbridge-usb | Smallest Windows "open phone app as window" wrapper (`AppBridgeForm.cs:594-599`). |
| plugcam | Phone camera/mic as PC webcam over scrcpy with no phone app (`README.md:8-9`). |

## Round 4 (2026-12-30) — Nov–Dec 2026 Android & iPhone Deep Survey

Audited 30+ recently pushed or newly created Android desktop/DeX, `scrcpy` (`v5.0.1` → `v5.2`),
multi-device, audio/camera, OCR, MCP, and iPhone/iOS (`iOS 27+` CoreDevice `displayservice` /
`UniversalHID` / AirPlay 2) repositories via `gh api` across real source trees and manifests.
Full source-cited report and adoption matrix:
[`docs/research/DEC-2026-ECOSYSTEM-SURVEY.md`](research/DEC-2026-ECOSYSTEM-SURVEY.md).

## Windows Virtual Microphone & Audio Routing (2026-12-30)

| Project | How it informed DroiDiorD |
|---|---|
| [`eiz/SynchronousAudioRouter`](https://github.com/eiz/SynchronousAudioRouter) (v0.14.0, Dec 2026) | Optional Windows kernel driver (`SynchronousAudioRouter.sys`). As of `v0.14.0`, the kernel driver is rewritten in Rust (MIT) and **WHCP-signed** (Secure Boot compatible, no test signing required, Windows 10 2004+ / 11), published with official `SHA256SUMS.txt` and `REQUIREADMINUSER=Any` MSI property. DroiDiorD pins and packs this single SHA-256-verified MSI in Windows x64 releases (`drivers/SynchronousAudioRouter-0.14.0.433-x64.msi`) for offline installation via `msiexec`, detects installed versions via the Uninstall registry, tracks upstream releases maintainer-side (`cargo xtask deps`, `.github/workflows/deps-check.yml`), and speaks the public user-mode IOCTL interface (`SAR_SEND_FORMAT_CHANGE_EVENT` removed in v0.14.0). |
| `Micpy` | Reference design for the Windows virtual microphone workflow: 4 latency presets (`10ms RAW`, `25ms Game`, `50ms Bal`, `120ms Hi-Fi`), all 11 `scrcpy --audio-source` modes, codec/buffer/bitrate tuning (`--audio-bit-rate` omitted for `raw`/`flac`), `--no-window` / `--require-audio` / `--stay-awake` / `--turn-screen-off` / `--audio-dup` / `--power-off-on-close` / `--record`, WinRT `AudioPolicyConfig` + registry per-app routing, WASAPI `ISimpleAudioVolume` volume/mute, and live virtual mic renaming. |
