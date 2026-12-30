//! Desktop mode: the main window becomes a desktop, DeX style (it stays a normal window). Android apps open as
//! windows inside it (each on its own virtual display, through the built-in engine) that move,
//! resize, minimize, maximize and stack like desktop windows; the taskbar lists them.
//!
//! One GPUI window draws everything. Each pane's phone view is a cached view: a video frame
//! repaints its own pane, and every other pane is reused from the frame before.

use crate::app::{
    DroidApp, NextPane, SnapPaneLeft, SnapPaneMaximize, SnapPaneRestore, SnapPaneRight, ToggleDesktopMode,
};
use crate::phone_window::{PhoneEvent, PhoneWindow};
use crate::theme::{self, alpha};
use crate::ui::widgets::status_dot;
use droidiord_mirror::MirrorOptions;
use droidiord_mirror::keys::keycode;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::{Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClickEvent, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Subscription,
    WeakEntity, Window, canvas, div, px,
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
/// Corner zone along an edge that snaps the pane into a quarter tile.
const CORNER_ZONE: f32 = 40.0;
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

    /// The phone screen's size inside a pane of this size (accounts for 1 px borders on each side).
    fn screen(self) -> (f32, f32) {
        ((self.w - 2.0).max(1.0), (self.h - TITLE - 2.0).max(1.0))
    }
}

/// Where a pane is snapped: half, quarter, or all of the desktop (maximized).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Snap {
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Full,
}

impl Snap {
    fn rect(self, area: (f32, f32)) -> Rect {
        let hw = (area.0 / 2.0).floor();
        let hh = (area.1 / 2.0).floor();
        match self {
            Snap::Left => Rect { x: 0.0, y: 0.0, w: hw, h: area.1 },
            Snap::Right => Rect { x: hw, y: 0.0, w: area.0 - hw, h: area.1 },
            Snap::TopLeft => Rect { x: 0.0, y: 0.0, w: hw, h: hh },
            Snap::TopRight => Rect { x: hw, y: 0.0, w: area.0 - hw, h: hh },
            Snap::BottomLeft => Rect { x: 0.0, y: hh, w: hw, h: area.1 - hh },
            Snap::BottomRight => Rect { x: hw, y: hh, w: area.0 - hw, h: area.1 - hh },
            Snap::Full => Rect { x: 0.0, y: 0.0, w: area.0, h: area.1 },
        }
    }

    /// The snap zone under the pointer during a title-bar drag: corners take a quarter,
    /// the top edge maximizes, and the side edges take a half.
    fn at(pointer: (f32, f32), area: (f32, f32)) -> Option<Snap> {
        let near_left = pointer.0 <= SNAP_EDGE;
        let near_right = pointer.0 >= area.0 - SNAP_EDGE;
        let near_top = pointer.1 <= SNAP_EDGE;
        let in_top_corner = pointer.1 <= CORNER_ZONE;
        let in_bot_corner = pointer.1 >= area.1 - CORNER_ZONE;
        if (near_left && in_top_corner) || (near_top && pointer.0 <= CORNER_ZONE) {
            Some(Snap::TopLeft)
        } else if (near_right && in_top_corner) || (near_top && pointer.0 >= area.0 - CORNER_ZONE) {
            Some(Snap::TopRight)
        } else if near_left && in_bot_corner {
            Some(Snap::BottomLeft)
        } else if near_right && in_bot_corner {
            Some(Snap::BottomRight)
        } else if near_top {
            Some(Snap::Full)
        } else if near_left {
            Some(Snap::Left)
        } else if near_right {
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
    /// Cached frame size and rolling FPS from [`PhoneEvent::Stats`].
    pub frame_size: (u32, u32),
    pub fps: u16,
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
    /// The desktop's size and scale factor at the last layout pass.
    area: (f32, f32),
    scale: f32,
}

impl Desk {
    pub(crate) fn clear_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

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
        let step = (self.next_id as usize % 8) as f32 * 32.0;
        (48.0 + step, 24.0 + step)
    }
}

/// The desktop's size in a window: all of it but the taskbar (plus 8 px bottom margin when floating).
fn desk_area_for(window: &Window, floating: bool) -> (f32, f32) {
    let viewport = window.viewport_size();
    let bar = if floating { TASKBAR + 8.0 } else { TASKBAR };
    (f32::from(viewport.width), (f32::from(viewport.height) - bar).max(MIN_H))
}

/// A pane's first size: the app's display 1:1 (`client`), scaled down to fit 85% of the desktop.
fn first_size(client: (f32, f32), area: (f32, f32)) -> (f32, f32) {
    let room = ((area.0 * 0.85 - 2.0).max(1.0), (area.1 * 0.85 - TITLE - 2.0).max(1.0));
    let fit = (room.0 / client.0.max(1.0)).min(room.1 / client.1.max(1.0)).min(1.0);
    (client.0 * fit + 2.0, client.1 * fit + TITLE + 2.0)
}

/// Computes tiled window rectangles for `count` panes inside `area`.
fn layout_rects(count: usize, area: (f32, f32), layout: &str, cols: usize) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let gap = 8.0_f32;
    let pad = 8.0_f32;
    let inner_w = (area.0 - pad * 2.0).max(MIN_W);
    let inner_h = (area.1 - pad * 2.0).max(MIN_H);
    match layout {
        "side-by-side" => {
            let cell_w = ((inner_w - gap * (count.saturating_sub(1)) as f32) / count as f32).max(MIN_W);
            (0..count)
                .map(|i| Rect { x: pad + i as f32 * (cell_w + gap), y: pad, w: cell_w, h: inner_h }.fitted(area))
                .collect()
        }
        "cascade" => {
            let w = (area.0 * 0.65).clamp(MIN_W, (area.0 - 64.0).max(MIN_W));
            let h = (area.1 * 0.72).clamp(MIN_H, (area.1 - 48.0).max(MIN_H));
            (0..count)
                .map(|i| {
                    let step = (i % 8) as f32 * 32.0;
                    Rect { x: 40.0 + step, y: 20.0 + step, w, h }.fitted(area)
                })
                .collect()
        }
        _ => {
            let c = cols.clamp(1, count);
            let rows = count.div_ceil(c);
            let cell_w = ((inner_w - gap * (c.saturating_sub(1)) as f32) / c as f32).max(MIN_W);
            let cell_h = ((inner_h - gap * (rows.saturating_sub(1)) as f32) / rows as f32).max(MIN_H);
            (0..count)
                .map(|i| {
                    let col = i % c;
                    let row = i / c;
                    Rect {
                        x: pad + col as f32 * (cell_w + gap),
                        y: pad + row as f32 * (cell_h + gap),
                        w: cell_w,
                        h: cell_h,
                    }
                    .fitted(area)
                })
                .collect()
        }
    }
}

fn fill_quarter_submenu(sub: PopupMenu, weak: WeakEntity<DroidApp>, id: u64) -> PopupMenu {
    let mut sub = sub.min_w(px(160.0));
    for (label, snap) in [
        ("Top left", Snap::TopLeft),
        ("Top right", Snap::TopRight),
        ("Bottom left", Snap::BottomLeft),
        ("Bottom right", Snap::BottomRight),
    ] {
        let w = weak.clone();
        sub = sub.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
            let _ = w.update(cx, |app, cx| app.snap_pane(id, Some(snap), window, cx));
        }));
    }
    sub
}

/// Builds the window layout/control menu shared by pane title bar and right-click menus.
fn pane_context_menu(
    menu: PopupMenu,
    weak: WeakEntity<DroidApp>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
    id: u64,
    maximized: bool,
) -> PopupMenu {
    let w_left = weak.clone();
    let w_right = weak.clone();
    let w_quarter = weak.clone();
    let w_max = weak.clone();
    let w_min = weak.clone();
    let w_back = weak.clone();
    let w_home = weak.clone();
    let w_recents = weak.clone();
    let w_shot = weak.clone();
    let w_ocr = weak.clone();
    let w_screen = weak.clone();
    let w_mute = weak.clone();
    let w_keymap = weak.clone();
    let w_rot = weak.clone();
    let w_reset = weak.clone();
    let w_reconn = weak.clone();
    let w_close = weak;
    menu.min_w(px(196.0))
        .check_side(Side::Right)
        .item(PopupMenuItem::new("Snap left").icon(IconName::PanelLeft).on_click(move |_, window, cx| {
            let _ = w_left.update(cx, |app, cx| app.snap_pane(id, Some(Snap::Left), window, cx));
        }))
        .item(PopupMenuItem::new("Snap right").icon(IconName::PanelRight).on_click(move |_, window, cx| {
            let _ = w_right.update(cx, |app, cx| app.snap_pane(id, Some(Snap::Right), window, cx));
        }))
        .submenu_with_icon(
            Some(gpui_kit::component::Icon::new(IconName::Grid2x2)),
            "Quarter snap",
            window,
            cx,
            move |sub, _, _| fill_quarter_submenu(sub, w_quarter.clone(), id),
        )
        .item(
            PopupMenuItem::new(if maximized { "Restore size" } else { "Maximize" })
                .icon(if maximized { IconName::WindowRestore } else { IconName::WindowMaximize })
                .on_click(move |_, window, cx| {
                    let _ = w_max.update(cx, |app, cx| app.toggle_maximize(id, window, cx));
                }),
        )
        .item(PopupMenuItem::new("Minimize").icon(IconName::WindowMinimize).on_click(move |_, window, cx| {
            let _ = w_min.update(cx, |app, cx| app.minimize_pane(id, window, cx));
        }))
        .separator()
        .item(PopupMenuItem::new("Back").icon(IconName::ArrowLeft).on_click(move |_, _, cx| {
            let _ = w_back.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, _| view.key_tap(keycode::BACK));
                }
            });
        }))
        .item(PopupMenuItem::new("Home").icon(IconName::House).on_click(move |_, _, cx| {
            let _ = w_home.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, _| view.key_tap(keycode::HOME));
                }
            });
        }))
        .item(PopupMenuItem::new("Recent apps").icon(IconName::SquareStack).on_click(move |_, _, cx| {
            let _ = w_recents.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, _| view.key_tap(keycode::APP_SWITCH));
                }
            });
        }))
        .separator()
        .item(PopupMenuItem::new("Screenshot window").icon(IconName::Camera).on_click(move |_, window, cx| {
            let _ = w_shot.update(cx, |app, cx| app.screenshot_pane(id, window, cx));
        }))
        .item(PopupMenuItem::new("Copy screen text (OCR)").icon(IconName::ScanText).on_click(move |_, window, cx| {
            let _ = w_ocr.update(cx, |app, cx| app.ocr_pane(id, window, cx));
        }))
        .item(PopupMenuItem::new("Toggle phone screen off").icon(IconName::MonitorOff).on_click(move |_, _, cx| {
            let _ = w_screen.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, cx| view.toggle_screen_power(cx));
                }
            });
        }))
        .item(PopupMenuItem::new("Mute / unmute audio").icon(IconName::VolumeX).on_click(move |_, _, cx| {
            let _ = w_mute.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, cx| view.toggle_mute(cx));
                }
            });
        }))
        .item(PopupMenuItem::new("Cycle gaming keymap (Alt+K)").icon(IconName::Gamepad2).on_click(move |_, _, cx| {
            let _ = w_keymap.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, cx| {
                        let _ = view.cycle_keymap(cx);
                    });
                }
            });
        }))
        .item(PopupMenuItem::new("Rotate").icon(IconName::RotateCw).on_click(move |_, _, cx| {
            let _ = w_rot.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.read(cx).rotate_device();
                }
            });
        }))
        .item(PopupMenuItem::new("Reset video").icon(IconName::RefreshCw).on_click(move |_, _, cx| {
            let _ = w_reset.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.read(cx).reset_video();
                }
            });
        }))
        .item(PopupMenuItem::new("Reconnect").icon(IconName::RefreshCw).on_click(move |_, window, cx| {
            let _ = w_reconn.update(cx, |app, cx| {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].view.update(cx, |view, cx| view.reconnect(window, cx));
                }
            });
        }))
        .separator()
        .item(PopupMenuItem::new("Close window").icon(IconName::WindowClose).danger().on_click(move |_, window, cx| {
            let _ = w_close.update(cx, |app, cx| app.close_pane(id, window, cx));
        }))
}

impl DroidApp {
    /// Arranges all desktop-mode panes (`grid`, `side-by-side`, `cascade`, or `minimize-all`).
    pub fn arrange_panes(&mut self, layout: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.panes.is_empty() {
            return;
        }
        if layout == "minimize-all" {
            for pane in &mut self.desk.panes {
                pane.minimized = true;
                pane.view.update(cx, |view, _| {
                    view.release_input();
                });
            }
            self.sync_pane_visibility(cx);
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let area = desk_area_for(window, self.shell.taskbar_pos == "floating");
        let rects = layout_rects(self.desk.panes.len(), area, layout, self.shell.grid_columns as usize);
        let ids: Vec<u64> = self.desk.panes.iter().map(|p| p.id).collect();
        for (pane, rect) in self.desk.panes.iter_mut().zip(rects) {
            pane.minimized = false;
            pane.snapped = None;
            pane.rect = rect;
            let (w, h) = rect.screen();
            pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
        }
        for id in ids {
            self.remember_pane(id);
        }
        self.sync_pane_visibility(cx);
        self.focus_front_or_root(window, cx);
        cx.notify();
    }

    pub fn on_toggle_desktop_mode(&mut self, _: &ToggleDesktopMode, window: &mut Window, cx: &mut Context<Self>) {
        self.set_desktop_mode(!self.desk.on, window, cx);
    }

    /// Enters or leaves desktop mode; the window keeps its size and stays windowed. Leaving keeps the panes' sessions: they show
    /// again on the way back in.
    pub fn set_desktop_mode(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on == on {
            return;
        }
        if on && !self.selected_device().is_some_and(|d| d.is_online()) && self.desk.panes.is_empty() {
            self.warn(window, cx, "Connect an online Android device before entering desktop mode.");
            return;
        }
        self.desk.on = on;
        self.desk.drag = None;
        self.start_menu_open = false;
        self.desk_drawer_open = false;
        self.open_folder = None;
        if on {
            self.fit_panes(window, cx);
            if let Some(serial) = self.selected.clone()
                && self.devices.iter().any(|d| d.serial == serial && d.is_online())
            {
                self.load_app_icons(&serial, window, cx);
            }
            if let Some(front) = self.desk.front().and_then(|id| self.desk.index(id)) {
                self.desk.panes[front].view.update(cx, |view, cx| view.take_focus(window, cx));
            }
        } else {
            for pane in &self.desk.panes {
                pane.view.update(cx, |view, _| {
                    view.release_input();
                    view.set_shown(false);
                });
            }
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Opens `package` of the selected device in a pane, or brings its pane to the front (reconnecting if dead):
    /// a second session of the same app would take the activity from the first.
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
            if let Some(i) = self.desk.index(id) {
                self.desk.panes[i].view.update(cx, |view, cx| view.reconnect(window, cx));
            }
            return self.raise_pane(id, window, cx);
        }
        let Some((options, client)) = self.app_session(package.clone(), form_factor, force_stop, window, cx) else {
            return;
        };
        self.add_pane(options, Some(package), label, client, window, cx);
    }

    /// Mirrors the selected device's own screen in a pane (one per device, reconnecting if dead).
    pub fn open_screen_in_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else {
            self.warn(window, cx, "Connect and select a device first.");
            return;
        };
        if let Some(id) = self.desk.find(&serial, None) {
            if let Some(i) = self.desk.index(id) {
                self.desk.panes[i].view.update(cx, |view, cx| view.reconnect(window, cx));
            }
            return self.raise_pane(id, window, cx);
        }
        let label = self.device_label(&serial);
        let audio = !self.has_audio_for(&serial);
        let options = MirrorOptions { serial, max_size: 1920, stay_awake: true, audio, ..Default::default() };
        self.add_pane(options, None, label, SCREEN_CLIENT, window, cx);
    }

    /// Starts `options` in a new pane in front: where this app's pane was last time, or
    /// cascaded at the size that shows `client` (logical pixels) 1:1 when it fits.
    fn add_pane(
        &mut self,
        mut options: MirrorOptions,
        package: Option<String>,
        label: String,
        client: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let area = desk_area_for(window, self.shell.taskbar_pos == "floating");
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
        // Start the virtual display at the pane's actual size to avoid an immediate resize restart.
        if let Some(spec) = options.new_display.as_deref() {
            let dpi = spec.split_once('/').map(|(_, d)| d).unwrap_or("0");
            let (sw, sh) = rect.screen();
            let scale = window.scale_factor();
            let fit = |v: f32| ((v.clamp(320.0, 4096.0) as u16) / 8) * 8;
            options.new_display = Some(format!("{}x{}/{dpi}", fit(sw * scale), fit(sh * scale)));
        }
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
            PhoneEvent::Stats { width, height, fps } => {
                if let Some(i) = app.desk.index(id) {
                    app.desk.panes[i].frame_size = (*width, *height);
                    app.desk.panes[i].fps = *fps;
                    cx.notify();
                }
            }
            PhoneEvent::MacroSaved(m) => {
                app.save_macro(m.clone());
                cx.notify();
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
            frame_size: (0, 0),
            fps: 0,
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

    pub fn on_snap_pane_left(&mut self, _: &SnapPaneLeft, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on
            && let Some(id) = self.desk.front()
        {
            self.snap_pane(id, Some(Snap::Left), window, cx);
        }
    }

    pub fn on_snap_pane_right(&mut self, _: &SnapPaneRight, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on
            && let Some(id) = self.desk.front()
        {
            self.snap_pane(id, Some(Snap::Right), window, cx);
        }
    }

    pub fn on_snap_pane_maximize(&mut self, _: &SnapPaneMaximize, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on
            && let Some(id) = self.desk.front()
        {
            self.snap_pane(id, Some(Snap::Full), window, cx);
        }
    }

    pub fn on_snap_pane_restore(&mut self, _: &SnapPaneRestore, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on
            && let Some(id) = self.desk.front()
        {
            let snapped = self.desk.index(id).is_some_and(|i| self.desk.panes[i].snapped.is_some());
            if snapped {
                self.snap_pane(id, None, window, cx);
            } else {
                self.minimize_pane(id, window, cx);
            }
        }
    }

    pub(crate) fn ocr_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.desk.index(id).map(|i| &self.desk.panes[i]) else { return };
        let view = pane.view.clone();
        let Some(job) = view.read(cx).ocr_frame_async() else {
            self.warn(window, cx, "No video frame ready for OCR yet.");
            return;
        };
        self.run(
            window,
            cx,
            async move {
                job.await
                    .map_err(|e| droidiord_core::Error::other(e.to_string()))?
                    .map_err(droidiord_core::Error::other)
            },
            move |app, result, window, cx| match result {
                Ok(text) => {
                    let merged = view.update(cx, |v, cx| v.apply_ocr_text(text, cx));
                    if merged.trim().is_empty() {
                        app.info(window, cx, "No text detected on screen.");
                    } else {
                        let lines = merged.lines().count();
                        app.success(window, cx, format!("Copied {lines} line(s) of screen text to clipboard."));
                    }
                }
                Err(e) => app.error(window, cx, format!("OCR failed: {e}")),
            },
        );
    }

    pub(crate) fn screenshot_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.desk.index(id).map(|i| &self.desk.panes[i]) else { return };
        let label = pane.label.clone();
        let Some(job) = pane.view.read(cx).save_screenshot_async(&label) else {
            self.warn(window, cx, "No video frame ready to capture yet.");
            return;
        };
        self.run(
            window,
            cx,
            async move {
                job.await
                    .map_err(|e| droidiord_core::Error::other(e.to_string()))?
                    .map_err(droidiord_core::Error::other)
            },
            move |app, result, window, cx| match result {
                Ok(path) => app.success(window, cx, format!("Saved screenshot: {}", path.display())),
                Err(e) => app.error(window, cx, format!("Screenshot failed: {e}")),
            },
        );
    }

    /// Brings a pane to the front (restoring it if minimized) and gives it the keyboard.
    pub fn raise_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let mut pane = self.desk.panes.remove(i);
        pane.minimized = false;
        pane.view.update(cx, |view, cx| view.take_focus(window, cx));
        self.desk.panes.push(pane);
        self.sync_pane_visibility(cx);
        cx.notify();
    }

    /// A taskbar click: the pane in front is minimized, any other comes to the front.
    pub fn toggle_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.front() == Some(id) {
            self.minimize_pane(id, window, cx);
        } else {
            self.raise_pane(id, window, cx);
        }
    }

    fn minimize_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.desk.index(id) {
            self.desk.panes[i].minimized = true;
            self.desk.panes[i].view.update(cx, |view, _| {
                view.release_input();
            });
            self.sync_pane_visibility(cx);
            self.focus_front_or_root(window, cx);
            cx.notify();
        }
    }

    fn focus_front_or_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(front) = self.desk.front().and_then(|id| self.desk.index(id)) {
            self.desk.panes[front].view.update(cx, |view, cx| view.take_focus(window, cx));
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn toggle_maximize(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let maximized = matches!(self.desk.panes[i].snapped, Some((Snap::Full, _)));
        self.snap_pane(id, if maximized { None } else { Some(Snap::Full) }, window, cx);
    }

    /// Snaps a pane (to a half or the whole desktop), or takes it back to its own rectangle.
    fn snap_pane(&mut self, id: u64, snap: Option<Snap>, window: &mut Window, cx: &mut Context<Self>) {
        let area = desk_area_for(window, self.shell.taskbar_pos == "floating");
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

    /// Closes a pane; dropping its view ends its session and releases its GPU image.
    pub(crate) fn close_pane(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_pane(id);
        if self.desk.drag.is_some_and(|d| d.id == id) {
            self.desk.drag = None;
        }
        if let Some(i) = self.desk.index(id) {
            self.desk.panes[i].view.update(cx, |view, _| {
                view.release_input();
            });
        }
        self.desk.panes.retain(|p| p.id != id);
        self.sync_pane_visibility(cx);
        self.focus_front_or_root(window, cx);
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
        let area = desk_area_for(window, self.shell.taskbar_pos == "floating");
        let pointer = (f32::from(position.x), f32::from(position.y));
        let (dx, dy) = (pointer.0 - f32::from(drag.start.x), pointer.1 - f32::from(drag.start.y));
        let pane = &mut self.desk.panes[i];
        if let Some((_, free)) = pane.snapped {
            if !drag.resize && dx.abs().max(dy.abs()) < UNSNAP_DISTANCE {
                return;
            }
            // A snapped pane comes loose at its own (fitted) size, under the pointer where it was held.
            let free = free.fitted(area);
            pane.snapped = None;
            if !drag.resize {
                let held = ((f32::from(drag.start.x) - drag.from.x) / drag.from.w.max(1.0)).clamp(0.0, 1.0);
                drag.from = Rect { x: f32::from(drag.start.x) - free.w * held, y: drag.from.y, ..free };
            }
        }
        let from = drag.from;
        let rect = if drag.resize {
            let max_w = (area.0 - from.x).max(MIN_W);
            let max_h = (area.1 - from.y).max(MIN_H);
            Rect { w: (from.w + dx).clamp(MIN_W, max_w), h: (from.h + dy).clamp(MIN_H, max_h), ..from }
        } else {
            drag.snap = if dx.abs().max(dy.abs()) >= 4.0 { Snap::at(pointer, area) } else { None };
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
            self.sync_pane_visibility(cx);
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

    /// Tells each pane whether it can be seen (desktop mode on, main window visible,
    /// not minimized, and not wholly covered by a pane in front).
    pub(crate) fn sync_pane_visibility(&mut self, cx: &mut Context<Self>) {
        for i in 0..self.desk.panes.len() {
            let shown = self.desk.on
                && self.main_window_visible
                && !self.desk.panes[i].minimized
                && !self.desk.panes[i + 1..].iter().any(|top| top.covers(&self.desk.panes[i]));
            self.desk.panes[i].view.update(cx, |view, _| view.set_shown(shown));
        }
    }

    /// Keeps panes on the desktop after the window changed size or DPI: snapped panes follow it,
    /// the others stay reachable. Called from `observe_window_bounds`, never from `render()`.
    pub(crate) fn fit_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = desk_area_for(window, self.shell.taskbar_pos == "floating");
        let scale = window.scale_factor();
        let dpi_changed = (self.desk.scale - scale).abs() > f32::EPSILON && self.desk.scale > 0.0;
        self.desk.area = area;
        self.desk.scale = scale;
        for pane in &mut self.desk.panes {
            let rect = match pane.snapped {
                Some((snap, _)) => snap.rect(area),
                None => pane.rect.fitted(area),
            };
            if rect != pane.rect {
                pane.rect = rect;
                let (w, h) = rect.screen();
                pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
            } else if dpi_changed {
                pane.view.update(cx, |view, cx| view.refresh_area(window, cx));
            }
        }
        self.sync_pane_visibility(cx);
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
            .w(px((r.w - 12.0).max(0.0)))
            .h(px((r.h - 12.0).max(0.0)))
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
        let raise = move |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
            if this.desk.front() != Some(id) {
                this.raise_pane(id, window, cx);
            }
        };
        div()
            .id(ElementId::Name(format!("pane-{id}").into()))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .border_1()
            .border_color(if focused { alpha(p.accent, 0.85) } else { alpha(gpui_kit::white(), 0.16) })
            .bg(gpui_kit::black())
            .shadow_2xl()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(raise))
            .on_mouse_down(MouseButton::Right, cx.listener(raise))
            .on_mouse_down(MouseButton::Middle, cx.listener(raise))
            .child(self.render_title_bar(pane, focused, cx))
            .child(body)
            .when(focused, |el| el.child(div().absolute().top_0().left_0().right_0().h(px(2.0)).bg(p.accent)))
            .child(
                div()
                    .id(ElementId::Name(format!("pane-grip-{id}").into()))
                    .absolute()
                    .right_0()
                    .bottom_0()
                    .w(px(GRIP))
                    .h(px(GRIP))
                    .flex()
                    .items_end()
                    .justify_end()
                    .p(px(3.0))
                    .occlude()
                    .cursor(CursorStyle::ResizeUpLeftDownRight)
                    .child(div().w(px(7.0)).h(px(7.0)).border_r_2().border_b_2().border_color(if focused {
                        alpha(p.accent, 0.7)
                    } else {
                        alpha(gpui_kit::white(), 0.35)
                    }))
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
        let maximized = matches!(pane.snapped, Some((Snap::Full, _)));
        let weak_menu = cx.entity().downgrade();
        let weak_ctx = weak_menu.clone();
        let icon_btn = |name: &str, icon: IconName, tip: &'static str| {
            Button::new(ElementId::Name(format!("pane-{name}-{id}").into())).xsmall().ghost().icon(icon).tooltip(tip)
        };
        let buttons = h_flex()
            .gap_0p5()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon_btn("back", IconName::ArrowLeft, "Back").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(i) = this.desk.index(id) {
                        this.desk.panes[i].view.update(cx, |view, _| view.key_tap(keycode::BACK));
                    }
                },
            )))
            .child(icon_btn("home", IconName::House, "Home").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(i) = this.desk.index(id) {
                        this.desk.panes[i].view.update(cx, |view, _| view.key_tap(keycode::HOME));
                    }
                },
            )))
            .child(icon_btn("layout", IconName::Columns2, "Snap & window actions").dropdown_menu(
                move |menu, window, cx| pane_context_menu(menu, weak_menu.clone(), window, cx, id, maximized),
            ))
            .child(icon_btn("min", IconName::WindowMinimize, "Minimize").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.minimize_pane(id, window, cx);
                },
            )))
            .child(
                icon_btn(
                    "max",
                    if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
                    if maximized { "Restore size" } else { "Maximize" },
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_maximize(id, window, cx);
                })),
            )
            .child(div().rounded(px(6.0)).hover(|s| s.bg(alpha(theme::rose(), 0.28))).child(
                icon_btn("close", IconName::WindowClose, "Close window").on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.close_pane(id, window, cx);
                    },
                )),
            ));
        h_flex()
            .id(ElementId::Name(format!("pane-title-{id}").into()))
            .flex_none()
            .h(px(TITLE))
            .px_2()
            .gap_1p5()
            .bg(if focused { alpha(gpui_kit::white(), 0.13) } else { alpha(gpui_kit::white(), 0.06) })
            .border_b_1()
            .border_color(alpha(gpui_kit::white(), 0.08))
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
            .context_menu(move |menu, window, cx| pane_context_menu(menu, weak_ctx.clone(), window, cx, id, maximized))
            .child(status_dot(if ended { theme::amber() } else { theme::emerald() }, 6.0))
            .child(self.badge_for(&pane.serial, &package, &pane.label, 18.0))
            .child(div().flex_1().min_w_0().truncate().text_xs().font_weight(FontWeight::SEMIBOLD).child(if ended {
                format!("{} (disconnected)", pane.label)
            } else {
                pane.label.clone()
            }))
            .when(pane.live && pane.frame_size.0 > 0 && pane.rect.w >= 420.0, |el| {
                let (w, h) = pane.frame_size;
                let text = if pane.fps > 0 { format!("{w}×{h} · {} fps", pane.fps) } else { format!("{w}×{h}") };
                el.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(alpha(gpui_kit::white(), 0.08))
                        .text_xs()
                        .text_color(alpha(gpui_kit::white(), 0.72))
                        .child(text),
                )
            })
            .child(buttons)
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
                        on_move.update(cx, |app, cx| {
                            if event.pressed_button == Some(MouseButton::Left) {
                                app.drag_to(event.position, window, cx);
                            } else {
                                app.end_drag(window, cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() && event.button == MouseButton::Left {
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
        let p = theme::palette(cx);
        let front = self.desk.front();
        let mut panes: Vec<&Pane> = self.desk.panes.iter().collect();
        panes.sort_by_key(|p| p.id);
        panes
            .into_iter()
            .map(|pane| {
                let id = pane.id;
                let active = front == Some(id);
                let live = pane.live;
                let maximized = matches!(pane.snapped, Some((Snap::Full, _)));
                let package = pane.package.clone().unwrap_or_default();
                let weak = cx.entity().downgrade();
                v_flex()
                    .id(ElementId::Name(format!("pane-task-{id}").into()))
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .px_2()
                    .py(px(3.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .border_1()
                    .border_color(if active { alpha(p.accent, 0.5) } else { alpha(gpui_kit::white(), 0.08) })
                    .bg(if active { alpha(p.accent, 0.22) } else { alpha(gpui_kit::white(), 0.08) })
                    .when(pane.minimized, |el| el.opacity(0.6))
                    .hover(|s| s.bg(alpha(gpui_kit::white(), 0.16)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_pane(id, window, cx)))
                    .context_menu(move |menu, window, cx| {
                        let w_toggle = weak.clone();
                        let w_left = weak.clone();
                        let w_right = weak.clone();
                        let w_quarter = weak.clone();
                        let w_max = weak.clone();
                        let w_shot = weak.clone();
                        let w_close = weak.clone();
                        menu.min_w(px(184.0))
                            .check_side(Side::Right)
                            .item(
                                PopupMenuItem::new(if active { "Minimize" } else { "Focus" })
                                    .icon(if active { IconName::WindowMinimize } else { IconName::AppWindow })
                                    .on_click(move |_, window, cx| {
                                        let _ = w_toggle.update(cx, |app, cx| app.toggle_pane(id, window, cx));
                                    }),
                            )
                            .item(PopupMenuItem::new("Snap left").icon(IconName::PanelLeft).on_click(
                                move |_, window, cx| {
                                    let _ =
                                        w_left.update(cx, |app, cx| app.snap_pane(id, Some(Snap::Left), window, cx));
                                },
                            ))
                            .item(PopupMenuItem::new("Snap right").icon(IconName::PanelRight).on_click(
                                move |_, window, cx| {
                                    let _ =
                                        w_right.update(cx, |app, cx| app.snap_pane(id, Some(Snap::Right), window, cx));
                                },
                            ))
                            .submenu_with_icon(
                                Some(gpui_kit::component::Icon::new(IconName::Grid2x2)),
                                "Quarter snap",
                                window,
                                cx,
                                move |sub, _, _| fill_quarter_submenu(sub, w_quarter.clone(), id),
                            )
                            .item(
                                PopupMenuItem::new(if maximized { "Restore size" } else { "Maximize" })
                                    .icon(if maximized { IconName::WindowRestore } else { IconName::WindowMaximize })
                                    .on_click(move |_, window, cx| {
                                        let _ = w_max.update(cx, |app, cx| app.toggle_maximize(id, window, cx));
                                    }),
                            )
                            .item(PopupMenuItem::new("Screenshot window").icon(IconName::Camera).on_click(
                                move |_, window, cx| {
                                    let _ = w_shot.update(cx, |app, cx| app.screenshot_pane(id, window, cx));
                                },
                            ))
                            .separator()
                            .item(PopupMenuItem::new("Close window").icon(IconName::WindowClose).danger().on_click(
                                move |_, window, cx| {
                                    let _ = w_close.update(cx, |app, cx| app.close_pane(id, window, cx));
                                },
                            ))
                    })
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(self.badge_for(&pane.serial, &package, &pane.label, 20.0))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(gpui_kit::white())
                                    .max_w(px(120.0))
                                    .truncate()
                                    .child(pane.label.clone()),
                            )
                            .child(status_dot(if live { theme::emerald() } else { theme::amber() }, 5.0)),
                    )
                    .child(div().h(px(2.5)).w(px(if active { 18.0 } else { 8.0 })).rounded(px(2.0)).bg(if active {
                        p.accent
                    } else {
                        alpha(gpui_kit::white(), 0.35)
                    }))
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
    fn edges_and_corners_snap_without_overlap() {
        let area = (1921.0, 1032.0);
        assert_eq!(Snap::at((0.0, 500.0), area), Some(Snap::Left));
        assert_eq!(Snap::at((1920.0, 500.0), area), Some(Snap::Right));
        assert_eq!(Snap::at((900.0, 0.0), area), Some(Snap::Full));
        assert_eq!(Snap::at((0.0, 0.0), area), Some(Snap::TopLeft));
        assert_eq!(Snap::at((1920.0, 0.0), area), Some(Snap::TopRight));
        assert_eq!(Snap::at((0.0, 1020.0), area), Some(Snap::BottomLeft));
        assert_eq!(Snap::at((1920.0, 1020.0), area), Some(Snap::BottomRight));
        assert_eq!(Snap::at((900.0, 500.0), area), None);
        // The halves cover the desktop without a gap or an overlap.
        let (l, r) = (Snap::Left.rect(area), Snap::Right.rect(area));
        assert_eq!((l.x + l.w, r.x + r.w, l.h), (r.x, area.0, area.1));
        // The four quarters cover the desktop without a gap or an overlap.
        let (tl, tr, bl, br) = (
            Snap::TopLeft.rect(area),
            Snap::TopRight.rect(area),
            Snap::BottomLeft.rect(area),
            Snap::BottomRight.rect(area),
        );
        assert_eq!((tl.x + tl.w, tr.x + tr.w), (tr.x, area.0));
        assert_eq!((bl.x + bl.w, br.x + br.w), (br.x, area.0));
        assert_eq!((tl.y + tl.h, bl.y + bl.h), (bl.y, area.1));
        assert_eq!((tr.y + tr.h, br.y + br.h), (br.y, area.1));
        // The layout setting keeps a snapped pane's own rectangle.
        let json = serde_json::to_string(&Placement { rect: l, snap: Some(Snap::TopLeft) }).unwrap();
        let back: Placement = serde_json::from_str(&json).unwrap();
        assert_eq!((back.rect, back.snap), (l, Some(Snap::TopLeft)));
    }

    #[test]
    fn first_size_keeps_the_display_ratio_and_fits() {
        // A 1080x2400 portrait app on a 1920x1032 desktop: scaled to fit 85% of the height.
        let (w, h) = first_size((1080.0, 2400.0), (1920.0, 1032.0));
        let screen_w = w - 2.0;
        let screen_h = h - TITLE - 2.0;
        assert!((screen_w / screen_h - 1080.0 / 2400.0).abs() < 1e-3);
        assert!(h <= 1032.0 * 0.85 + 0.01);
        // A small display opens 1:1 (+ 2 px border and title bar).
        assert_eq!(first_size((400.0, 300.0), (1920.0, 1032.0)), (402.0, 300.0 + TITLE + 2.0));
    }

    #[test]
    fn layout_rects_tile_without_overlap_and_stay_in_bounds() {
        let area = (1280.0, 720.0);
        assert!(layout_rects(0, area, "grid", 3).is_empty());

        let side = layout_rects(2, area, "side-by-side", 2);
        assert_eq!(side.len(), 2);
        assert!(side[0].x + side[0].w <= side[1].x + 0.01);
        assert!(side[1].x + side[1].w <= area.0 + 0.01);

        let grid = layout_rects(4, area, "grid", 2);
        assert_eq!(grid.len(), 4);
        assert!(grid[0].x + grid[0].w <= grid[1].x + 0.01);
        assert!(grid[0].y + grid[0].h <= grid[2].y + 0.01);
        assert!(grid[3].y + grid[3].h <= area.1 + 0.01);

        let cascade = layout_rects(10, area, "cascade", 3);
        assert_eq!(cascade.len(), 10);
        for r in cascade {
            assert!(r.y >= 0.0 && r.y + TITLE <= area.1);
            assert!(r.w >= MIN_W && r.h >= MIN_H);
        }
    }
}
