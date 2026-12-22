# Running Android without a phone (research, 2026-12-22)

Sources were read on 2026-12-22. Nothing below was installed or benchmarked; the owner's machine
was busy, so no speed claim here is our own measurement. License readings are not legal advice.

## What DroiDiorD needs from a "virtual phone"

DroiDiorD talks to Android only through adb plus scrcpy-server. Anything that exposes adb and runs
scrcpy-server (an `app_process`) works with no new code; desktop mode also needs scrcpy's
`--new-display` (Android 10+, better on 13+).

## Options

| Option | Platforms | adb / scrcpy | Status, license | Verdict |
| --- | --- | --- | --- | --- |
| Android SDK emulator | Windows (WHPX), Linux (KVM), macOS (HVF) | yes / yes, `--new-display` works (our tests on API 35) | maintained (37.3.10, 2026-11-19); SDK license forbids bundling, the user may download it from Google | primary "virtual phone" backend |
| WSA-Next (github.com/wesmar/wsa-next) | Windows 11 x64 (Windows 10 and ARM64 builds exist) | `127.0.0.1:58526` while its developer mode is on / untested | created 2026-11-22, MIT code, but re-hosts Microsoft WSA and Google binaries (grey); one maintainer | detect and connect; point to it, never install it |
| WSA community builds (MustardChef/WSABuilds) | Windows 11, Windows 10 22H2 | `127.0.0.1:58526` / untested | LTS on WSA 2407 (Android 13); GApps builds crash on Windows 11 since 2025-06 | detect and connect only |
| apksim (github.com/aglose/apksim) | macOS (Apple Silicon), Linux and Docker; no Windows host | fake adb subset, no `app_process`, so no scrcpy; own TCP control port and H.264 frame stream | Apache-2.0, 2026-11 start, daily releases | optional later backend through Docker/WSL2 for test APKs |
| BlueStacks, MuMu, LDPlayer | Windows | adb on 5555 / 16384 / 5555+2n | proprietary | detect and connect only |
| Genymotion Desktop | Windows, macOS, Linux | yes | personal use free, recent Android paid | detect only |
| Waydroid, redroid | Linux only | yes / yes | maintained | providers for the later Linux build |
| Cuttlefish, Bliss OS / Android-x86, android_translation_layer | Linux / VMs | varies | heavy, stalled or experimental | skip |

## Notes per option

- SDK emulator:
  - Hypervisor: AEHD ends 2026-12-31, so Windows uses WHPX (`emulator -accel-check`).
  - Since 36.4.9 Lavapipe replaces SwiftShader as the software renderer; `-gpu host` is fastest
    when the GPU allows it.
  - 37.3.10 fixes headless emulators on Intel hybrid CPUs being throttled onto E-cores ("2-3x
    slower cold boot and ANR storms"). That matches the System UI ANRs seen in our tests.
  - `-grpc <port>` exposes screen, input and snapshot control. The Rust crate `android-emulator`
    0.2.1 wraps launching and gRPC.
  - API 37 phone images need at least 4 GB of guest RAM: prefer API 35/36.
- WSA-Next: Microsoft's last WSA (2407) Windows side and vendor image with an AOSP 15 userdebug
  system and a Linux 6.18 kernel.
  - It installs with admin rights (Virtual Machine Platform, developer-mode package registration)
    and runs an elevated logon task.
  - Its adb accepts any key, so any local process gets root adb.
  - Its CLI has `status`, `developer-mode on`, `keep-running on` and `launch`.
  - Risk for desktop mode: WSA puts every freeform task in its own Windows window, so apps on
    `--new-display` may also pop up as WSA windows. Needs a test before we rely on it.
- apksim: not an emulator. Real AOSP framework on a desktop JVM (Robolectric, Android 17), DEX
  translated to JVM bytecode, native `.so` loaded in-process (host CPU only, so arm64-only apps lose
  native code on x86_64). No WebView, no Play Services. Ideas worth copying for our own stream: ask
  for a key frame after a decode error (we already do), always show the newest frame, sleep when idle.

## Plan for DroiDiorD (ordered)

1. Detect existing Android targets: probe known adb ports (58526 WSA, 16384 MuMu, 5555+ BlueStacks
   and LDPlayer, 6520 Play Games developer emulator) and AVDs, and offer "Connect".
2. Managed virtual phone on the SDK emulator, as an opt-in for people without a phone:
   - Check WHPX and show the SDK license.
   - Download platform-tools, emulator (37.3.10 or newer) and one API 35/36 `google_apis` x86_64
     image into an app-owned SDK folder (arm64 on Apple Silicon).
   - Create a small AVD (2-3 GB RAM, `-gpu host` with a Lavapipe fallback).
   - On first boot, turn animations off and keep the screen on, then save a quick-boot snapshot;
     later starts restore it.
   - Run it headless (`-no-window -no-audio -no-boot-anim`) and show it through our own engine.
3. WSA-Next as a recognised provider: detect `WSA-Next.exe` and the package, run its documented
   verbs, connect to `127.0.0.1:58526`, and test `--new-display` before offering panes there.
4. Later: apksim through Docker/WSL2 for quick APK previews, through its control port and frame
   stream (it cannot run scrcpy-server).
5. Skip: running APKs inside our own process, bundling any emulator or WSA binary, Android-x86 VMs.
