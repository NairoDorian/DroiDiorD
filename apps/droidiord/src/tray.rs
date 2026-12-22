//! The tray icon: show or hide the window, mirror a device, quit. Windows only so far.
//!
//! Built like NodeVibeCode's Noodle tray: each click becomes a [`TrayAction`] sent through a
//! channel (the app wakes on it, nothing polls), and [`Tray::apply`] touches the native menu only
//! for what changed since the last state shown.

use tokio::sync::mpsc::UnboundedSender;

/// What a person asked of the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Left click: show the window, or hide it when it is in front.
    Toggle,
    /// The menu's Show / Hide item.
    ShowHide,
    /// The menu's device at this place in [`TrayState::devices`]: mirror it, or stop.
    Mirror(usize),
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayDevice {
    pub serial: String,
    pub label: String,
    pub mirroring: bool,
}

/// What the tray should show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub shown: bool,
    pub devices: Vec<TrayDevice>,
}

/// The tray icon. Dropping it removes the icon.
pub struct Tray {
    inner: imp::Tray,
    shown: Option<TrayState>,
}

impl Tray {
    /// Puts the icon in the tray. Call it on the UI thread: the window messages that thread pumps
    /// drive the icon.
    pub fn new(title: &str, actions: UnboundedSender<TrayAction>) -> Result<Self, String> {
        Ok(Self { inner: imp::Tray::new(title, actions)?, shown: None })
    }

    /// Shows `state`, changing only what differs from the last one shown.
    pub fn apply(&mut self, state: &TrayState) {
        let before = self.shown.as_ref();
        if before.is_none_or(|b| b.shown != state.shown) {
            self.inner.set_shown(state.shown);
        }
        if before.is_none_or(|b| b.devices != state.devices) {
            self.inner.set_devices(&state.devices);
        }
        self.shown = Some(state.clone());
    }

    /// The device at `index` in the menu shown now.
    pub fn device(&self, index: usize) -> Option<&TrayDevice> {
        self.shown.as_ref()?.devices.get(index)
    }
}

/// The icon's pixels, RGBA: a phone on a round badge in the app's accent colour.
fn icon_rgba(size: u32) -> Vec<u8> {
    const ACCENT: [u8; 4] = [0x38, 0xbd, 0xf8, 0xff];
    const BODY: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    const SCREEN: [u8; 4] = [0x0f, 0x17, 0x2a, 0xff];
    let s = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
            let in_box = |l: f32, t: f32, r: f32, b: f32| fx >= l && fx <= r && fy >= t && fy <= b;
            let pixel = if in_box(0.40, 0.27, 0.60, 0.70) {
                SCREEN
            } else if in_box(0.34, 0.18, 0.66, 0.82) {
                BODY
            } else if (fx - 0.5).powi(2) + (fy - 0.5).powi(2) <= 0.25 {
                ACCENT
            } else {
                [0, 0, 0, 0]
            };
            out.extend_from_slice(&pixel);
        }
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::{TrayAction, TrayDevice};
    use std::sync::Arc;
    use tokio::sync::mpsc::UnboundedSender;
    use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    const SIZE: u32 = 32;

    pub(super) struct Tray {
        _icon: TrayIcon,
        show_hide: MenuItem,
        devices: Submenu,
    }

    impl Tray {
        pub(super) fn new(title: &str, actions: UnboundedSender<TrayAction>) -> Result<Self, String> {
            let show_hide = MenuItem::with_id("show-hide", "Hide window", true, None);
            let devices = Submenu::with_id("devices", "Mirror", true);
            let quit = MenuItem::with_id("quit", "Quit", true, None);
            let menu = Menu::with_items(&[
                &MenuItem::with_id("title", title, false, None),
                &PredefinedMenuItem::separator(),
                &show_hide,
                &devices,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .map_err(|e| format!("the tray menu: {e}"))?;
            let icon =
                Icon::from_rgba(super::icon_rgba(SIZE), SIZE, SIZE).map_err(|e| format!("the tray icon: {e}"))?;

            let on_click = actions.clone();
            TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } =
                    event
                {
                    let _ = on_click.send(TrayAction::Toggle);
                }
            }));
            // muda 0.22 takes the menu handler shared (an `Arc`).
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                let action = match event.id.as_ref() {
                    "show-hide" => TrayAction::ShowHide,
                    "quit" => TrayAction::Quit,
                    id => match id.strip_prefix("mirror-").and_then(|n| n.parse().ok()) {
                        Some(index) => TrayAction::Mirror(index),
                        None => return,
                    },
                };
                let _ = actions.send(action);
            })));

            let icon = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip(title)
                .with_icon(icon)
                .build()
                .map_err(|e| format!("the tray icon: {e}"))?;
            Ok(Self { _icon: icon, show_hide, devices })
        }

        pub(super) fn set_shown(&self, shown: bool) {
            self.show_hide.set_text(if shown { "Hide window" } else { "Show window" });
        }

        pub(super) fn set_devices(&self, devices: &[TrayDevice]) {
            while self.devices.remove_at(0).is_some() {}
            if devices.is_empty() {
                let _ = self.devices.append(&MenuItem::with_id("no-device", "No device connected", false, None));
            }
            for (index, device) in devices.iter().enumerate() {
                let item =
                    CheckMenuItem::with_id(format!("mirror-{index}"), &device.label, true, device.mirroring, None);
                let _ = self.devices.append(&item);
            }
        }
    }

    impl Drop for Tray {
        fn drop(&mut self) {
            // The handlers hold the channel; they must not outlive the icon.
            TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
            MenuEvent::set_event_handler(None);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{TrayAction, TrayDevice};
    use tokio::sync::mpsc::UnboundedSender;

    pub(super) struct Tray;

    impl Tray {
        pub(super) fn new(_title: &str, _actions: UnboundedSender<TrayAction>) -> Result<Self, String> {
            Err(format!("the tray icon is Windows-only so far ({})", std::env::consts::OS))
        }
        pub(super) fn set_shown(&self, _shown: bool) {}
        pub(super) fn set_devices(&self, _devices: &[TrayDevice]) {}
    }
}

// ---- the app's side --------------------------------------------------------------------------

use crate::app::DroidApp;
use droidiord_core::dex_wm;
use gpui_kit::{Context, Window};
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};

impl DroidApp {
    /// Puts the app in the tray, once. Where the OS has no tray yet, the log says why.
    pub fn start_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => Some(h.hwnd.get()),
            _ => None,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let title = format!("{} {}", brand::NAME, env!("CARGO_PKG_VERSION"));
        match Tray::new(&title, tx) {
            Ok(tray) => {
                self.tray = Some(tray);
                let task = cx.spawn_in(window, async move |this, cx| {
                    while let Some(action) = rx.recv().await {
                        if this.update_in(cx, |app, window, cx| app.on_tray_action(action, window, cx)).is_err() {
                            break;
                        }
                    }
                });
                self._tasks.push(task);
            }
            Err(e) => tracing::info!("no tray icon: {e}"),
        }
    }

    /// Shows the tray what the app is now; the tray changes only what differs. Menu edits only,
    /// no message to the main window, so it is safe during a render.
    pub fn sync_tray(&mut self) {
        if self.tray.is_none() {
            return;
        }
        let devices = self
            .devices
            .iter()
            .filter(|d| d.is_online())
            .map(|d| TrayDevice {
                serial: d.serial.clone(),
                label: self.device_label(&d.serial),
                mirroring: self.running.contains(&d.serial),
            })
            .collect();
        let state = TrayState { shown: self.window_shown, devices };
        if let Some(tray) = &mut self.tray {
            tray.apply(&state);
        }
    }

    /// Shows or hides the main window. The native call runs on the backend runtime, outside GPUI's
    /// own work (AGENTS.md rule 6).
    pub fn show_window(&mut self, shown: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hwnd) = self.hwnd else { return };
        self.run(window, cx, async move { dex_wm::set_shown(hwnd, shown) }, move |app, (), _, _| {
            app.window_shown = shown;
        });
    }

    fn on_tray_action(&mut self, action: TrayAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            TrayAction::Toggle => {
                let in_front = self.window_shown && self.hwnd.is_some_and(dex_wm::in_front);
                self.show_window(!in_front, window, cx);
            }
            TrayAction::ShowHide => self.show_window(!self.window_shown, window, cx),
            TrayAction::Mirror(index) => {
                let Some(serial) = self.tray.as_ref().and_then(|t| t.device(index)).map(|d| d.serial.clone()) else {
                    return;
                };
                if self.running.contains(&serial) {
                    self.stop_mirror(&serial, window, cx);
                } else {
                    self.start_mirror(&serial, window, cx);
                }
            }
            TrayAction::Quit => {
                tracing::info!("quit from the tray");
                cx.quit();
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_a_badge_with_clear_corners() {
        let rgba = super::icon_rgba(32);
        assert_eq!(rgba.len(), 32 * 32 * 4);
        let at = |x: usize, y: usize| &rgba[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(at(0, 0)[3], 0, "corners stay transparent");
        assert_eq!(at(16, 2), [0x38, 0xbd, 0xf8, 0xff], "badge in the accent colour");
        assert_eq!(at(16, 16), [0x0f, 0x17, 0x2a, 0xff], "the phone's screen in the middle");
    }
}
