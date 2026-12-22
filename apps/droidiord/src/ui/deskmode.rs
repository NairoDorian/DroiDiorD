//! Desktop mode: the main window becomes a full-screen desktop, DeX style. Android apps open as
//! windows inside it (each on its own virtual display, through the built-in engine) that move,
//! resize, minimize, maximize and stack like desktop windows; the taskbar lists them.
//!
//! One GPUI window draws everything. Each pane's phone view is a cached view: a video frame
//! repaints its own pane, and every other pane is reused from the frame before.

use crate::app::{DroidApp, ToggleDesktopMode};
use crate::phone_window::{PhoneEvent, PhoneWindow};
use crate::theme::{self, alpha};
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

/// A rectangle in desktop coordinates (logical pixels; the desktop starts at the window's corner).
#[derive(Clone, Copy, Debug, PartialEq)]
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

/// A desktop window holding one app (or the phone's screen).
pub struct Pane {
    pub id: u64,
    pub view: Entity<PhoneWindow>,
    pub serial: String,
    pub package: Option<String>,
    pub label: String,
    pub rect: Rect,
    /// Set while maximized: where the pane goes back to.
    pub restore: Option<Rect>,
    pub minimized: bool,
    /// A session runs or is starting (from [`PhoneEvent::Live`]).
    pub live: bool,
    _events: Subscription,
}

/// A title-bar drag (move) or a grip drag (resize) in progress.
#[derive(Clone, Copy)]
struct Drag {
    id: u64,
    resize: bool,
    start: Point<Pixels>,
    from: Rect,
}

/// Desktop mode's state, kept in [`DroidApp::desk`].
#[derive(Default)]
pub struct Desk {
    pub on: bool,
    /// Bottom to top: the last pane is in front.
    pub panes: Vec<Pane>,
    drag: Option<Drag>,
    next_id: u64,
}

impl Desk {
    fn index(&self, id: u64) -> Option<usize> {
        self.panes.iter().position(|p| p.id == id)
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

    /// Enters (full screen) or leaves desktop mode. Leaving keeps the panes' sessions: they show
    /// again on the way back in.
    pub fn set_desktop_mode(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.desk.on == on {
            return;
        }
        self.desk.on = on;
        self.desk.drag = None;
        self.start_menu_open = false;
        if window.is_fullscreen() != on {
            window.toggle_fullscreen();
        }
        if on && let Some(serial) = self.selected.clone() {
            self.load_app_icons(&serial, window, cx);
        }
        cx.notify();
    }

    /// Opens `package` of the selected device in a new pane.
    pub fn open_app_in_pane(
        &mut self,
        package: String,
        label: String,
        form_factor: &str,
        force_stop: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((options, client)) = self.app_session(package.clone(), form_factor, force_stop, window, cx) else {
            return;
        };
        let area = desk_area(window);
        let (w, h) = first_size(client, area);
        let (x, y) = self.desk.cascade();
        let rect = Rect { x, y, w, h }.fitted(area);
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
                let _ = app.store.set_app_size(&size_serial, &size_package, u32::from(*w), u32::from(*h));
            }
        });
        self.desk.panes.push(Pane {
            id,
            view,
            serial,
            package: Some(package),
            label,
            rect,
            restore: None,
            minimized: false,
            live: true,
            _events: events,
        });
        self.start_menu_open = false;
        cx.notify();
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
        let area = desk_area(window);
        let Some(i) = self.desk.index(id) else { return };
        let pane = &mut self.desk.panes[i];
        pane.rect = match pane.restore.take() {
            Some(rect) => rect.fitted(area),
            None => {
                pane.restore = Some(pane.rect);
                Rect { x: 0.0, y: 0.0, w: area.0, h: area.1 }
            }
        };
        let (w, h) = pane.rect.screen();
        pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
        self.raise_pane(id, window, cx);
    }

    /// Closes a pane; dropping its view ends its session.
    fn close_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        self.desk.panes.retain(|p| p.id != id);
        cx.notify();
    }

    fn start_drag(&mut self, id: u64, resize: bool, start: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.desk.index(id) else { return };
        let pane = &self.desk.panes[i];
        // Dragging a maximized pane's title bar is not a move.
        if !resize && pane.restore.is_some() {
            return self.raise_pane(id, window, cx);
        }
        self.desk.drag = Some(Drag { id, resize, start, from: pane.rect });
        self.raise_pane(id, window, cx);
    }

    fn drag_to(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.desk.drag else { return };
        let Some(i) = self.desk.index(drag.id) else { return };
        let (dx, dy) = (f32::from(position.x - drag.start.x), f32::from(position.y - drag.start.y));
        let from = drag.from;
        let rect = if drag.resize {
            Rect { w: from.w + dx, h: from.h + dy, ..from }
        } else {
            Rect { x: from.x + dx, y: from.y + dy, ..from }
        }
        .fitted(desk_area(window));
        let pane = &mut self.desk.panes[i];
        if pane.rect == rect {
            return;
        }
        pane.rect = rect;
        pane.restore = None;
        if drag.resize {
            let (w, h) = rect.screen();
            pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
        }
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.desk.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Keeps panes on the desktop after the window changed size (entering full screen, say):
    /// maximized panes follow it, the others stay reachable.
    pub(crate) fn fit_panes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let area = desk_area(window);
        for pane in &mut self.desk.panes {
            let rect = if pane.restore.is_some() {
                Rect { x: 0.0, y: 0.0, w: area.0, h: area.1 }
            } else {
                pane.rect.fitted(area)
            };
            if rect != pane.rect {
                pane.rect = rect;
                let (w, h) = rect.screen();
                pane.view.update(cx, |view, cx| view.set_area(w, h, window, cx));
            }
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
        if self.desk.drag.is_some() {
            out.push(Self::drag_listeners(cx).into_any_element());
        }
        out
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
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.bubble() {
                        app.update(cx, |app, cx| app.end_drag(cx));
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
