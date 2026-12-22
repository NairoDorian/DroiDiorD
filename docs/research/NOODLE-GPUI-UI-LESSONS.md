# Noodle's GPUI UI layer: lessons for DroiDiorD

Written 2026-12-22. This is a read-only study of Noodle's GPUI editor (`NodeVibeCode-NdVbCd/Noodle`),
compared with DroiDiorD's UI as it stands today. Both pin `gpui-kit = "=0.13.0"`, which is gpui-pre
0.3.16, gpui-component 0.13.0 and gpui-base 0.13.0. Nothing in Noodle was changed or built. Every
claim cites `file:line`. Where a GPUI behaviour is stated, it was checked in the registry sources.
Statements marked *inference* are reasoning, not something Noodle shows.

Scope: the GPUI application and UI layer only. Noodle's engine, nodes and GPU work are left out,
except where they decide how pictures reach the UI.

## Path key

| Prefix | Path |
|---|---|
| `N/` | `C:\Users\Z\Downloads\PROJECTS\NodeVibeCode-NdVbCd\Noodle\` |
| `E/` | `N/apps/editor/src/` (the only GPUI app in Noodle) |
| `ND/` | `C:\Users\Z\Downloads\PROJECTS\NodeVibeCode-NdVbCd\docs\` (Noodle's TRAPS, ROADMAP, architecture) |
| `NP/` | `N/crates/noodle-platform/src/` (native window, tray, processes; no GPUI dependency) |
| `D/` | `C:\Users\Z\Downloads\PROJECTS\SRCPY_GUI_OMEGA\DroiDiorD\` |
| `A/` | `D/apps/droidiord/src/` |
| `gpui/` | `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/gpui-pre-0.3.16/src/` |
| `gpc/` | same registry, `gpui-component-0.13.0/src/` |
| `gpb/` | same registry, `gpui-base-0.13.0/src/` |
| `kit/` | same registry, `gpui-kit-0.13.0/` |

---

## 1. App and window architecture

### 1.1 Startup order

- A release build has no console window (`E/main.rs:1-3`). DroiDiorD does the same (`A/main.rs:8`).
- Before GPUI starts, Noodle hardens the DLL search path (`E/main.rs:209`). It also reaps child
  processes left by a crashed earlier run (`E/main.rs:236`). Then it takes a per-project process
  lease (`E/main.rs:271`).
- When a project fails to open, Noodle opens an untitled project and says why. It does not exit
  (`session_or_untitled`, `E/main.rs:190-206`). A unit test covers this (`E/main.rs:363-385`).
- Inside `application().with_assets(Assets).run`, the order is: globals (`updates::init`,
  `priority_settings::init`), then key bindings, then `Theme::change(Dark)`, then the palette from
  settings (`E/main.rs:274-283`). Only after that is the window opened through
  `gpui_kit::open_window` (`E/main.rs:309`). A `cx.spawn` awaits the open and logs a failure
  (`E/main.rs:318-337`).
- GUI tests can set `NOODLE_WINDOW_SIZE=WxH` in logical pixels. This fixes the first window's size
  (`E/main.rs:285-289`, `E/main.rs:341-344`).

### 1.2 One root entity; render split across modules

- `NodeEditor` is the only root view. It holds every piece of editor state, in one struct that runs
  from `E/node_editor.rs:292` to `E/node_editor.rs:530`. Rendering is spread over modules as `impl NodeEditor` blocks. For
  example: the console panel (`E/node_editor/panels.rs:90`), node search
  (`E/node_editor/search_view.rs:59`), the context menu (`E/node_editor/node_context_menu.rs:80`),
  the tray (`E/node_editor/tray.rs:10`) and perform mode (`E/node_editor/perform.rs:442`).
- Child entities exist only where a gpui-component widget needs its own state. There is one
  `Entity<SliderState>` per numeric inspector parameter (`E/node_editor.rs:250-255`). Filter fields
  use `Entity<InputState>` (`E/node_editor.rs:452`, `E/node_editor.rs:456`). Their `InputEvent::Change`
  subscriptions are made in `new` (`E/node_editor.rs:766-777`).
- DroiDiorD already follows this pattern on purpose (`D/docs/PLAN.md:11`; `A/app.rs:118-195`;
  `A/ui/mod.rs:25-77`).

### 1.3 Global state

- Settings live in a `SettingsGlobal`, and the update machinery in an `UpdateGlobal`. Both are set in
  `updates::init` (`E/node_editor/updates.rs:84-103`). Small accessors read them
  (`E/node_editor/updates.rs:104-111`).
- Every change goes through one function, `change_all_settings`
  (`E/node_editor/updates.rs:118-135`). It calls `cx.update_global` and then saves.
- Results from background probes live in their own Global, `AiRuntimeProbeGlobal`
  (`E/node_editor/ai_settings.rs:26-50`). Background work writes it and the Settings page reads it.
  This works from any window, because no entity has to be borrowed.
- Paint code that has no `cx` reads its colours from a `static PALETTE: RwLock<Palette>`
  (`E/editor_theme.rs:85-89`).

### 1.4 Secondary windows (perform windows)

- Perform mode opens one more window per display and kind. That window is made once, then hidden and
  shown, and never closed. The file says why: "Destroying a GPUI window on Windows logs errors from
  GPUI's own close path, and a show needs the window back at once" (`E/node_editor/perform.rs:12-15`).
- The window's options name the display (`display_id: Some(display.id())`) and the window kind
  (`E/node_editor/perform.rs:96-131`).
- The perform window is opened with the plain `cx.open_window` (`E/node_editor/perform.rs:682-683`),
  not with `gpui_kit::open_window`. So it has no gpui-base `Root`. `gpui_kit::open_window` wraps every
  view in `base::Root` (`kit/src/lib.rs:190-201`). The Root carries focus navigation, the Tab binding
  and the overlay layers, and `Root::update` expects one to be present (`gpb/root.rs:262-265`).
  A bare video window needs none of these.
- `PerformView` holds a `WeakEntity<NodeEditor>` and a `FocusHandle`
  (`E/node_editor/perform.rs:260-276`). It focuses itself when created and again on every show
  (`E/node_editor/perform.rs:276`, `E/node_editor/perform.rs:295`). Esc leaves through `on_key_down`
  (`E/node_editor/perform.rs:299-300`).
- **Registry.** `PerformWindow { handle: WindowHandle<PerformView>, native: Option<NativeWindow>, … }`
  is stored in a map keyed by display and kind (`E/node_editor/perform.rs:339-349`). It is inserted
  when the open task resolves (`E/node_editor/perform.rs:685-701`). A failure goes to the status line
  (`E/node_editor/perform.rs:712`).
- **Close interception.** `window.on_window_should_close` on the perform window hides it instead of
  destroying it (`E/node_editor/perform.rs:279`).
- **The main window's close** asks about unsaved changes. It uses `window.prompt` inside a `spawn_in`
  (`E/node_editor.rs:812-853`). A `close_question_open` flag stops a second prompt
  (`E/node_editor.rs:843`, `E/node_editor.rs:879`). The answer is handled in `close_answered`
  (`E/node_editor.rs:873-912`).
- **Quitting.** In gpui-pre 0.3.16, `QuitMode::Default` quits on Windows only when the last window
  closes (`gpui/app.rs:3584-3592`). DroiDiorD quits explicitly when its main window closes
  (`A/app.rs:310-313`).

### 1.5 Native show, hide and foreground

- GPUI has no "hide window". `noodle-platform` has a `Copy` handle, `NativeWindow(isize)`, taken from
  the raw window handle (`NP/window_visibility.rs:1-11`, `NP/window_visibility.rs:24-26`).
- Its rule is to call `set_shown` *outside* GPUI's own work. Windows answers `ShowWindow` and
  `SetForegroundWindow` at once, with messages to the window procedure. From inside a GPUI update this
  gives "RefCell already borrowed", and the frame is dropped (`NP/window_visibility.rs:5-11`;
  `ND/state/TRAPS.md:468-470`).
- Noodle makes these calls from a `cx.spawn` task, between await points
  (`E/node_editor/tray.rs:80-112`).
- Windows are shown with `SetWindowPos` plus `SWP_SHOWWINDOW`, not with `ShowWindow`
  (`NP/window_visibility.rs:45-47`). Section 8, items 4 and 5, explain why.
- For GPUI's own windows, gpui-pre already wraps the common native actions as `Window` methods:
  `activate_window` (`gpui/window.rs:7600`), `minimize_window` (`gpui/window.rs:7610`),
  `toggle_fullscreen` (`gpui/window.rs:7615`), `set_window_title` (`gpui/window.rs:3670`) and
  `remove_window` (`gpui/window.rs:2972`). On Windows, `activate` uses `ShowWindowAsync` and
  `SetActiveWindow`, plus a simulated Alt key-press so the foreground change is accepted
  (`gpui-pre-windows-0.3.16/src/window.rs:835-880`). A view in another window is reached through
  `WindowHandle::update` (`gpui/window.rs:8357-8390`). `App::windows` (`gpui/app.rs:1714`) and
  `App::active_window` (`gpui/app.rs:1731`) list the open windows.

### 1.6 Tray (decision D-81, `ND/ARCHITECTURE.md:152`)

- The editor starts the tray once, lazily, from its first render (`E/node_editor.rs:1152-1153`;
  guard at `E/node_editor/tray.rs:13-16`). The reason is that the tray needs the native window handle
  (`E/node_editor/tray.rs:17`).
- Tray clicks arrive on an `async_channel::unbounded` (`E/node_editor/tray.rs:19`). A task stored in
  `_tray_task` drains it (`E/node_editor/tray.rs:21-43`). `apply_tray` sends the tray only what
  changed (`E/node_editor/tray.rs:51-79`).
- The tray is built on the `tray-icon` crate (`N/crates/noodle-platform/Cargo.toml:17`;
  `NP/tray.rs:138-140`). Its callback runs on the thread that pumps window messages
  (`NP/tray.rs:64`).

### 1.7 Child processes

- The live engine's process group is a Job Object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`
  (`NP/process_guard.rs:447-451`). `LiveEngine` owns it (`E/node_editor/live/engine.rs:72`) and
  implements `Drop` (`E/node_editor/live/engine.rs:76`).
- DroiDiorD sets `kill_on_drop` only on `adb track-devices` (`D/crates/droidiord-core/src/adb.rs:276`).

---

## 2. Async: background work and its results

Noodle uses three patterns, each for a different kind of work.

1. **Periodic or one-shot UI work.** It runs as `cx.spawn_in(window, async move |this, cx| …)`, and the
   `Task` is stored in a field, so dropping the field cancels it. Examples:
   - console polling, started when the panel opens and stopped with `self.console_task = None`
     (`E/node_editor/panels.rs:37-87`);
   - the load bar (`E/node_editor/load_bar.rs:476-495`);
   - the top bar's close delay, on a `background_executor().timer`
     (`E/node_editor/top_bar/mod.rs:195-237`, timer at 230);
   - GPU detection (`E/node_editor/panels.rs:305-306`).
2. **Blocking I/O inside such a task.** It goes to `cx.background_executor().spawn(…)`, and the task
   awaits it. Examples: reading the log tail (`E/node_editor/panels.rs:58-60`), update checks
   (`E/node_editor/updates.rs:289`, `E/node_editor/updates.rs:352`) and held-back edits
   (`E/node_editor/held_back.rs:242`, `E/node_editor/held_back.rs:280`).
3. **Long-lived socket I/O.** It runs on named `std::thread`s (`E/node_editor/live/engine.rs:301`;
   `E/node_editor/live/worker.rs:366-367`, "noodle-editor-hub-writer"; `E/node_editor/live/lifecycle.rs:299`).
   The threads talk to the UI through three channels (`E/node_editor/live/engine.rs:292-293`):
   - a lossless `std::sync::mpsc` for control messages;
   - an `async_channel::bounded(4)` for frames;
   - a wake channel.

   One UI task loops `while wake_rx.recv().await` (`E/node_editor/live/engine.rs:266-285`). On each
   wake it calls `handle_live_events`. That function drains *all* pending control messages and then
   all pending frames in one entity update (`E/node_editor/hub_sync/mod.rs:255-259`;
   `E/node_editor/live/commands.rs:320-345`).

Other points:
- Long-lived services that need a live window are started from `render` and guarded so they start
  only once: GPU detection, the top bar, the load bar, the tray (`E/node_editor.rs:1147-1153`).
- Starting and stopping the engine was moved off the UI thread (`ND/ROADMAP.md:82`: "off-UI
  `LiveEngine::start`/`stop`").
- When the link ends, the worker sends `LiveControlEvent::Ended(why)`
  (`E/node_editor/live/engine.rs:318`). The UI shows the reason; it does not just stop.

DroiDiorD today:
- One-shot backend calls go through `run` and `run_busy`. These are tokio futures, awaited from a
  detached `spawn_in` (`A/app.rs:426-470`).
- The core event pump batches each burst into one update and one notify (`A/app.rs:375-392`).
- `PhoneWindow` does one entity update per `MirrorEvent` (`A/phone_window.rs:102-106`). It calls
  `cx.notify()` after every event, including `Log` lines and the clipboard (`A/phone_window.rs:149`).

---

## 3. Rendering patterns

- **`+ use<>`** goes on every helper that returns `impl IntoElement`, including the `Option<…>` forms
  (`E/node_editor/search_view.rs:59`, `E/node_editor/search_view.rs:402`;
  `E/node_editor/node_context_menu.rs:80`; `E/node_editor/panels.rs:555`;
  `E/node_editor/value_ladder.rs:385`). DroiDiorD does the same (`D/AGENTS.md:11-12`;
  `A/ui/mod.rs:80`; `A/phone_window.rs:308`).
- **Short builder chains.** The root render builds a mutable `canvas_area` and appends overlays in
  separate statements: the context menu, info panel, find bar, profiler, note dialog, settings and
  more (`E/node_editor.rs:1262-1289`). Noodle sets no stack size: there is none in `N/Cargo.toml`,
  `N/.cargo/config.toml` or `N/apps/editor/build.rs`. DroiDiorD needed a 16 MiB main stack after one
  long chain made a ~580 KB debug frame (`D/AGENTS.md:13-15`).
- **Custom painting.** `render` collects Arc'd data into a `NodeCanvasScene`
  (`E/node_editor.rs:1199-1230`). A `canvas(…)` element paints it (`E/node_editor.rs:1241-1244`).
  Tiles are drawn with `window.paint_image` (`E/node_canvas_paint/painter.rs:165`;
  `E/node_canvas_paint/tiles.rs:66`; `E/node_canvas_paint/viewer.rs:77`; API at `gpui/window.rs:5857`).
- **Derived data is cached** in `Arc`s keyed by their inputs: `HitShapesKey`
  (`E/node_editor.rs:281-290`), `wired_pins` and `hit_shapes` (`E/node_editor.rs:1091-1141`), and the
  per-level tile map in a `RefCell` (`E/node_editor/live/engine.rs:20`,
  `E/node_editor/live/engine.rs:28`; `E/node_editor/live/commands.rs:390-415`). Render then clones
  cheap `Arc`s.
- **Per-frame images.** This path matters most for DroiDiorD.
  1. The reader thread turns RGBA8 into GPUI's BGRA8 in place
     (`E/node_editor/live/worker.rs:424-433`). It builds `Arc<RenderImage>` there, off the UI thread
     (`E/node_editor/live/worker.rs:450`).
  2. The UI swaps the new image into the tile map and collects every image it replaced
     (`E/node_editor/live/commands.rs:493`, `E/node_editor/live/commands.rs:552`).
  3. For each replaced image it calls `cx.drop_image(old, Some(window))`
     (`E/node_editor/live/commands.rs:478-491`).

  What GPUI does underneath: `App::drop_image` frees the image in every window, and takes the window
  being updated as a parameter (`gpui/app.rs:3491-3510`). `Window::drop_image` calls `request_drop`.
  That call defers the free while the image is painted in the rendered or the next frame
  (`gpui/window.rs:1291-1312`, `gpui/window.rs:5995`). Each window keeps at most 64 MiB of inactive
  atlas tiles (`gpui/window.rs:1229`). One 1080x2400 BGRA phone frame is about 10 MB.
- **Ask only for what can be shown.**
  - Noodle asks the engine for tiles at the rate the window's display shows pictures, capped at 60 a
    second (`E/node_editor/tile_pace.rs:1-35`). Measured numbers are at
    `E/node_editor/tile_pace.rs:6-8`, and tests at `E/node_editor/tile_pace.rs:131-144`.
  - The hub shrinks a tile to the width the client shows (`ND/state/TRAPS.md:621-623`).
- **Cost of the CPU path.** Edit-to-tile time grew by about 0.35 ms per node, spent on readback,
  socket and upload as pixels (`N/BREAKS.md:44`). The planned fix is zero-copy D3D11 shared textures
  (`ND/architecture/16-editor.md:78`). The GPUI consumer side is still open: a `gpui-pre-windows`
  LUID adapter and `draw_surfaces` (`ND/ROADMAP.md:400`). In gpui-pre 0.3.16, `surface()` takes only
  a CoreVideo buffer on macOS and iOS (`gpui/elements/surface.rs:13-16`). So on Windows a per-frame
  `RenderImage` upload is the only built-in path.
- **Animation** uses `window.request_animation_frame()` only while something moves
  (`E/node_editor.rs:1166`, `E/node_editor.rs:1195`).
- **Overlays** are `deferred` with explicit priorities (`E/node_editor/value_ladder.rs:376`). The
  test probe is drawn last of all, at priority `usize::MAX` (`E/node_editor/panels.rs:696`,
  `E/node_editor/panels.rs:703`).
- **Lists.** Noodle has no `uniform_list` and no virtual list. It caps instead: the console keeps
  512 KiB and 2000 records and polls every 500 ms (`E/log_console.rs:9-15`). DroiDiorD also caps, at
  400 drawn log rows (`A/ui/logs.rs:16-17`). Both libraries offer virtualization: gpui
  `uniform_list` (`gpui/elements/uniform_list.rs:22`) and gpui-component `v_virtual_list`
  (`gpc/lib.rs:124`). gpui-component's own `Command` palette uses the latter (`gpc/command/state.rs:27`).

---

## 4. Input: actions, keys, focus, mouse

- **Key context and actions.** `KEY_CONTEXT = "NodeEditor"`. Its comment reads: "Bindings here outrank
  gpui-component's root, which takes Tab" (`E/node_editor.rs:76-78`). `actions!` and `bind_keys` are
  at `E/node_editor.rs:80-87`. The listeners are attached with `key_context(...).on_action(...)` on
  the root element (`E/node_editor.rs:1304-1320`).
- **Why the context matters.** In gpui-pre 0.3.16, key *bindings* are dispatched before key-down
  listeners. If the action does not propagate, the key-down listeners never run
  (`gpui/window.rs:7116-7131`, then `finish_dispatch_key_event` at `gpui/window.rs:7133`). gpui-base's
  Root binds `tab`, `shift-tab` and `ctrl-c` in context `"Root"` (`gpb/root.rs:43-50`). Its Tab
  handlers move focus and do not propagate (`gpb/root.rs:268-274`). Its Copy handler propagates when
  no text is selected (`gpb/root.rs:276-285`).
- **Most editor keys** go through one raw `on_key_down` into a pure function,
  `classify_editor_key` (`E/node_editor/input/keys_and_links.rs:79-110`,
  `E/node_editor/input/keys_and_links.rs:516`). A test checks that every shortcut in the documented
  key list `EDITOR_KEYS` is handled (`E/node_editor/input/tests.rs:51-72`).
- **Focus.** Each window's view owns a `FocusHandle`, uses `track_focus`, and focuses itself on open
  and on show (`E/node_editor/perform.rs:276`, `E/node_editor/perform.rs:295`,
  `E/node_editor/perform.rs:313`).
- **Mouse.** Each button gets a down and an up handler. Left and Middle also get `on_mouse_up_out`
  (`E/node_editor.rs:1231-1239`). In gpui-pre:
  - `on_mouse_up` and `on_mouse_move` fire only while the element's hitbox is hovered
    (`gpui/elements/div.rs:209-223`, `gpui/elements/div.rs:302-312`);
  - `on_mouse_up_out` fires in the capture phase when the pointer is *not* over the element
    (`gpui/elements/div.rs:282-296`).
- **Drags that leave the element.** Noodle hit this trap (`ND/state/TRAPS.md:604-609`). While a drag
  is held, it adds a zero-size `canvas` whose paint step registers *window* listeners,
  `window.on_mouse_event::<MouseMoveEvent>` and `::<MouseUpEvent>`. These hear every move and every
  release wherever the pointer is (`E/node_editor/value_ladder.rs:380-431`). On Windows, GPUI captures
  the mouse while a button is held, so the window keeps getting events outside its frame
  (`gpui-pre-windows-0.3.16/src/events.rs:489`, `:519`).
- **The wheel.** On Windows, GPUI reports Shift+wheel as a sideways scroll (`delta.x`)
  (`ND/state/TRAPS.md:616-620`).
- **Command palette.** Noodle's Tab menu is hand-made. A pure filter keyed by a typed context
  (`E/node_search.rs:23-65`) feeds a view (`E/node_editor/search_view.rs:56-59`). The
  `OpenNodeSearch` action opens it (`E/node_editor.rs:80-87`). gpui-component 0.13 ships a ready
  `Command` component: `Command::new(&Entity<CommandState>)`, `.items(...)`, `.group(...)`
  (`gpc/command/command.rs:64-108`; `gpc/command/mod.rs:12-13`).
- **Global hotkeys.** Noodle has none. DroiDiorD lists them as not ported, with a plan
  (`D/docs/PLAN.md:73`, `D/docs/PLAN.md:111`). *Inference*: Noodle's tray, whose callback runs on a
  message-pump thread (`NP/tray.rs:64`), shows a working shape for a `RegisterHotKey` thread.

---

## 5. Theming, components, i18n, fonts, icons, DPI

- **Theme.**
  - `Theme::change(ThemeMode::Dark, None, cx)` runs first, then `apply_kit_theme_with_interface`
    (`E/main.rs:281-283`). That function applies palette overrides from settings
    (`E/editor_theme.rs:55`) and the corner radius from the interface settings
    (`E/editor_theme.rs:276-294`).
  - The radius is read back from the `Theme` global (`E/editor_theme.rs:260-261`).
  - When the setting changes in Settings, the theme is applied again
    (`E/node_editor/load_bar.rs:688-689`).
  - `Theme::change` itself only edits the global (`gpc/theme/mod.rs:419-429`).
  - DroiDiorD sets an `ActivePalette` global and then changes the kit theme (`A/theme.rs:211-219`).
- **gpui-component parts Noodle uses:**
  - `setting` pages (`E/node_editor/ai_settings.rs:13`; `E/node_editor/engine_settings.rs:91-125`;
    `E/node_editor/load_bar.rs:651`);
  - `slider` (`E/node_editor.rs:17`, `E/node_editor.rs:255`);
  - `input` (`E/node_editor.rs:452-456`);
  - `button` and `progress` (`E/node_editor/updates.rs:19-20`);
  - `IconName` (`E/node_editor/inspector_view/sections.rs:95`);
  - the kit's bundled assets (`E/main.rs:275`).
- **Fonts.** Numbers and values use `cx.theme().mono_font_family`
  (`E/node_editor/inspector_view/formula_strip.rs:50`, `:134`; `E/node_editor/status_bar/bar.rs:78`).
  Painted text uses `window.text_style().font()` (`E/node_canvas_paint/overlay.rs:261`;
  `E/node_canvas_paint/viewer.rs:161`). DroiDiorD's log dock does the same (`A/ui/logs.rs:35`).
- **i18n.** Noodle's editor has none: there is no `rust_i18n` or `fluent` under `N/apps/editor`.
  gpui-component uses `rust_i18n` internally (`gpc/command/state.rs:13`). Noodle keeps a fork of
  `rust-i18n-support` for that dependency (`N/Cargo.toml:222`).
- **DPI.**
  - The editor reads `window.scale_factor()` each render (`E/node_editor.rs:1180`) and lays out in
    logical pixels.
  - Captures are DPI-aware, through `SetProcessDPIAware` and `GetDpiForWindow`
    (`N/scripts/gui/Capture-Window.ps1:31-37`, `:104-109`).
  - A text height guessed in logical pixels was wrong at 250 %. The rule now is to measure the pitch
    from a capture (`ND/state/TRAPS.md:459-464`).
  - DroiDiorD already converts window size to device pixels before resizing the virtual display
    (`A/phone_window.rs:161-165`).

---

## 6. Settings, notifications, dialogs

- **Settings.**
  - One write path, `change_all_settings`, sets the Global and saves
    (`E/node_editor/updates.rs:118-135`).
  - Pages are declared with gpui-component's `SettingPage`, `SettingGroup`, `SettingItem` and
    `SettingField`. Each field takes a getter closure over `&App` that reads the Global, and a setter
    closure that calls `change_all_settings` (`E/node_editor/engine_settings.rs:82-83`,
    `E/node_editor/engine_settings.rs:91-125`).
  - The field API is: `switch(Fn(&App)->bool, Fn(bool,&mut App))` (`gpc/setting/fields/mod.rs:156-159`),
    `input` (`:176`), `dropdown` (`:188`), a custom `render` (`:248`) and `number_input` (`:263`).
  - A failed settings save is logged as a warning (`E/node_editor/updates.rs:131`). Startup
    failures, such as a failed recent-projects save, are joined into one status line
    (`E/node_editor.rs:790-810`).
  - DroiDiorD's Settings tab is built by hand (`A/ui/settings.rs`, 460 lines). Its writes drop
    errors: `let _ = …store.set_setting(…)` (`A/ui/settings.rs:158`, `A/ui/settings.rs:209`;
    `A/ui/mirror.rs:264`, `A/ui/mirror.rs:328`; `A/updates.rs:82`, `A/updates.rs:87`).
- **Notifications.**
  - Noodle shows no toasts. One `EditorStatus` (Info or Error, `E/node_editor.rs:231-249`) is recorded
    on every render (`E/node_editor.rs:1145`) into a `StatusHistory`: a `VecDeque` with an `open`
    flag that drops a repeat of the same text (`E/node_editor/status_bar/mod.rs:60-102`). The status
    bar can open that history.
  - DroiDiorD uses gpui-component toasts through `window.push_notification` (`A/app.rs:474-478`). They
    leave no trace once they fade.
- **Dialogs.** Noodle uses the native `window.prompt` for the close question
  (`E/node_editor.rs:845-853`). Its other panels are in-window overlays: note editor, settings, info
  (`E/node_editor.rs:1276-1283`). DroiDiorD uses `window.prompt` (`A/app.rs:1238`) and its own modal
  (`A/ui/mod.rs:39`, `A/ui/mod.rs:172`).

---

## 7. UI testing

- Noodle has **no** gpui `TestAppContext` or `#[gpui_kit::test]` test: none of those names appear
  under `N/apps` or `N/crates`. Its UI is verified in two ways.
  1. **Unit tests of the pure logic behind the UI.**
     - key classification against the documented keys (`E/node_editor/input/tests.rs:51-72`);
     - pacing (`E/node_editor/tile_pace.rs:131-144`);
     - startup fallback (`E/main.rs:363-385`);
     - the live link, through a test constructor (`E/node_editor/live/engine.rs:235`);
     - status and top-bar tests (`E/node_editor/status_bar/tests.rs`, `E/node_editor/top_bar/tests.rs`).
  2. **Real-GUI scripts.** 22 PowerShell scripts in `N/scripts/gui`, built on `GuiHarness.ps1`
     (`Initialize-GuiSession` at `:82`, `Wait-GuiLayout` at `:32`, `Get-BitmapDifference` at `:249`).
     They rely on two mechanisms:
     - With `NOODLE_GUI_LAYOUT` set, the editor writes the rectangles it drew each frame, with names,
       to a JSON layout file (`E/gui_layout.rs:1`). A deferred probe drawn after everything else
       writes it (`E/node_editor/panels.rs:547-555`). Scripts click by name and assert rectangles.
     - `Capture-Window.ps1` uses `PrintWindow` with `PW_RENDERFULLCONTENT`, which captures GPUI's
       DirectX 11 window without bringing it to the front
       (`N/scripts/gui/Capture-Window.ps1:7-13`, `:95`). It can crop a client area given in logical
       pixels, scaled by the window's DPI (`:104-109`).
- **Traps that GUI tests hit:**
  - an AZERTY keyboard types `"` for `3`, so type characters through `VkKeyScanW`
    (`ND/state/TRAPS.md:447-450`);
  - runs move the owner's mouse and need the foreground (`:471-473`);
  - build before the smoke run (`:474-479`);
  - `MainWindowHandle` can be the debug console (`:480-481`);
  - wait on the program, never a fixed time (`:506-517`);
  - a second instance writes the same layout file (`:535-537`);
  - use `pwsh`, never Windows PowerShell 5.1 (`:547-549`);
  - pop-ups are separate OS windows, so a capture misses them (`:627-628`);
  - another application using the GPU slows latency about 1.6 times (`:452-457`).
- gpui-kit offers headless UI tests through `#[gpui_kit::test]` and `gpui_kit::test::{TestWindowExt,
  TestAppContextExt, …}`, including `simulate_window_resize` (`kit/TESTING.md:1-9`,
  `kit/TESTING.md:146`). DroiDiorD already enables `test-support` as a dev-dependency
  (`A/../Cargo.toml:30`). It has no such test yet. Its pure key mapping is tested
  (`D/crates/droidiord-mirror/src/keys.rs:92-102`).

---

## 8. Every GPUI pitfall recorded by Noodle

`N/AGENTS.md` holds one GPUI rule: nothing below `apps/` depends on GPUI (`N/AGENTS.md:186`).
`N/BREAKS.md` holds two GPUI-related entries; both are resolved. The rest live in
`ND/state/TRAPS.md` and in source headers.

1. **No `ShowWindow` or `SetForegroundWindow` inside a GPUI update.** The message re-enters GPUI's
   `WndProc` while the app is borrowed, and the frame is dropped (`ND/state/TRAPS.md:468-470`;
   `NP/window_visibility.rs:5-11`).
2. **GPUI cannot hide a window.** Use a native call, and show with `SetWindowPos` plus
   `SWP_SHOWWINDOW` (`NP/window_visibility.rs:1-3`, `:45-47`).
3. **Destroying a GPUI window on Windows logs errors from GPUI's close path.** So keep a window you
   need again, and hide it (`E/node_editor/perform.rs:12-15`).
4. **GPUI windows get the wrong size on offset secondary displays.** Size them through the monitor
   bounds (`ND/state/TRAPS.md:466-467`).
5. **A new window can be moved or maximized at its first `ShowWindow`.** A Windhawk mod, or Windows
   11's "Open apps maximized" setting, can do this. The cure: open hidden, reveal in place, and undo
   a maximize nobody asked for (`ND/state/TRAPS.md:571-589`).
6. **Mouse-move listeners only hear the pointer while it is over their element.** Use window
   listeners during a drag (`ND/state/TRAPS.md:604-609`). `on_mouse_up` has the same hover gate
   (`gpui/elements/div.rs:216-218`).
7. **Shift+wheel arrives as a sideways scroll** (`delta.x`) on Windows (`ND/state/TRAPS.md:616-620`).
8. **gpui-component's Root takes Tab.** Bind keys that must win in a deeper key context
   (`E/node_editor.rs:76-77`; `gpb/root.rs:43-50`).
9. **A window presents at the compositor's pace, not the display's.** Judge cadence full screen
   (`ND/state/TRAPS.md:610-615`).
10. **A GPUI bump that looks slower may only be a busy machine.** Moving from GPUI 0.3.12 to 0.3.14
    looked like a regression. An A/B test on a quiet machine showed the newer build faster
    (`N/BREAKS.md:38-44`). Read GPU load before judging latency (`ND/state/TRAPS.md:452-457`).
11. **Feature unification must match**, or `cargo build -p` and the gate rebuild GPUI for each other
    (`ND/state/TRAPS.md:288-289`).
12. **GPUI's macOS font stack hit a compiler crash** (ICE) in `pathfinder_simd` on aarch64 nightly. It
    is resolved by version 0.5.7 (`N/BREAKS.md:75-82`). This affects macOS only.
13. **Text height at high DPI** must be measured from a capture, not guessed
    (`ND/state/TRAPS.md:459-464`).
14. **Pop-ups are separate OS windows** for capture and automation (`ND/state/TRAPS.md:627-628`).
15. *From the GPUI sources, not Noodle's docs:* in 0.3.16, `surface()` is macOS-only
    (`gpui/elements/surface.rs:13-16`). Zero-copy video on Windows needs a GPUI fork, which is
    Noodle's open item (`ND/ROADMAP.md:400`).

---

## 9. What DroiDiorD's current code already gets wrong

These were checked against the gpui-pre sources named.

1. **A phone touch can get stuck down.**
   - Cause: `PhoneWindow` attaches `on_mouse_up(Left)` and `on_mouse_move` to the `screen` div only
     (`A/phone_window.rs:331-335`). Both fire only while that div is hovered
     (`gpui/elements/div.rs:216-218`, `:308`).
   - Effect: a drag released over the navigation bar, or outside the window, never sends
     `ACTION_UP`, and moves outside the div are lost. The clamping in `device_position` was written
     so "drags end cleanly" (`A/phone_window.rs:195-196`), but it never receives those events.
   - Noodle's fix: `on_mouse_up_out` (`E/node_editor.rs:1236`) plus window listeners during the drag
     (`E/node_editor/value_ladder.rs:380-431`).
2. **Tab and Shift+Tab never reach the phone.**
   - `keys.rs` maps `"tab" => 61` (`D/crates/droidiord-mirror/src/keys.rs:23`).
   - But phone windows open through `gpui_kit::open_window` (`A/phone_window.rs:38`). Their Root binds
     `tab` and `shift-tab` (`gpb/root.rs:44-45`). Those handlers run before `on_key_down`, and they do
     not propagate (`gpui/window.rs:7116-7131`; `gpb/root.rs:268-274`).
   - The phone view sets no key context of its own (`A/phone_window.rs:343-348`).
3. **Replaced wall previews stay in GPUI's asset cache.** Each refresh inserts a new
   `Arc<Image::from_bytes(…)>` (`A/ui/wall.rs:36`). The old one is never released with
   `Image::remove_asset` (`gpui/platform.rs:3668-3669`). Its decoded pixels stay in `loading_assets`
   (`gpui/elements/img.rs:540`; `gpui/app.rs:3388-3390`). This is a GPUI rule, not a Noodle note.
4. **The phone window re-renders for every log line.** `cx.notify()` runs for every `MirrorEvent`,
   including `Log` (`A/phone_window.rs:143`, `A/phone_window.rs:149`). There is one update per event
   (`A/phone_window.rs:102-106`). Noodle and DroiDiorD's own core pump drain and then notify once per
   batch (`E/node_editor/hub_sync/mod.rs:255-259`; `A/app.rs:375-392`).

Rules already followed: Win32 calls happen off the GPUI update, on the backend runtime
(`D/AGENTS.md:16-17`; `A/ui/desktop.rs:119-126`). The replaced phone frame is dropped
(`A/phone_window.rs:135-138`). Frames are latest-wins, with one pending flag
(`D/crates/droidiord-mirror/src/session.rs:383-388`). The resize is debounced on a timer task held in
a field (`A/phone_window.rs:169-179`). Scale factor is applied (`A/phone_window.rs:164`).

---

## Apply to DroiDiorD

Ranked by value for the next milestone: several live phone windows, a taskbar, settings,
notifications, a file manager and a palette. Effort: S is under a day, M is a few days, L is a week
or more.

| # | Lesson | Noodle evidence | Where in DroiDiorD | Effort |
|---|---|---|---|---|
| 1 | End every touch: add `on_mouse_up_out(Left)`, and while `pressed` is set, add window listeners for move and up (a zero-size `canvas` whose paint step registers `window.on_mouse_event`) | `E/node_editor.rs:1236`; `E/node_editor/value_ladder.rs:380-431`; `ND/state/TRAPS.md:604-609` | `A/phone_window.rs:331-335`, `:240-255` | S |
| 2 | Give the phone its own key context and bind `tab` and `shift-tab` there to phone actions. Or open phone windows with plain `cx.open_window`, without a Root, as perform windows are | `E/node_editor.rs:76-87`; `E/node_editor/perform.rs:682-683`; `gpb/root.rs:43-50`, `:268-274` | `A/phone_window.rs:38`, `:343-348` | S |
| 3 | Keep a window registry for the taskbar: a `WindowHandle<PhoneWindow>` keyed by (serial, package); a `WeakEntity` back to the app; register on open, remove on close; focus and minimize through `WindowHandle::update` and `activate_window`/`minimize_window`, not Win32 | `E/node_editor/perform.rs:260-276`, `:339-349`, `:685-712`; `gpui/window.rs:7600`, `:7610`, `:8390` | `A/phone_window.rs:31-47` drops the handle; `A/app.rs:171` tracks only scrcpy.exe windows | M |
| 4 | Make native calls on GPUI's own windows (hide, reveal in place, fit to a monitor) only from a task, between awaits, through a `Copy` handle type | `NP/window_visibility.rs:5-11`, `:24-26`, `:45-47`; `E/node_editor/tray.rs:80-112`; `ND/state/TRAPS.md:466-470` | extends `D/AGENTS.md:16-17` to `PhoneWindow` and future windows | S |
| 5 | Batch window events: drain all pending `MirrorEvent`s per wake and notify once; skip notify for `Log` | `E/node_editor/hub_sync/mod.rs:255-259`; `E/node_editor/live/commands.rs:320-345` | `A/phone_window.rs:102-106`, `:143`, `:149` | S |
| 6 | Pace each stream to what it shows: frames per second up to the display's refresh rate, size up to the drawn size, and less for windows that are minimized or not active (`observe_window_activation`, `gpui/app/context.rs:410`) | `E/node_editor/tile_pace.rs:1-35`; `ND/state/TRAPS.md:621-623` | `MirrorOptions` built at `A/phone_window.rs:368-377` | M |
| 7 | Move settings to a Global with one write path; build pages with gpui-component `setting`, so any window can read and write them. Go one step past Noodle, which only logs a failed save: show the failure to the user | `E/node_editor/updates.rs:84-135`; `E/node_editor/engine_settings.rs:82-125`; `gpc/setting/fields/mod.rs:156-267` | `A/ui/settings.rs`; `let _ = store.set_setting` at `A/ui/settings.rs:158`, `:209`, `A/ui/mirror.rs:264`, `:328`, `A/updates.rs:82`, `:87` | M |
| 8 | Build the notification center as a history: record each info, success or error into a bounded `VecDeque` Global that drops repeats, keep the toasts, and add a panel listing the history | `E/node_editor/status_bar/mod.rs:60-102`; `E/node_editor.rs:1145` | `A/app.rs:474-478` | S |
| 9 | Add a tray and close-to-tray for the DeX shell: start the tray once after the window exists; send its actions over a channel drained by a stored task; ask on close instead of quitting | `E/node_editor/tray.rs:11-79`, `:113-159`; `NP/tray.rs:64`; `E/node_editor.rs:812-853` | `A/app.rs:310-313` quits on close | M |
| 10 | Build a real-GUI test channel: an env variable for window size, a layout file written by a deferred probe drawn last, a DPI-aware `PrintWindow` capture, and scripts that wait on the app | `E/main.rs:341-344`; `E/node_editor/panels.rs:547-555`, `:696-703`; `N/scripts/gui/Capture-Window.ps1:7-13`, `:95-109`; `ND/state/TRAPS.md:506-517` | none yet in DroiDiorD | M |
| 11 | Write headless `#[gpui_kit::test]` tests for view flows, plus pure classifiers tested against documented key lists | `kit/TESTING.md:1-9`, `:146`; `E/node_editor/input/tests.rs:51-72` | `test-support` already enabled at `A/../Cargo.toml:30` | S–M |
| 12 | Release replaced decoded images: `Image::remove_asset` for previews; `drop_image` for every `RenderImage` swapped out, including a future live wall of thumbnails | `E/node_editor/live/commands.rs:478-491`, `:552`; `gpui/platform.rs:3668` | `A/ui/wall.rs:36` | S |
| 13 | Use gpui-component's `Command` for the palette, opened by an action bound in `KEY_CONTEXT`; hand-roll only for context-typed results, as Noodle's node search is | `gpc/command/command.rs:64-108`; `E/node_editor.rs:80-87`; `E/node_search.rs:23-65` | actions at `A/app.rs:33-44` | M |
| 14 | Virtualize long lists (app grid, file manager, logs) with `uniform_list` or `v_virtual_list` instead of caps | caps only: `E/log_console.rs:9-15`; APIs at `gpui/elements/uniform_list.rs:22`, `gpc/lib.rs:124` | `A/ui/desktop.rs:769`, `A/ui/logs.rs:16-17`; future file manager | M |
| 15 | Cache derived render data in `Arc`s keyed by its inputs, so render clones instead of recomputing | `E/node_editor.rs:281-290`, `:1091-1141`; `E/node_editor/live/commands.rs:390-415` | `A/ui/logs.rs:32` filters every render | S |
| 16 | Start window-dependent services once, guarded, from the first render | `E/node_editor.rs:1147-1153` | tray, display list, per-window probes | S |
| 17 | Put spawned scrcpy processes in a Job Object with kill-on-close, and reap stale ones at start. The adb server must stay outside the job (`D/AGENTS.md:18-19`) | `NP/process_guard.rs:447-451`; `E/main.rs:236` | `D/crates/droidiord-core/src/adb.rs:276` | M |
| 18 | Never fail startup silently: open in a degraded state and say why | `E/main.rs:190-206`, `:363-385` | already partly done: `A/app.rs:406-410` | S |
| 19 | Zero-copy video, later: decoder D3D11 texture to GPUI. This needs a `gpui-pre-windows` fork, the same open item Noodle has | `ND/architecture/16-editor.md:78`; `ND/ROADMAP.md:400`; `N/BREAKS.md:44`; `gpui/elements/surface.rs:13-16` | `D/crates/droidiord-mirror` decoder; `A/phone_window.rs:131-138` | L |

Not covered here: Noodle's engine, nodes and CUDA work; its web client; macOS and Linux behaviour.
Nothing was run. Each claim above is a reading of source and docs as they stood on 2026-12-22.
