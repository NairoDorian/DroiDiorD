# Testing without a phone (emulator) — 2026-12-22

## Setup (done once on the dev machine)
- Android SDK: `%LOCALAPPDATA%\Android\Sdk`; Java from Android Studio (`C:\Program Files\Android\Android Studio\jbr`).
- System image `system-images;android-35;google_apis;x86_64` (Android 15), AVD `droid_test_35` (pixel_7, 1080x2400).
  Created with `avdmanager create avd -n droid_test_35 -k "system-images;android-35;google_apis;x86_64" -d pixel_7`.
  Pass the package through `sdkmanager --package_file=<file>`: on the command line its `;` split the argument.
- Acceleration: `emulator -accel-check` reports WHPX usable.
- Boot headless: `emulator -avd droid_test_35 -no-window -no-audio -no-boot-anim -gpu swiftshader_indirect -no-snapshot-save`.
- Use the app's own adb (`<data dir>\scrcpy-bin\adb.exe`) so only one adb version talks to the server.
  Tool runners that kill child processes also kill a forked adb daemon; run `adb nodaemon server` as a
  long-lived process instead.

## Engine smoke test
`cargo run -p droidiord-mirror --example smoke -- <serial> [out-dir] [--app <package>]` starts a session,
counts decoded frames, sends a tap and a scroll after the first frame (and, with `--app`, a resize of the
virtual display to 960x1200), and writes `smoke-first.ppm` / `smoke-last.ppm`.

Results on `droid_test_35` (2026-12-22):
- Main display: frames decode with correct colours (BGRA order verified on a saved frame).
- `--app com.android.settings`: the app starts on its own virtual display (`new_display=1280x800/160`), the
  resize reaches 960x1200 and the video resets; 37–114 frames in 40 s.
- Found and fixed with it:
  - `ResizeDisplay` before the capture exists makes scrcpy-server 5.0.1 throw (NullPointerException on
    `VideoConstraints.getMaxSize()`) and end the session. Phone windows now hold resizes until the first frame.
  - `StartApp` sent right after connecting failed with "No known display id to start app". It is now sent
    on the first SESSION header, when the virtual display exists.
  - Sometimes no frame ever arrives after the SESSION header. A watchdog now sends `ResetVideo` after 3 s
    without a frame (at most 3 times); it recovered the stream in testing.
- Emulator-only: the software encoder often fails its first `configure()` and the server retries with
  constraints, so the first frame takes 10–20 s. Not seen as a client problem.
- Closed: an earlier note said the display showed its launcher after the resize. The smoke test now prints
  the tasks per display (`droidiord_core::tasks`). After the resize the Settings task is still on top and
  visible. The centre tap had opened a translucent Settings dialog ("Use driving mode") over the wallpaper.
  Last frame: 960x1200, the dialog on top.

## Real GUI against the emulator (2026-12-22)
Run `target/debug/droidiord.exe`, capture windows with a DPI-aware `PrintWindow`, and send posted mouse clicks
(client coordinates in physical pixels). Checked:
- Desktop tab → Settings icon opens a built-in window (1280x880 at 200% scaling, display 1280x800); the side
  panel lists it as "built-in"; its close button closes the window and the device drops the virtual display.
- The picture fits the window and the nav bar works (Home changed the display).
- `adb reconnect` while a window is open: the window got a new session on a new display.
- Not checked: Show (activate), window resize persisting a size, a touch landing on a precise target.
- Desktop side panel lists the emulator's two notifications (keyboard layout, serial console).
- Files tab lists `/sdcard`, opens `Download`, and "Save to PC" copies `test note.txt` to
  `Downloads/<app name>`; a second save writes `test note (1).txt`.
- Quick settings card: Auto-rotate switches `accelerometer_rotation` 0 → 1 → 0; brightness + sets
  `screen_brightness` 102 → 127. Reading right after a click can race the write on a busy emulator.
- Apps tab with "System apps" on: the 18 launcher apps come first with the phone's own names and icons.
- Notification feed: `adb shell 'cmd notification post -t "Title" tag "Body"'` gives a `[phone]` line in the
  log dock on the next poll (30 s).
- Companion app: "Install companion" installs it and turns on notification access with no tap on the phone.
  A test SMS (`adb emu sms send 5551234 "Lunch at noon?"`) then shows "Mark as read", "Reply…" and Dismiss.
  Reply sent the typed text into the Messages conversation; Mark as read and Dismiss cleared their notifications.
- The helper script also posts mouse-wheel (`WM_MOUSEWHEEL` with screen coordinates) and typed characters
  (`WM_CHAR`); both reach GPUI. Removing a row shortens a scrolled panel, so re-capture before the next click.
