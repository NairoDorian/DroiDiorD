# Nov–Dec 2026 Android & iPhone Mirroring Ecosystem Survey

Dated 2026-12-30. Strictly read-only GitHub API audit across 30+ Android desktop/DeX, `scrcpy`,
iPhone/iOS mirroring, audio/camera, OCR, and MCP repositories created or actively updated in
November–December 2026. Every verdict below was verified against actual repository file trees,
manifests (`Cargo.toml`, `Package.swift`, `*.csproj`, `CMakeLists.txt`), commits, and source files —
not README marketing alone.

---

## 1. Upstream `Genymobile/scrcpy`: `v5.0.1` → `v5.2` (2026-12-22)

- **Virtual display flags**:
  - `--vd-name=<name>` (`v5.1`, `#7204`, `30436a5`): customizes the virtual display name (default `"scrcpy"`).
  - `--vd-desktop-mode` (`v5.2`, `#7212`, `f5922bf`): opt-in flag marking the virtual display eligible for Android 17+ desktop mode (incompatible with `--no-vd-system-decorations`). Reverted `v5.1`'s default-on behavior after floating-window side effects and `--start-app` regressions.
- **Physical pixel sizing**: `--window-width`/`--window-height` are now physical pixels rather than logical DPI units (`v5.1`, `#7122`, `8b585e5`), fixing blurry HiDPI flex-display scaling.
- **`--list-displays` enriched** (`v5.1`, `#7174`, `5c0f4ce`): prints density, type (`internal`/`virtual`), and display name regardless of `-V` log level.
- **Keyframes**: prepends SPS/PPS config packet to every keyframe (`4880d1c`, `#7129`) to prevent seek corruption after rotation/resize.
- **SDL3 `--render-driver`**: replaced removed `opengles` with `direct3d11`, `direct3d12`, `vulkan`, `gpu`.
- **Control messages**: unchanged between `v5.0.1` and `v5.2` (IDs `0..22`).
- **Audio & sockets**: send timeouts added (`5eded1d`); audio errors fatal post-start (`fd8deea`); `AudioPlaybackCapture` unregistered on stop (`2f6e3ed`); bundled `platform-tools 37.0.4`, `FFmpeg 9.1`, `SDL 3.4.22`, `dav1d 1.5.5`.

---

## 2. Android Desktop, DeX, Continuity & Multi-Device Repos

| Repository | Stars | Stack | Verdict | Key Verified Techniques |
|---|---:|---|---|---|
| `zenvyzenshiro/zenlink` | 893★ | Rust + Slint + D3D11/MF | **Verified Deep Rust** | Shared `ID3D11Device` + `IMFDXGIDeviceManager` NV12 zero-copy + oldest-first OBS frame pacing (`zenlink-video`); event-driven WASAPI shared-mode audio with ±0.5% smooth clock-drift jitter buffer (`zenlink-audio/src/buffer.rs`); in-process `windows::Media::Ocr::OcrEngine` copy (`Alt+C`) with scroll-stitching overlap `merge()` (`ocr.rs`); `Ctrl+wheel` 2-finger pinch synthesis (`pinch.rs`); click-through Ghost mode (`ghost.rs`). |
| `Stiviemain/paneless` | 15★ | C# / Avalonia 12.2 | **Verified Hidden Gem** | Local named-pipe MCP server (`--mcp`) with 35+ tools, 15-min per-tool grants, confirmation modal & OTP redaction; `paneless-helper.jar` Work Profile / Clone / Private Space launch via `ILauncherApps.startActivityAsUser`; vertical scrolling screenshot stitcher (`ScrollStitcher`); WebCodecs browser bridge (`127.0.0.1:47831`). |
| `Qwinty/plugcam` | 182★ | Rust + Tauri v2 | **Verified High Craft** | Zero-phone-app webcam + mic via `scrcpy-server` camera mode (`MIN_SDK = 31`); Windows 11 `IMFVirtualCamera` COM source (`vcam_mf.rs`, dynamically loading `mfsensorgroup.dll`); DXVA MF H.264/H.265 decode; WASAPI virtual mic injection (`vmic.rs`); Wi-Fi stall bitrate step-down (`6 -> 2 Mbps`). |
| `mahiepit/ControlPhone` | 14★ | Rust (`eframe`/`wgpu`) | **Verified Real** | v3.0 rewritten in 100% Rust: off-screen decoder parking (~6 MB RAM saved per hidden tile while keeping control socket open), LIS grid ordering stability (`sync_grid_order`), group fan-out for touch/key/clipboard. |
| `Zfinix/another` | 947★ | Rust + Tauri v2 + Kotlin | **Verified Real** | Dec 2026 v1.1.0: bounded PCM audio jitter buffer (`60 ms` target prebuffer, `250 ms` max backlog drop-oldest), pinch-to-zoom, bidirectional clipboard, macro recording, MCP (`rmcp` + `axum` Streamable HTTP) with normalized `0..1` accessibility trees. |
| `hridaya423/phonedriver` | 514★ | Rust (ed. 2024) | **Verified High Craft** | `unsafe_code = "deny"`, `rmcp 3.9.0` elicitation, pre-tap safety checks re-reading foreground app/UI tree before touch injection (`approval.rs`), `idevice` integration, JVMTI C agent for live Jetpack Compose trees. |
| `NuoRan/GameScrcpy` | 951★ | C++20 + Qt 6.12 | **Verified High Craft** | D3D11VA + HLSL conversion shaders, WASAPI + MMCSS (`AvSetMmThreadCharacteristicsW`), USB AOA touch sink, embedded `quickjs-ng` blueprint/TS macro engine. |
| `ShazanZaidii/AirBridge` | 327★ | Swift / C# / Rust / Kotlin | **Verified Honest Beta** | Cross-OS continuity monorepo; auto-disables remote input when payment apps enter foreground; `WH_MOUSE_LL` + `WM_INPUT` raw deltas for edge crossing with 600 ms heartbeat; embedded LAN `airweb.html` drop page. |
| `sidebandstudio/EternalMonitor` | 347★ | Rust (`eframe 0.36`) | **Verified High Craft** | Pure-Rust Session-0 COM virtual camera DLL; event-driven WASAPI loopback; crash-safe host speaker mute/restore via `SetProcessShutdownParameters(0x300)` + `WM_ENDSESSION`; OS keyring; env-var-authenticated MCP bridge. |
| `kil0bit-kb/scrcpy-gui` | 1,541★ | Tauri v2 + React 19 | **Verified Wrapper** | Borderless window grab/drag via `WH_MOUSE_LL` + `SetWindowPos` (`grab.rs`); Wayland titlebar fixes. |
| `wangzan101/Porthole` | 139★ | Swift + Metal (macOS) | **Verified Real** | Native macOS VideoToolbox + BT.601 NV12 Metal shader; loop-safe clipboard `changeCount` tracking; UHID-to-SDK keyboard fallback. |
| `lechaukha12/Samport` | 21★ | Java + Swift + Python | **Verified (Samsung-only)** | Native Samsung Wireless DeX WFD Sink + UIBC; `SurfaceControl` `TRUSTED_OVERLAY` phone-only privacy curtain + `EVIOCGRAB`. |
| `tcwhvi/magin_dex` | 5★ | Kotlin (on-device) | **Verified Real** | On-device Android 11+ DeX shell (`localdex` fork) with `Presentation` + `SurfaceView`, raw `evdev` mouse capture, `Alt+Tab` HUD. |
| `V0val0x/AndOnMac` | 6★ | Swift (macOS) | **Real / AI-scaffolded** | Vision OCR overlay, `16x16` luma frame-change detector gating SQLite3 FTS5 screen recall, password/OTP scrubbing. |
| `ShubhamJ010/adb-ble` | 16★ | Swift + Java | **Verified High Craft** | Loopback WebDAV bridge over lightweight phone HTTP `/sdcard` server (`FsServer.java`); `.apk` Quick Look preview. |
| `Pulimet/ADBugger` | 132★ | Kotlin Compose JVM | **Verified UI-first** | `LineBatcher` logcat viewer; 2 s `dumpsys cpuinfo/meminfo/gfxinfo` perf polling. |
| `nassim-arifette/mobile-runner` | 802★ | Rust | **Verified Real** | Fleet matrix + `tiny_http` Studio UI + MCP tools tagged with side-effect classes (`ReadOnly`/`Observe`/`Create`/`Write`). Windows iOS uses QEMU/WSL2, not native Apple tooling. |
| `peetzweg/opendisplay` | 7,245★ | Rust + Swift + Kotlin | **Verified Flagship** | Reverse direction (PC → phone/tablet extended display) with sans-I/O protocol crates. |
| `Shrey113/Android-Dex` | 4,370★ | Closed-source Flutter + JAR/APK | **Closed-source Docs Only** | Binary releases `v1.6`/`v1.7`: TV casting, App Cloning, WARP software fallback, deferred virtual-display resize until first frame, 192 kHz audio resampling. |
| `Shrey113/Adb-Device-Manager` | 686★ | Closed-source | **Closed-source Docs Only** | Binary releases `v2.1`/`v2.2`: Hyper-V local Android VM and bootable portable USB Android. |
| `bugu6601/phone-workbench` | 100★ | Electron + TS | **RED FLAG (Stub)** | All UI buttons `disabled` in `renderer.tsx` explicitly stating ADB/scrcpy are not started; concept art ahead of real implementation. |

---

## 3. iPhone / iOS Mirroring & Control Ecosystem (Nov–Dec 2026)

### The Major Late-2026 Shift: iOS 27+ CoreDevice Media + HID
Across the newest open-source iOS repos, **Apple's iOS 27+ CoreDevice stack** eliminated signing/Xcode/jailbreak friction for USB & Wi-Fi control:
- **Video + Audio**: `com.apple.coredevice.displayservice` (`idevice` crate `display_stream` feature) streams **RTP/HEVC video** and **AAC-ELD audio** over the CoreDevice userspace tunnel (`CDTunnel` / `RemotePairing` + `RsdHandshake`) with Developer Mode ON and Personalized DDI mounted (no Xcode, no paid developer account, no Apple ID on iOS 27+).
- **Control**: `dtuhidd` exposes `com.apple.coredevice.universalhid` / `indigohid` over RemoteXPC — **only while a `displayservice` media stream is active** (otherwise iOS silently drops HID events).
- **Pre-iOS 27 (iOS 17–26)**: still requires AirPlay 2 (view-only without external control) or QuickTime USB (`interface 0x2A` via `libusb0` filter driver on Windows) paired with signed WebDriverAgent or BLE HID + AssistiveTouch.

| Repository | Stars | Stack | Windows? | Verdict & Mechanism |
|---|---:|---|:---:|---|
| `Derrors/iphone-control` | 825★ | Rust (20 crates, MIT) | Exp. Win11 | **Cleanest Rust reference**: pinned `idevice = "=0.1.68"`, `display_stream` HEVC + `UniversalHID`/`IndigoHID` + DTX AX + `rmcp` MCP + redacted diagnose bundles. WDA fallback on iOS 17–26. |
| `HyunSeob/iphone-cli` | 320★ | Rust (MIT) | Yes | **Very Real CLI/MCP**: `idevice = "=0.1.68"`, `shiguredo_mp4` zero-FFmpeg HEVC recording, 5-finger multitouch + pinch, `rquickjs` scripting, `diagnose` redaction (`redact.rs`), selective `RemoteSSRC` stop so recording doesn't kill HID keepalive. |
| `RayrenSX/iPhoneMirror` (Mirract) | 2,924★ | C# WPF + C++20 + Py bridge (GPL-3.0) | Yes | **Production Windows app**: QuickTime USB `0x2A` (`libusb0` filter) → MF/D3D11 + WASAPI + OBS Virtual Camera + `pymobiledevice3` touch bridge + BLE HID fallback + WebDAV Explorer mapping. |
| `iDescriptor/iDescriptor` | 4,874★ | Rust + Qt/QML (AGPL-3.0) | Yes | **Flagship iDevice manager**: `rsplay` + GStreamer + Bonjour AirPlay view-only receiver; no remote touch/keyboard control; `idevice` backups, AFC, firmware flash. |
| `kelvindaniyar/iphone-link` | 333★ | Rust + Slint + DComp (GPL-3.0) | Yes | **Real but heavily monolithic/bloated**: reinvents local `tokio`/`serde`/`idevice` shims, keeps `978 KB` legacy `server_v4.rs`, depends on opaque DLLs (`zlaac.dll` for AAC-ELD, `playfair.dll` for AirPlay). Neat pattern: 2-layer DirectComposition (`IDXGISwapChain1` Layer 0 under UI Layer 1). |
| `taxiao213/uniscrcpy` | 57★ | Java + bundled Rust daemon | Yes | Bundles Windows fork of `iphone-control` (`wind`/`ctl.sock`) for iOS 27+, `go-ios` fallback, Java AirPlay (`playfair.dll`). |
| `teyboxv1/pane-iphone-mirror-windows` | 53★ | Python + WebCodecs (GPL-3.0) | Yes | Thin AI-written wrapper over `pymobiledevice3` `ScreenStreamServer`; iOS 27+ only; explicitly disables audio ("Windows cannot decode AAC-ELD"). |
| `moieric11/AirPlay-Windows` | 49★ | C++17 (GPL-3.0) | Yes | Real UxPlay-ported AirPlay 2 receiver (+ unrelated Python FaceSwap bolt-on); no input control. |
| `metaneutrons/shairplay-rust` | 34★ | Pure Rust (LGPL-3.0) | Yes | Honest, disciplined library, but **video and AP2 audio conflict** right now (Type 96 screen audio unwired) and `fairplay` module carries GPL provenance risk. |
| `az-13/mirrorcord` | 44★ | Swift 5.9 (MIT) | macOS only | Clean macOS CoreMediaIO/VideoToolbox + Swift RemoteXPC `dtuhidd` reference. |

### Recommended Apache-2.0-Compatible iOS Strategy for DroiDiorD
1. **Avoid** QuickTime USB (`libusb0` filter driver fragility), `pymobiledevice3` Python subprocessing (GPL-3.0 + bloat), and opaque `playfair.dll`/`zlaac.dll` binaries.
2. **Future Tier A (iOS 27+)**: use upstream **`idevice`** (MIT) `display_stream` + `UniversalHID`/`IndigoHID` + Windows Media Foundation HEVC (plus optional `libavcodec` if AAC-ELD PC audio is needed), reusing `Derrors/iphone-control` and `HyunSeob/iphone-cli` as clean MIT references behind a `DeviceKind::{AndroidAdb, AppleCoreDevice}` abstraction.
3. **Future Tier B (iOS 17–26 view-only AirPlay)**: revisit `shairplay-rust` only after Type 96 screen audio + video coexist and FairPlay licensing provenance is resolved.

---

## 4. Adoption Matrix for DroiDiorD

### Implemented Now (2026-12-30, zero new Cargo crates, `--locked`)
- **Built-in 48 kHz stereo WASAPI audio** (`droidiord-mirror/src/audio.rs`, bounded 60–250 ms PCM jitter queue, per-device single audio holder, mute toggles) — learned from `another`, `zenlink`, `GameScrcpy`.
- **In-process Windows WinRT OCR copy (`Alt+C`) with scroll-stitching + `Alt+R` reset** (`droidiord-core/src/ocr.rs`) — learned from `zenlink`, `AndOnMac`.
- **2-finger `Ctrl+Wheel` pinch-to-zoom** (`phone_window.rs`) — learned from `zenlink`, `another`.
- **Screen-off / stealth toggle (`SetDisplayPower`)** + standalone **Always-on-top & Opacity** (`dex_wm.rs`, dispatched off UI thread per Rule 6) — learned from `zenlink`, `ControlPhone`.
- **Concurrent Device Wall fan-out (`JoinSet`) + normalized Sync Tap** (`device.rs`, `ui/wall.rs`) — learned from `ControlPhone`.
- **`scrcpy v5.2` flags & SDL3 render drivers** (`--vd-name`, `--vd-desktop-mode` guarded against `--no-vd-system-decorations`, `direct3d11`/`direct3d12`/`vulkan`/`gpu`) — from `Genymobile/scrcpy v5.2`.
- **Privacy-redacted diagnostics report export** (`system::redact_diagnostics`, Settings button) — learned from `iphone-control`, `iphone-cli`.

### Queued Next Milestones
- D3D11 zero-copy NV12 decode & GPU conversion + oldest-first pacing (`zenlink-video`).
- ~~Local MCP server (`--mcp`) with semantic UI tree, 15-min grants, and OTP redaction (`paneless`, `another`, `phonedriver`).~~ *(shipped — 25 tools)*
- ~~Work Profile / Cloned-app enumeration & launch in `helper.jar` (`paneless`).~~ *(shipped)*
- ~~Ghost click-through overlay (`WS_EX_LAYERED | WS_EX_TRANSPARENT`, `zenlink`).~~ *(shipped — `Ctrl+Alt+Shift+G`)*
- ~~Scrolling screenshot capture & sticky-bar stitcher (`paneless`).~~ *(shipped)*
- Phone-as-webcam via `scrcpy` camera mode + `IMFVirtualCamera` (`plugcam`).
- ~~Virtualized `adb logcat` viewer tab using `uniform_list` (`LogAnalysis`, `ADBugger`).~~ *(shipped)*
- Optional iOS 27+ support via `idevice` (MIT) once `DeviceKind` abstraction lands.
