# On-device code in the reference projects (2026-12-22)

What the cloned projects in `../repos` run on the phone, and how. Paths are relative to `../repos`.
Read from source on 2026-12-22; Android-Dex is closed source and only its docs were read.

## Three ways to run code on the phone

1. **Shell-uid jar started with `app_process`** (nothing installed). scrcpy-server, another
   (`server/src/main/kotlin/dev/another/server/`), handset (`helper/src/dev/handset/Helper.java`),
   Sentinel (`agent/src/dev/sentinel/agent/`), ScrcpyDex (`server/src/com/scrcpydex/server/`),
   DX-Manager's NativeDex (`NativeDex/src/`), Easycontrol (`server/`).
2. **Installed APK with Android services.** DX-Manager companion
   (`companion/source/app/src/main/`), phonecam (`apps/android/app/src/main/`), headless-android
   (needs Shizuku), Taskbar (standalone, no PC side).
3. **Docs only.** Android-Dex `doc/ARCHITECTURE.md`: an `app_process` jar plus a "Feature Hub" APK
   talking JSON over WebSocket through `adb reverse`.

Projects with no phone-side code of their own: linkandroid, zenlink, DroidMux, PhoneControl, plugcam
(stock scrcpy with `video_source=camera`), FreeControl, appbridge-usb, tv-assistant, DeXtop-mode,
scrcpy-agent, Droidsmith, Argus. swm runs Java snippets through the third-party BeeShell APK.

## What a shell-uid jar can do (seen working in these projects)

- Clipboard get and set (`IClipboard`), input injection, virtual displays, starting and force-stopping
  activities (another `Services.kt`).
- Audio capture with REMOTE_SUBMIX as `com.android.shell` (another `AudioCapture.kt`).
- Audio and Bluetooth routing through `IAudioService`, Samsung DeX activation (DX-Manager NativeDex,
  ScrcpyDex `DexActivator.java`).
- Accessibility tree dump without an accessibility service: a hidden `UiAutomation` with a
  `UiAutomationConnection` (handset `Helper.java`).
- Installed apps with labels, versions and sizes through PackageManager (Sentinel `Apps.kt`).
- App icons as PNG: `getApplicationIcon` drawn on a Canvas (another `AppIcons.kt`).

The process needs a minimal ActivityThread first (scrcpy's `Workarounds`). For icons that includes
`mInitialApplication`: without it `AdaptiveIconDrawable` fails with a NullPointerException on
`currentApplication().getResources()` (found on the Android 15 emulator, 2026-12-22).

## What needs an installed APK

- Live notifications with actions, reply and dismiss (`NotificationListenerService`). Every project
  without an APK polls `dumpsys notification` instead.
- Media session callbacks with artwork (`MediaSessionManager` listener).
- Foreground-app events across displays (`AccessibilityService`; DX-Manager, Taskbar). The user turns
  it on in Settings; no project enables it over adb.
- A "Share to PC" share-sheet target (DX-Manager `ShareToPcActivity`).
- Quick settings tile and home-screen widget (DX-Manager).
- Camera and microphone as a foreground service (phonecam). plugcam gets the camera through
  scrcpy-server instead.

## Tricks for doing it without taps on the phone

- `pm grant <pkg> android.permission.WRITE_SECURE_SETTINGS`, after checking the installed APK's
  signing certificate in `dumpsys package` (DX-Manager
  `DexManager/Services/DisplayCleanupPermissionService.cs`).
- Exported receivers and services protected with `android:permission="android.permission.DUMP"`: only
  the shell uid holds DUMP, so only `adb shell am broadcast` / `am start-foreground-service` can reach
  them (DX-Manager `NativeDexSessionService.cs`, `CompanionGuardianService.cs`).
- A session token passed in intent extras (DX-Manager, headless-android `ControlReceiver.java`).
- Not found in any project: `cmd notification allow_listener`, `settings put secure
  enabled_accessibility_services`, `appops set`.

## Transport

- `adb forward tcp:0 localabstract:<name>` to a `LocalServerSocket` on the phone (another, Sentinel,
  scrcpy).
- `adb reverse tcp:X tcp:Y`, the PC listens and the APK dials `127.0.0.1` (DX-Manager companion,
  phonecam with TLS, Android-Dex design).
- adb shell stdin/stdout, line by line (handset; exits after 60 s idle).

## Install and update flow seen

`pm path <pkg>` or `pm list packages`, `dumpsys package` for versionCode and signature, `adb install -r`,
uninstall and reinstall on a signature mismatch, then `am start-foreground-service` (phonecam
`crates/phonecam-app/src/adb.rs`, DX-Manager `AdbService.cs`).
