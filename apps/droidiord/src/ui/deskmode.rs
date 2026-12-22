//! Desktop mode: the main window becomes a desktop, DeX style (it stays a normal window). Android apps open as
//! windows inside it (each on its own virtual display, through the built-in engine) that move,
//! resize, minimize, maximize and stack like desktop windows; the taskbar lists them.
//!
//! One GPUI window draws everything. Each pane's phone view is a cached view: a video frame
//! repaints its own pane, and every other pane is reused from the frame before.

use crate::app::{DroidApp, NextPane, ToggleDesktopMode};
use crate::phone_window::{PhoneEvent, PhoneWindow};
use crate::theme::{self, alpha};
use droidiord_mirror::MirrorOptions;
use droidiord_mirror::keys::keycode;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription,
    Window, canvas, div, px,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Height of the taskbar at the bottom of the desktop.
pub const TASKBAR: f32 = 48.0;
/// Height of a pane's title bar.
const TITLE: f32 = 32.0;
/// The resize grip in a pane's lower-right corner.
const GRIP: f32 = 16.0;
const MIN_W: f32 = 240.0;
const MIN_H: f32 = 160.0;
/// How much of a pane stays on the desktop when it is dragged past an edge.
const KEEP_VISIBLE: f32 = 96.0;
/// A title-bar drag that brings the pointer this close to an edge snaps the pane there.
const SNAP_EDGE: f32 = 8.0;
/// A snapped pane comes loose once its title bar is dragged this far.
const UNSNAP_DISTANCE: f32 = 6.0;
/// Setting that keeps where each app's pane was, as a map of [`pane_key`] to [`Placement`].
const LAYOUT_KEY: &str = "desk_layout";
/// The phone's own screen (a pane without an app), on the taskbar and in the layout.
const SCREEN_KEY: &str = "@screen";
/// The phone screen pane's first size in logical pixels; the picture keeps its own ratio inside.
const SCREEN_CLIENT: (f32, f32) = (432.0, 936.0);

/// A rectangle in desktop coordinates (logical pixels; the desktop starts at the window's corner).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// Fitted to a desktop of `area`: at least the minimum size, at most the desktop, and the
    /// title bar always reachable.
    fn fitted(self, area: (f32, f32)) -> Rect {
        let w = self.w.clamp(MIN_W, area.0.max(MIN_W));
        let h = self.h.clamp(MIN_H, area.1.max(MIN_H));
        let x = self.x.clamp(KEEP_VISIBLE - w, (area.0 - KEEP_VISIBLE).max(0.0));
        let y = self.y.clamp(0.0, (area.1 - TITLE).max(0.0));
        Rect { x, y, w, h }
    }

    /// The phone screen's size inside a pane of this size.
    fn screen(self) -> (f32, f32) {
        (self.w, (self.h - TITLE).max(1.0))
    }
}

/// Where a pane is snapped: half of the desktop, or all of it (maximized).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Snap {
    Left,
    Right,
    Full,
}

impl Snap {
    fn rect(self, area: (f32, f32)) -> Rect {
        let half = (area.0 / 2.0).floor();
        match self {
            Snap::Left => Rect { x: 0.0, y: 0.0, w: half, h: area.1 },
            Snap::Right => Rect { x: half, y: 0.0, w: area.0 - half, h: area.1 },
            Snap::Full => Rect { x: 0.0, y: 0.0, w: area.0, h: area.1 },
        }
    }

    /// The snap zone under the pointer during a title-bar drag: the top edge maximizes, the
    /// side edges take a half.
    fn at(pointer: (f32, f32), area: (f32, f32)) -> Option<Snap> {
        if pointer.1 <= SNAP_EDGE {
            Some(Snap::Full)
        } else if pointer.0 <= SNAP_EDGE {
            Some(Snap::Left)
        } else if pointer.0 >= area.0 - SNAP_EDGE {
            Some(Snap::Right)
        } else {
            None
        }
    }
}

/// Where an app's pane was, kept across runs: its own (unsnapped) rectangle and its snap.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Placement {
    rect: Rect,
    snap: Option<Snap>,
}

/// The layout key of a pane: its package, or [`SCREEN_KEY`] for the phone's own screen.
fn pane_key(package: Option<&str>) -> String {
    package.unwrap_or(SCREEN_KEY).to_string()
}

/// A desktop window holding one app (or the phone's screen).
pub struct Pane {
    pub id: u64,
    pub view: Entity<PhoneWindow>,
    pub serial: String,
    pub package: Option<String>,
    pub label: String,
    /// Where the pane is now.
    pub rect: Rect,
    /// Set while snapped: the snap, and the rectangle the pane goes back to.
    pub snapped: Option<(Snap, Rect)>,
    pub minimized: bool,
    /// A session runs or is starting (from [`PhoneEvent::Live`]).
    pub live: bool,
    _events: Subscription,
}

impl Pane {
    /// Whether this pane, shown, hides all of `other`.
    fn covers(&self, other: &Pane) -> bool {
        let (a, b) = (self.rect, other.rect);
        !self.minimized && a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h
    }

    fn placement(&self) -> Placement {
        match self.snapped {
            Some((snap, free)) => Placement { rect: free, snap: Some(snap) },
            None => Placement { rect: self.rect, snap: None },
        }
    }
}

/// A title-bar drag (move) or a grip drag (resize) in progress.
#[derive(Clone, Copy)]
struct Drag {
    id: u64,
    resize: bool,
    start: Point<Pixels>,
    from: Rect,
    /// The snap zone under the pointer, shown as a preview and applied on release.
    snap: Option<Snap>,
}

/// Desktop mode's state, kept in [`DroidApp::desk`].
#[derive(Default)]
pub struct Desk {
    pub on: bool,
    /// Bottom to top: the last pane is in front.
    pub panes: Vec<Pane>,
    drag: Option<Drag>,
    next_id: u64,
    /// The desktop's size at the last layout pass.
    area: (f32, f32),
}

impl Desk {
    fn index(&self, id: u64) -> Option<usize> {
        self.panes.iter().position(|p| p.id == id)
    }

    /// The pane showing `package` (or the screen, for `None`) of `serial`.
    fn find(&self, serial: &str, package: Option<&str>) -> Option<u64> {
        self.panes.iter().find(|p| p.serial == serial && p.package.as_deref() == package).map(|p| p.id)
    }

    /// The pane in front that is not minimized.
    fn front(&self) -> Option<u64> {
        self.panes.iter().rev().find(|p| !p.minimized).map(|p| p.id)
    }

    /// Where the next pane opens: cascaded from the top left, wrapping after eight.
    fn cascade(&self) -> (f32, f32) {
        let step = (self.panes.len() % 8) as f32 * 32.0;
        (48.0 + step, 24.0 + step)
    }
}

/// The desktop's size in a window: all of it but the taskbar.
fn desk_area(window: &Window) -> (f32, f32) {
    let viewport = window.viewport_size();
    (f32::from(viewport.width), (f32::from(viewport.height) - TASKBAR).max(MIN_H))
}

/// A pane's first size: the app's display 1:1 (`client`), scaled down to fit 85% of the desktop.
fn first_size(client: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let room = (area.0 * 0.85, area.1 * 0.85 - TITLE);
    let fit = (room.0 / client.0.max(1.0)).min(room.1 / client.1.max(1.0)).min(1.0);
    (client.0 * fit, client.1 * fit + TITLE)
}

impl DroidApp {
    pub fn on_toggle_desktop_mode(&mut self, _: &ToggleDesktopMode, window: &mut Window, cx: &mut Context<Self>) {
        self.set_desktop_mode(!self.desk.on, window, cx);
    }

    /// Enters or leaves desktop mode; the window keeps its size and stays windowed. Leaving keeps the panes' sessions: they show
    /// again on the way back in.
    pub fn set_desktop_mode(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on == on {
            return;
        }
        self.desk.on = on;
        self.desk.drag = None;
        self.start_menu_open = false;
        if !on {
            // Nobody sees the panes until desktop mode is back; `fit_panes` shows them again.
            for pane in &self.desk.panes {
                pane.view.update(cx, |view, _| view.set_shown(false));
            }
        }
        if on && let Some(serial) = self.selected.clone() {
            self.load_app_icons(&serial, window, cx);
        }
        cx.notify();
    }

    /// Opens `package` of the selected device in a pane, or brings its pane to the front: a
    /// second session of the same app would take the activity from the first.
    pub fn open_app_in_pane(
        &mut self,
        package: String,
        label: String,
        form_factor: &str,
        force_stop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_menu_open = false;
        if let Some(serial) = self.selected.as_deref()
            && let Some(id) = self.desk.find(serial, Some(&package))
        {
            return self.raise_pane(id, window, cx);
        }
        let Some((options, client)) = self.app_session(package.clone(), form_factor, force_stop, window, cx) else {
            return;
        };
        self.add_pane(options, Some(package), label, client, window, cx);
    }

    /// Mirrors the selected device's own screen in a pane (one per device).
    pub fn open_screen_in_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        if let Some(id) = self.desk.find(&serial, None) {
            return self.raise_pane(id, window, cx);
        }
        let label = self.device_label(&serial);
        let options = MirrorOptions { serial, max_size: 1920, stay_awake: true, ..Default::default() };
        self.add_pane(options, None, label, SCREEN_CLIENT, window, cx);
    }

    /// Starts `options` in a new pane in front: where this app's pane was last time, or
    /// cascaded at the size that shows `client` (logical pixels) 1:1 when it fits.
    fn add_pane(
        &mut self,
        options: MirrorOptions,
        package: Option<String>,
        label: String,
        client: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = desk_area(window);
        let key = pane_key(package.as_deref());
        let saved = self.store.setting_or::<HashMap<String, Placement>>(LAYOUT_KEY, HashMap::new()).remove(&key);
        let (rect, snapped) = match saved {
            Some(place) => {
                let free = place.rect.fitted(area);
                (place.snap.map_or(free, |snap| snap.rect(area)), place.snap.map(|snap| (snap, free)))
            }
            None => {
                let (w, h) = first_size(client, area);
                let (x, y) = self.desk.cascade();
                (Rect { x, y, w, h }.fitted(area), None)
            }
        };
        let serial = options.serial.clone();
        let core = self.core.clone();
        let title = label.clone();
        let view = cx.new(|cx| PhoneWindow::new(core, options, title, Some(rect.screen()), window, cx));
        self.desk.next_id += 1;
        let id = self.desk.next_id;
        let (size_serial, size_package) = (serial.clone(), package.clone());
        let events = cx.subscribe(&view, move |app, _, event: &PhoneEvent, cx| match event {
            PhoneEvent::Live(live) => {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].live = *live;
                    cx.notify();
                }
            }
            PhoneEvent::DisplayResized(w, h) => {
                if let Some(package) = &size_package {
                    let _ = app.store.set_app_size(&size_serial, package, u32::from(*w), u32::from(*h));
                }
            }
        });
        self.desk.panes.push(Pane {
            id,
            view,
            serial,
            package,
            label,
            rect,
            snapped,
            minimized: false,
            live: true,
            _events: events,
        });
        self.raise_pane(id, window, cx);
    }

    /// Keeps where a pane is for the next time its app opens.
    fn remember_pane(&self, id: u64) {
        let Some(pane) = self.desk.index(id).map(|i| &self.desk.panes[i]) else { return };
        let mut layout = self.store.setting_or::<HashMap<String, Placement>>(LAYOUT_KEY, HashMap::new());
        layout.insert(pane_key(pane.package.as_deref()), pane.placement());
        if let Err(e) = self.store.set_setting(LAYOUT_KEY, &layout) {
            tracing::warn!("could not save the desktop layout: {e}");
        }
    }

    /// Alt+`: the pane in front goes to the back and the next one comes forward.
    pub fn on_next_pane(&mut self, _: &NextPane, window: &mut Window, cx: &mut Context<Self>) {
        if !self.desk.on || self.desk.panes.len() < 2 {
            return;
        }
        if let Some(front) = self.desk.front().and_then(|id| self.desk.index(id)) {
            let pane = self.desk.panes.remove(front);
            self.desk.panes.insert(0, pane);
        }
        if let Some(id) = self.desk.front() {
            self.raise_pane(id, window, cx);
        }
    }

    /// Brings a pane to the front (restoring it if minimized) and gives it the keyboard.
    pub fn raise_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let mut pane = self.desk.panes.remove(i);
        pane.minimized = false;
        pane.view.update(cx, |view, cx| view.take_focus(window, cx));
        self.desk.panes.push(pane);
        cx.notify();
    }

    /// A taskbar click: the pane in front is minimized, any other comes to the front.
    pub fn toggle_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.front() == Some(id) {
            self.minimize_pane(id, cx);
        } else {
            self.raise_pane(id, window, cx);
        }
    }

    fn minimize_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(i) = self.desk.index(id) {
            self.desk.panes[i].minimized = true;
            cx.notify();
        }
    }

    fn toggle_maximize(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let maximized = matches!(self.desk.panes[i].snapped, Some((Snap::Full, _)));
        self.snap_pane(id, if maximized { None } else { Some(Snap::Full) }, window, cx);
    }

    /// Snaps a pane (to a half or the whole desktop), or takes it back to its own rectangle.
    fn snap_pane(&mut self, id: u64, snap: Option<Snap>, window: &mut Window, cx: &mut Context<Self>) {
        let area = desk_area(window);
        let Some(i) = self.desk.index(id) else { return };
        let pane = &mut self.desk.panes[i];
        let free = pane.placement().rect;
        pane.snapped = snap.map(|snap| (snap, free));
        pane.rect = snap.map_or(free.fitted(area), |snap| snap.rect(area));
        let (w, h) = pane.rect.screen();
        pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
        self.remember_pane(id);
        self.raise_pane(id, window, cx);
    }

    /// Closes a pane; dropping its view ends its session.
    fn close_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        self.remember_pane(id);
        self.desk.panes.retain(|p| p.id != id);
        cx.notify();
    }

    fn start_drag(&mut self, id: u64, resize: bool, start: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let from = self.desk.panes[i].rect;
        self.desk.drag = Some(Drag { id, resize, start, from, snap: None });
        self.raise_pane(id, window, cx);
    }

    fn drag_to(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut drag) = self.desk.drag else { return };
        let Some(i) = self.desk.index(drag.id) else { return };
        let area = desk_area(window);
        let pointer = (f32::from(position.x), f32::from(position.y));
        let (dx, dy) = (pointer.0 - f32::from(drag.start.x), pointer.1 - f32::from(drag.start.y));
        let pane = &mut self.desk.panes[i];
        if let Some((_, free)) = pane.snapped {
            if !drag.resize && dx.abs().max(dy.abs()) < UNSNAP_DISTANCE {
                return;
            }
            // A snapped pane comes loose at its own size, under the pointer where it was held.
            pane.snapped = None;
            if !drag.resize {
                let held = ((f32::from(drag.start.x) - drag.from.x) / drag.from.w).clamp(0.0, 1.0);
                drag.from = Rect { x: f32::from(drag.start.x) - free.w * held, y: drag.from.y, ..free };
            }
        }
        let from = drag.from;
        let rect = if drag.resize {
            Rect { w: from.w + dx, h: from.h + dy, ..from }
        } else {
            drag.snap = Snap::at(pointer, area);
            Rect { x: from.x + dx, y: from.y + dy, ..from }
        }
        .fitted(area);
        self.desk.drag = Some(drag);
        if pane.rect != rect {
            let resized = (pane.rect.w, pane.rect.h) != (rect.w, rect.h);
            pane.rect = rect;
            if resized {
                let (w, h) = rect.screen();
                pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
            }
        }
        cx.notify();
    }

    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.desk.drag.take() else { return };
        match drag.snap {
            Some(snap) => self.snap_pane(drag.id, Some(snap), window, cx),
            None => self.remember_pane(drag.id),
        }
        cx.notify();
    }

    /// Keeps panes on the desktop after the window changed size: snapped panes follow it, the
    /// others stay reachable. Also tells each pane whether it can be seen: a minimized pane, or
    /// one wholly under another, skips converting its frames.
    pub(crate) fn fit_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = desk_area(window);
        self.desk.area = area;
        for pane in &mut self.desk.panes {
            let rect = match pane.snapped {
                Some((snap, _)) => snap.rect(area),
                None => pane.rect.fitted(area),
            };
            if rect != pane.rect {
                pane.rect = rect;
                let (w, h) = rect.screen();
                pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
            }
        }
        for (i, pane) in self.desk.panes.iter().enumerate() {
            let shown = !pane.minimized && !self.desk.panes[i + 1..].iter().any(|top| top.covers(pane));
            pane.view.update(cx, |view, _| view.set_shown(shown));
        }
    }

    /// The panes, bottom to top, positioned on the desktop surface.
    pub(crate) fn render_panes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let front = self.desk.front();
        let mut out: Vec<AnyElement> = self
            .desk
            .panes
            .iter()
            .filter(|p| !p.minimized)
            .map(|pane| self.render_pane(pane, front == Some(pane.id), cx))
            .collect();
        if let Some(drag) = self.desk.drag {
            // The snap preview goes under the dragged pane, which is in front.
            if let Some(snap) = drag.snap {
                out.insert(out.len().saturating_sub(1), Self::render_snap_preview(snap.rect(self.desk.area), cx));
            }
            out.push(Self::drag_listeners(cx).into_any_element());
        }
        out
    }

    fn render_snap_preview(r: Rect, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        div()
            .absolute()
            .left(px(r.x + 6.0))
            .top(px(r.y + 6.0))
            .w(px(r.w - 12.0))
            .h(px(r.h - 12.0))
            .rounded(px(12.0))
            .border_2()
            .border_color(alpha(p.accent, 0.7))
            .bg(alpha(p.accent, 0.18))
            .into_any_element()
    }

    fn render_pane(&self, pane: &Pane, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = theme::palette(cx);
        let (id, r) = (pane.id, pane.rect);
        let (sw, sh) = r.screen();
        let body = pane.view.clone().cached(StyleRefinement::default().w(px(sw)).h(px(sh)));
        div()
            .id(ElementId::Name(format!("pane-{id}").into()))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(if focused { alpha(p.accent, 0.8) } else { alpha(gpui_kit::white(), 0.14) })
            .bg(gpui_kit::black())
            .shadow_lg()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    if this.desk.front() != Some(id) {
                        this.raise_pane(id, window, cx);
                    }
                }),
            )
            .child(self.render_title_bar(pane, focused, cx))
            .child(body)
            .child(
                div()
                    .id(ElementId::Name(format!("pane-grip-{id}").into()))
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .w(px(GRIP))
                    .h(px(GRIP))
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            this.start_drag(id, true, e.position, window, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_title_bar(&self, pane: &Pane, focused: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = pane.id;
        let package = pane.package.clone().unwrap_or_default();
        let ended = !pane.live;
        let button = |name: &str, label: &'static str, cx: &mut Context<Self>| {
            Button::new(ElementId::Name(format!("pane-{name}-{id}").into())).xsmall().ghost().label(label).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    match label {
                        "◀" => {
                            if let Some(i) = this.desk.index(id) {
                                this.desk.panes[i].view.read(cx).key_tap(keycode::BACK);
                            }
                        }
                        "–" => this.minimize_pane(id, cx),
                        "□" => this.toggle_maximize(id, window, cx),
                        _ => this.close_pane(id, cx),
                    }
                }),
            )
        };
        h_flex()
            .id(ElementId::Name(format!("pane-title-{id}").into()))
            .flex_none()
            .h(px(TITLE))
            .px_2()
            .gap_2()
            .bg(if focused { alpha(gpui_kit::white(), 0.12) } else { alpha(gpui_kit::white(), 0.06) })
            .text_color(gpui_kit::white())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                    this.start_drag(id, false, e.position, window, cx)
                }),
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if e.click_count() == 2 {
                    this.toggle_maximize(id, window, cx);
                }
            }))
            .child(self.badge(&package, &pane.label, 18.0))
            .child(div().flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::SEMIBOLD).child(if ended {
                format!("{} (disconnected)", pane.label)
            } else {
                pane.label.clone()
            }))
            .child(button("back", "◀", cx))
            .child(button("min", "–", cx))
            .child(button("max", "□", cx))
            .child(button("close", "✕", cx))
    }

    /// Window-level move and up listeners while a pane is dragged: the drag goes on when the
    /// pointer leaves the title bar or the grip.
    fn drag_listeners(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let app = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let on_move = app.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.bubble() {
                        on_move.update(cx, |app, cx| app.drag_to(event.position, window, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() {
                        app.update(cx, |app, cx| app.end_drag(window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Taskbar buttons for the panes, in the order they opened.
    pub(crate) fn render_pane_tasks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let front = self.desk.front();
        let mut panes: Vec<&Pane> = self.desk.panes.iter().collect();
        panes.sort_by_key(|p| p.id);
        panes
            .into_iter()
            .map(|pane| {
                let id = pane.id;
                let package = pane.package.clone().unwrap_or_default();
                h_flex()
                    .id(ElementId::Name(format!("pane-task-{id}").into()))
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(alpha(theme::sky(), if front == Some(id) { 0.32 } else { 0.14 }))
                    .when(pane.minimized, |el| el.opacity(0.6))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.12)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_pane(id, window, cx)))
                    .child(self.badge(&package, &pane.label, 22.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(gpui_kit::white())
                            .max_w(px(120.0))
                            .truncate()
                            .child(pane.label.clone()),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_stay_reachable_and_at_least_minimum_size() {
        let area = (1000.0, 700.0);
        let r = Rect { x: -900.0, y: -50.0, w: 10.0, h: 5000.0 }.fitted(area);
        assert_eq!((r.w, r.h), (MIN_W, 700.0));
        assert_eq!(r.x, KEEP_VISIBLE - MIN_W, "a sliver stays on screen");
        assert_eq!(r.y, 0.0, "the title bar never goes above the desktop");
        let r = Rect { x: 5000.0, y: 5000.0, w: 400.0, h: 300.0 }.fitted(area);
        assert_eq!((r.x, r.y), (1000.0 - KEEP_VISIBLE, 700.0 - TITLE));
    }

    #[test]
    fn edges_snap_to_halves_and_the_top_maximizes() {
        let area = (1921.0, 1032.0);
        assert_eq!(Snap::at((0.0, 500.0), area), Some(Snap::Left));
        assert_eq!(Snap::at((1920.0, 500.0), area), Some(Snap::Right));
        assert_eq!(Snap::at((900.0, 0.0), area), Some(Snap::Full));
        assert_eq!(Snap::at((0.0, 0.0), area), Some(Snap::Full), "the top corner maximizes");
        assert_eq!(Snap::at((900.0, 500.0), area), None);
        // The halves cover the desktop without a gap or an overlap.
        let (l, r) = (Snap::Left.rect(area), Snap::Right.rect(area));
        assert_eq!((l.x + l.w, r.x + r.w, l.h), (r.x, area.0, area.1));
        // The layout setting keeps a snapped pane's own rectangle.
        let json = serde_json::to_string(&Placement { rect: l, snap: Some(Snap::Left) }).unwrap();
        let back: Placement = serde_json::from_str(&json).unwrap();
        assert_eq!((back.rect, back.snap), (l, Some(Snap::Left)));
    }

    #[test]
    fn first_size_keeps_the_display_ratio_and_fits() {
        // A 1080x2400 portrait app on a 1920x1032 desktop: scaled to fit 85% of the height.
        let (w, h) = first_size((1080.0, 2400.0), (1920.0, 1032.0));
        let screen = h - TITLE;
        assert!((w / screen - 1080.0 / 2400.0).abs() < 1e-3);
        assert!(h <= 1032.0 * 0.85 + 0.01);
        // A small display opens 1:1.
        assert_eq!(first_size((400.0, 300.0), (1920.0, 1032.0)), (400.0, 300.0 + TITLE));
    }
}
