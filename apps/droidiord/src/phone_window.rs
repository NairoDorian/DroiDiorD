//! A phone screen or a phone app rendered inside a native window: DroiDiorD
//! talks to scrcpy-server itself (`droidiord-mirror`), decodes the video and
//! paints each frame, and turns mouse, wheel and keyboard input into scrcpy
//! control messages. App windows run on their own virtual display, which
//! follows the window size.

use droidiord_core::Core;
use droidiord_mirror::keys::{self, keycode};
use droidiord_mirror::proto::{Position, action, button};
use droidiord_mirror::{ControlMsg, MirrorEvent, MirrorHandle, MirrorOptions};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, FocusHandle, InteractiveElement as _, IntoElement, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Point, Render,
    RenderImage, ScrollEvent, Styled as _, StyledImage as _, Subscription, Task, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowOptions, canvas, div, img, px, size,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// Key context of a phone screen; Tab and Shift+Tab are unbound there so they reach the phone
/// (a desktop-mode pane sits inside the main window's kit Root).
pub const KEY_CONTEXT: &str = "PhoneScreen";
/// Height of the navigation bar under the screen.
const BAR_HEIGHT: f32 = 40.0;
/// Wait this long after the last window resize before resizing the display.
const RESIZE_SETTLE: Duration = Duration::from_millis(250);
/// MediaCodec refuses larger surfaces on many devices (Android-Dex #132/#133).
const MAX_DISPLAY_SIDE: f32 = 4096.0;

/// Opens a window that mirrors `options` (the main screen, or one app on a
/// new virtual display). `client_size` is the initial window content size.
/// `on_open` gets the window handle once the window exists.
///
/// The window has no gpui-kit `Root`: Root binds Tab and Shift+Tab (focus
/// cycling) and its bindings would swallow keys the phone needs.
pub fn open(
    core: Core,
    options: MirrorOptions,
    title: String,
    client_size: (f32, f32),
    cx: &mut App,
    on_open: impl FnOnce(WindowHandle<PhoneWindow>, &mut gpui_kit::AsyncApp) + 'static,
) {
    let bounds = Bounds::centered(None, size(px(client_size.0), px(client_size.1 + BAR_HEIGHT)), cx);
    let window_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..Default::default() }),
        ..Default::default()
    };
    let open = cx.open_window(window_options, move |window, cx| {
        cx.new(|cx| PhoneWindow::new(core, options, title, None, window, cx))
    });
    cx.spawn(async move |cx| match open.await {
        Ok(handle) => on_open(handle, cx),
        Err(e) => tracing::error!(%e, "a phone window did not open"),
    })
    .detach();
}

/// What a phone window tells the app that opened it.
pub enum PhoneEvent {
    /// The session is running or starting (`true`) or ended (`false`).
    /// The taskbar keeps its own copy: reading the entity from another window's
    /// render would make gpui-pre treat that window as the entity's window.
    Live(bool),
    /// The virtual display now has this size in device pixels.
    DisplayResized(u16, u16),
}

impl gpui_kit::EventEmitter<PhoneEvent> for PhoneWindow {}

/// A window of the built-in engine, as listed on the desktop taskbar.
pub struct AppWindow {
    pub handle: WindowHandle<PhoneWindow>,
    pub serial: String,
    /// `None` for the main screen.
    pub package: Option<String>,
    pub label: String,
    /// A session runs or is starting (see [`PhoneEvent::Live`]).
    pub live: bool,
    _subscriptions: [Subscription; 2],
}

pub struct PhoneWindow {
    title: String,
    core: Core,
    /// What the next (re)connection asks for.
    options: MirrorOptions,
    /// `Some` for an app on its own virtual display: the display follows the window.
    virtual_display: Option<VirtualDisplay>,
    handle: Option<Arc<MirrorHandle>>,
    /// The session ended (or never connected); [`PhoneWindow::reconnect`] starts a new one.
    ended: bool,
    image: Option<Arc<RenderImage>>,
    /// Device frame size of the image on screen.
    frame_size: (u32, u32),
    status: String,
    /// The last position sent while the left button is held (a touch in progress).
    pressed: Option<Position>,
    /// `Some(screen size)` inside a desktop-mode pane, which sets it; `None` owns a whole window.
    embedded: Option<(f32, f32)>,
    /// False while nobody can see the screen (a minimized or covered pane): frames are not converted.
    shown: bool,
    /// Where the screen was painted last, in window coordinates: input is relative to it.
    origin: Rc<Cell<Point<Pixels>>>,
    focus: FocusHandle,
    resize_task: Option<Task<()>>,
    session_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

struct VirtualDisplay {
    last_requested: (u16, u16),
    dpi: u32,
}

impl PhoneWindow {
    /// A phone view: of a whole window (`embedded` is `None`), or of a desktop-mode pane whose
    /// screen area is `embedded` in logical pixels ([`PhoneWindow::set_area`] follows the pane).
    pub fn new(
        core: Core,
        options: MirrorOptions,
        title: String,
        embedded: Option<(f32, f32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let virtual_display = options
            .new_display
            .as_deref()
            .and_then(parse_new_display)
            .map(|(w, h, dpi)| VirtualDisplay { last_requested: (w, h), dpi });

        let resized = cx.observe_window_bounds(window, |view, window, cx| {
            if view.embedded.is_none() {
                view.on_area_changed(window, cx);
            }
        });
        // Alt+Tab with the button held: end the touch so the phone does not see a stuck finger.
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.end_touch();
                cx.notify();
            }
        });
        let mut this = Self {
            title,
            core,
            options,
            virtual_display,
            handle: None,
            ended: false,
            image: None,
            frame_size: (0, 0),
            status: "Connecting…".into(),
            pressed: None,
            embedded,
            shown: true,
            origin: Rc::new(Cell::new(Point::default())),
            focus,
            resize_task: None,
            session_task: None,
            _subscriptions: vec![resized, activation],
        };
        this.connect(window, cx);
        this
    }

    /// Starts a new session after the previous one ended (the device came back).
    /// An app is not force-stopped again, and its display keeps the window's size.
    pub fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ended {
            return;
        }
        if let Some(app) = self.options.start_app.take() {
            self.options.start_app = Some(app.trim_start_matches('+').to_string());
        }
        if let Some(display) = &self.virtual_display {
            let (w, h) = display.last_requested;
            self.options.new_display = Some(format!("{w}x{h}/{}", display.dpi));
        }
        self.handle = None;
        self.frame_size = (0, 0);
        self.status = "Reconnecting…".into();
        self.set_title(window, None);
        self.connect(window, cx);
        cx.emit(PhoneEvent::Live(true));
        cx.notify();
    }

    /// Starts the session in `self.options` and pumps its events into the view.
    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ended = false;
        let options = self.options.clone();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let starting = self.core.spawn_blocking(move || droidiord_mirror::session::start(options, tx));
        self.session_task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = match starting.await {
                Ok(result) => result,
                Err(e) => Err(e.to_string()),
            };
            let ok = this
                .update_in(cx, |view, window, cx| {
                    match result {
                        Ok(handle) => {
                            handle.set_hidden(!view.shown);
                            view.handle = Some(Arc::new(handle));
                        }
                        Err(e) => {
                            view.status = format!("Could not connect: {e}");
                            view.ended = true;
                            view.set_title(window, Some("disconnected"));
                            cx.emit(PhoneEvent::Live(false));
                        }
                    }
                    cx.notify();
                    view.handle.is_some()
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            // Drain everything that is pending per wake-up: one update and at most one repaint.
            while let Some(first) = rx.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = rx.try_recv() {
                    batch.push(more);
                }
                let applied = this.update_in(cx, |view, window, cx| {
                    let mut repaint = false;
                    for event in batch {
                        repaint |= view.on_event(event, window, cx);
                    }
                    if repaint {
                        cx.notify();
                    }
                });
                if applied.is_err() {
                    break;
                }
            }
        }));
    }

    /// Applies one session event; `true` when the window must repaint.
    fn on_event(&mut self, event: MirrorEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match event {
            MirrorEvent::Connected { device_name } => {
                self.status = format!("Connected to {device_name}");
            }
            MirrorEvent::Frame => {
                let Some(frame) = self.handle.as_ref().and_then(|h| h.take_frame()) else { return false };
                let (w, h) = (frame.width, frame.height);
                let Some(buffer) = image::RgbaImage::from_raw(w, h, frame.bgra) else { return false };
                let image = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
                // Free the previous frame's atlas tile now, not when GPUI gets to it.
                if let Some(old) = self.image.replace(image) {
                    let _ = window.drop_image(old);
                }
                let first = self.frame_size == (0, 0);
                self.frame_size = (w, h);
                self.status.clear();
                if first {
                    // A resize made while connecting was held back until now.
                    self.on_area_changed(window, cx);
                }
            }
            MirrorEvent::Clipboard(text) => cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text)),
            MirrorEvent::Log(line) => {
                tracing::debug!(target: "scrcpy_server", "{line}");
                return false;
            }
            MirrorEvent::Ended(reason) => {
                self.status = reason.unwrap_or_else(|| "Stopped".into());
                self.pressed = None;
                self.ended = true;
                self.set_title(window, Some("disconnected"));
                cx.emit(PhoneEvent::Live(false));
            }
        }
        true
    }

    /// The window's title, with `note` in brackets; a pane's title bar is the desktop's to draw.
    fn set_title(&self, window: &mut Window, note: Option<&str>) {
        if self.embedded.is_none() {
            match note {
                Some(note) => window.set_window_title(&format!("{} ({note})", self.title)),
                None => window.set_window_title(&self.title),
            }
        }
    }

    /// Whether the screen can be seen; a hidden one skips converting and uploading frames.
    pub fn set_shown(&mut self, shown: bool) {
        if self.shown != shown {
            self.shown = shown;
            if let Some(handle) = &self.handle {
                handle.set_hidden(!shown);
            }
        }
    }

    /// Gives this view the keyboard.
    pub fn take_focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus, cx);
    }

    /// The screen area: the pane's, or the window content minus the navigation bar.
    fn screen_size(&self, window: &Window) -> (f32, f32) {
        if let Some(area) = self.embedded {
            return area;
        }
        let viewport = window.viewport_size();
        (f32::from(viewport.width), (f32::from(viewport.height) - BAR_HEIGHT).max(1.0))
    }

    /// A desktop-mode pane changed size: the screen follows it (the display after a pause).
    pub fn set_area(&mut self, w: f32, h: f32, window: &mut Window, cx: &mut Context<Self>) {
        let area = (w.max(1.0), h.max(1.0));
        if self.embedded == Some(area) {
            return;
        }
        self.embedded = Some(area);
        self.on_area_changed(window, cx);
        cx.notify();
    }

    /// Debounced: after the user stops resizing, resize the virtual display to
    /// the screen area (in device pixels), then reset the video (Qualcomm encoders
    /// stall after a resize otherwise; Android-Dex #103).
    fn on_area_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(display) = &self.virtual_display else { return };
        // Before the first frame the server has no capture to resize (scrcpy-server
        // 5.0.1 throws and ends the session); the first frame calls this again.
        if self.frame_size == (0, 0) {
            return;
        }
        let (w, h) = self.screen_size(window);
        let scale = window.scale_factor();
        let target = display_size(w * scale, h * scale);
        let from = display.last_requested;
        if target == from {
            return;
        }
        tracing::debug!(viewport = ?(w, h), scale, ?target, ?from, "resizing the virtual display");
        self.resize_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(RESIZE_SETTLE).await;
            let _ = this.update(cx, |view, cx| {
                let Some(handle) = &view.handle else { return };
                if let Some(display) = &mut view.virtual_display {
                    display.last_requested = target;
                }
                handle.send(ControlMsg::ResizeDisplay { width: target.0, height: target.1 });
                handle.send(ControlMsg::ResetVideo);
                cx.emit(PhoneEvent::DisplayResized(target.0, target.1));
            });
        }));
    }

    /// Window position to device position, through the letterboxing of
    /// `ObjectFit::Contain`. `None` outside the picture.
    fn device_position(&self, point: Point<Pixels>, window: &Window) -> Option<Position> {
        let (fw, fh) = self.frame_size;
        if fw == 0 || fh == 0 {
            return None;
        }
        let (sw, sh) = self.screen_size(window);
        let scale = (sw / fw as f32).min(sh / fh as f32);
        let origin = self.origin.get();
        let ox = f32::from(origin.x) + (sw - fw as f32 * scale) / 2.0;
        let oy = f32::from(origin.y) + (sh - fh as f32 * scale) / 2.0;
        let x = (f32::from(point.x) - ox) / scale;
        let y = (f32::from(point.y) - oy) / scale;
        let inside = (0.0..fw as f32).contains(&x) && (0.0..fh as f32).contains(&y);
        // While a button is held, clamp instead of dropping so drags end cleanly.
        if !inside && self.pressed.is_none() {
            return None;
        }
        Some(Position {
            x: x.clamp(0.0, fw as f32 - 1.0) as i32,
            y: y.clamp(0.0, fh as f32 - 1.0) as i32,
            width: fw as u16,
            height: fh as u16,
        })
    }

    fn send(&self, msg: ControlMsg) {
        if let Some(handle) = &self.handle {
            handle.send(msg);
        }
    }

    fn touch(&self, action: u8, position: Position, action_button: u32, buttons: u32) {
        self.send(ControlMsg::InjectTouch {
            action,
            pointer_id: droidiord_mirror::proto::POINTER_ID_MOUSE,
            position,
            pressure: if action == action::UP { 0.0 } else { 1.0 },
            action_button,
            buttons,
        });
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        match event.button {
            // Right click = Back, middle click = Home (scrcpy's defaults).
            MouseButton::Right => self.key_tap(keycode::BACK),
            MouseButton::Middle => self.key_tap(keycode::HOME),
            MouseButton::Left => {
                if let Some(position) = self.device_position(event.position, window) {
                    self.pressed = Some(position);
                    self.touch(action::DOWN, position, button::PRIMARY, button::PRIMARY);
                }
            }
            _ => {}
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, _: &mut Context<Self>) {
        if event.button != MouseButton::Left || self.pressed.is_none() {
            return;
        }
        if let Some(position) = self.device_position(event.position, window) {
            self.pressed = Some(position);
        }
        self.end_touch();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, _: &mut Context<Self>) {
        if self.pressed.is_none() {
            return;
        }
        if let Some(position) = self.device_position(event.position, window) {
            self.pressed = Some(position);
            self.touch(action::MOVE, position, 0, button::PRIMARY);
        }
    }

    /// Lift the finger where it last was, if a touch is in progress.
    fn end_touch(&mut self) {
        if let Some(position) = self.pressed.take() {
            self.touch(action::UP, position, button::PRIMARY, 0);
        }
    }

    /// Window-level move/up listeners: a drag that leaves the video (over the
    /// bar, or outside the window; GPUI captures the mouse on press) still
    /// moves and ends the touch. Div listeners only fire while hovered.
    fn drag_listeners(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let on_move = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() {
                        on_move.update(cx, |view, cx| view.on_mouse_move(event, window, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() {
                        view.update(cx, |view, cx| view.on_mouse_up(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, _: &mut Context<Self>) {
        let Some(position) = self.device_position(event.position, window) else { return };
        // One wheel notch is about one line; scrcpy expects notches.
        let delta = event.delta.pixel_delta(px(20.0));
        let (h, v) = (f32::from(delta.x) / 20.0, f32::from(delta.y) / 20.0);
        if h != 0.0 || v != 0.0 {
            self.send(ControlMsg::InjectScroll { position, hscroll: h, vscroll: v, buttons: 0 });
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let m = &stroke.modifiers;
        if keys::sends_as_text(&stroke.key, m.control, m.alt) {
            let text = stroke
                .key_char
                .clone()
                .unwrap_or_else(|| if stroke.key == "space" { " ".into() } else { stroke.key.clone() });
            self.send(ControlMsg::InjectText(text));
        } else if let Some(code) = keys::android_keycode(&stroke.key) {
            let metastate = keys::metastate(m.shift, m.control, m.alt, m.platform);
            self.send(ControlMsg::InjectKeycode {
                action: action::DOWN,
                keycode: code,
                repeat: u32::from(event.is_held),
                metastate,
            });
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, _: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let m = &stroke.modifiers;
        if keys::sends_as_text(&stroke.key, m.control, m.alt) {
            return;
        }
        if let Some(code) = keys::android_keycode(&stroke.key) {
            let metastate = keys::metastate(m.shift, m.control, m.alt, m.platform);
            self.send(ControlMsg::InjectKeycode { action: action::UP, keycode: code, repeat: 0, metastate });
        }
    }

    pub fn key_tap(&self, code: u32) {
        for action in [action::DOWN, action::UP] {
            self.send(ControlMsg::InjectKeycode { action, keycode: code, repeat: 0, metastate: 0 });
        }
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nav = |id: &'static str, label: &'static str, code: u32, cx: &mut Context<Self>| {
            Button::new(id).ghost().small().label(label).on_click(cx.listener(move |view, _, _, _| view.key_tap(code)))
        };
        h_flex()
            .h(px(BAR_HEIGHT))
            .w_full()
            .justify_center()
            .gap_4()
            .child(nav("back", "Back", keycode::BACK, cx))
            .child(nav("home", "Home", keycode::HOME, cx))
            .child(nav("recents", "Recents", keycode::APP_SWITCH, cx))
    }
}

impl Render for PhoneWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Explicit sizes: this window has no kit Root, and relative sizes let the
        // picture grow to its natural size. `device_position` uses the same geometry.
        let (sw, sh) = self.screen_size(window);
        let origin = self.origin.clone();
        let screen = div()
            .id("screen")
            .relative()
            .w(px(sw))
            .h(px(sh))
            .overflow_hidden()
            .child(
                canvas(move |bounds, _, _| origin.set(bounds.origin), |_, (), _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .bg(gpui_kit::black())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll));
        let screen = match &self.image {
            Some(image) => {
                // Fit by hand: `img().size_full()` drew the frame at its natural size here.
                let (fw, fh) = (self.frame_size.0.max(1) as f32, self.frame_size.1.max(1) as f32);
                let fit = (sw / fw).min(sh / fh);
                screen
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(img(image.clone()).w(px(fw * fit)).h(px(fh * fit)).flex_none().object_fit(ObjectFit::Fill))
            }
            None => {
                screen.flex().items_center().justify_center().text_color(gpui_kit::white()).child(self.status.clone())
            }
        };
        let (width, height) = match self.embedded {
            Some((w, h)) => (px(w), px(h)),
            None => (window.viewport_size().width, window.viewport_size().height),
        };
        v_flex()
            .id("phone-window")
            .w(width)
            .h(height)
            // No kit Root, so no themed background: the bar's light labels need a dark one.
            .bg(gpui_kit::black())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .child(Self::drag_listeners(cx))
            .child(screen)
            .when(self.embedded.is_none(), |el| el.child(self.render_bar(cx)))
    }
}

/// `WxH/DPI` (as passed to `new_display`) to its parts.
fn parse_new_display(spec: &str) -> Option<(u16, u16, u32)> {
    let (dims, dpi) = spec.split_once('/').unwrap_or((spec, "0"));
    let (w, h) = dims.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, dpi.parse().ok()?))
}

/// A display size for a window area in device pixels: multiples of 8 (what
/// encoders like), at least 320 and at most [`MAX_DISPLAY_SIDE`] per side.
fn display_size(w: f32, h: f32) -> (u16, u16) {
    let fit = |v: f32| ((v.clamp(320.0, MAX_DISPLAY_SIDE) as u16) / 8) * 8;
    (fit(w), fit(h))
}

impl crate::app::DroidApp {
    /// Mirrors the selected device's main screen in an app window.
    pub fn open_screen_in_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        let title = format!("{} — {}", self.device_label(&serial), brand::NAME);
        let options = MirrorOptions { serial: serial.clone(), max_size: 1920, stay_awake: true, ..Default::default() };
        let label = self.device_label(&serial);
        self.open_registered(options, title, (420.0, 880.0), label, cx);
    }

    /// Opens `package` on its own virtual display, shown in an app window that
    /// the display follows when resized. The display gets the size the app had
    /// last time with this form factor.
    pub fn open_app_in_app(
        &mut self,
        package: String,
        label: String,
        form_factor: &str,
        force_stop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((options, client)) = self.app_session(package, form_factor, force_stop, window, cx) else { return };
        self.open_registered(options, label.clone(), client, label, cx);
    }

    /// The session for `package` on its own virtual display of the selected device, and the
    /// screen size in logical pixels that shows it 1:1. The display gets the size the app had
    /// last time with this form factor. `None` (and a warning) without a device.
    pub(crate) fn app_session(
        &mut self,
        package: String,
        form_factor: &str,
        force_stop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(MirrorOptions, (f32, f32))> {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return None;
        };
        let ff = droidiord_core::dex::form_factor(form_factor);
        let (w, h, dpi) =
            self.store.app_size(&serial, &package, ff.id).ok().flatten().unwrap_or((ff.width, ff.height, ff.dpi));
        let _ = self.store.record_app_launch(&serial, &package, ff.id, w, h, dpi);
        let scale = window.scale_factor();
        // Window in logical pixels so the display is w × h device pixels.
        let client = (w as f32 / scale, h as f32 / scale);
        let (bit_rate, max_fps) = self.shell.stream();
        let options = MirrorOptions {
            serial,
            video_bit_rate: Some(bit_rate),
            max_fps: max_fps.map(|f| f.min(u16::MAX as u32) as u16),
            new_display: Some(format!("{w}x{h}/{dpi}")),
            start_app: Some(if force_stop { format!("+{package}") } else { package }),
            ..Default::default()
        };
        Some((options, client))
    }

    /// Opens a phone window and lists it in [`DroidApp::app_windows`] until it closes.
    fn open_registered(
        &mut self,
        options: MirrorOptions,
        title: String,
        client: (f32, f32),
        label: String,
        cx: &mut Context<Self>,
    ) {
        let app = cx.weak_entity();
        let serial = options.serial.clone();
        let package = options.start_app.as_ref().map(|p| p.trim_start_matches('+').to_string());
        open(self.core.clone(), options, title, client, cx, move |handle, cx| {
            let _ = app.update(cx, |app, cx| app.register_window(handle, serial, package, label, cx));
        });
    }

    fn register_window(
        &mut self,
        handle: WindowHandle<PhoneWindow>,
        serial: String,
        package: Option<String>,
        label: String,
        cx: &mut Context<Self>,
    ) {
        let Ok(view) = handle.entity(cx) else { return };
        let (size_serial, size_package) = (serial.clone(), package.clone());
        let events = cx.subscribe(&view, move |app, _, event: &PhoneEvent, cx| match event {
            PhoneEvent::Live(live) => {
                if let Some(w) = app.app_windows.iter_mut().find(|w| w.handle == handle) {
                    w.live = *live;
                }
                cx.notify();
            }
            PhoneEvent::DisplayResized(w, h) => {
                if let Some(package) = &size_package {
                    let _ = app.store.set_app_size(&size_serial, package, u32::from(*w), u32::from(*h));
                }
            }
        });
        let closed = cx.observe_release(&view, move |app, _, cx| {
            app.app_windows.retain(|w| w.handle != handle);
            cx.notify();
        });
        self.app_windows.push(AppWindow {
            handle,
            serial,
            package,
            label,
            live: true,
            _subscriptions: [events, closed],
        });
        cx.notify();
    }

    /// Restarts the ended built-in windows of a device that came back.
    pub fn reconnect_app_windows(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        for w in self.app_windows.iter().filter(|w| w.serial == serial) {
            let _ = w.handle.update(cx, |view, window, cx| view.reconnect(window, cx));
        }
        // Desktop-mode panes live in this (the main) window.
        let panes: Vec<_> = self.desk.panes.iter().filter(|p| p.serial == serial).map(|p| p.view.clone()).collect();
        for view in panes {
            view.update(cx, |view, cx| view.reconnect(window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_display_parses() {
        assert_eq!(parse_new_display("1920x1080/240"), Some((1920, 1080, 240)));
        assert_eq!(parse_new_display("1280x720"), Some((1280, 720, 0)));
        assert_eq!(parse_new_display("bad"), None);
    }

    #[test]
    fn display_size_is_aligned_and_capped() {
        assert_eq!(display_size(1001.0, 5000.0), (1000, 4096));
        assert_eq!(display_size(10.0, 333.0), (320, 328));
    }
}
