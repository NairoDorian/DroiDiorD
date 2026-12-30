//! Desktop side panel: the phone's notifications, what it plays and its quick settings, over adb
//! with nothing installed on the phone. With the optional companion app the notifications also get
//! their buttons, replies and dismiss.

use super::widgets::{hint, section_heading};
use crate::app::{DroidApp, Modal};
use crate::theme::{self, alpha};
use droidiord_core::companion::{self, Status as Companion};
use droidiord_core::logbook::Level;
use droidiord_core::media::MediaSession;
use droidiord_core::notifications::PhoneNotification;
use droidiord_core::quick::{self, QuickState, Toggle, VolumeStream};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    ClickEvent, Context, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::time::{Duration, Instant};

/// How often the selected device's feed is re-read.
const FEED_EVERY: Duration = Duration::from_secs(30);
/// Notifications the side panel lists.
const SHOWN: usize = 8;
/// New phone notifications shown as PC toasts per read; more would bury the window.
const MAX_TOASTS: usize = 3;

/// Notifications in `now` that `before` did not have, or whose text changed (a new message in the same
/// conversation keeps its key), leaving out ongoing ones (music, downloads).
fn new_notifications(before: &[PhoneNotification], now: &[PhoneNotification]) -> Vec<PhoneNotification> {
    now.iter().filter(|n| !n.ongoing && !before.iter().any(|b| b.key == n.key && b.text == n.text)).cloned().collect()
}

#[derive(Default)]
pub struct PhoneFeed {
    pub notifications: Vec<PhoneNotification>,
    pub media: Option<MediaSession>,
    pub quick: Option<QuickState>,
    pub error: Option<String>,
    pub companion: Companion,
    /// A read has finished at least once.
    pub loaded: bool,
    /// When the last read started; a read in flight counts, so polls never stack.
    pub fetched: Option<Instant>,
    /// The companion's push connection is open (or opening).
    pub watching: bool,
    /// A pushed change waits for its re-read; later pushes join it.
    pub change_queued: bool,
    /// Shared files are being taken from the phone; `Some(true)`: another share came meanwhile.
    pub taking_shared: Option<bool>,
    /// Incremented on each read so stale responses are discarded.
    pub generation: u64,
}

impl DroidApp {
    pub fn refresh_phone_feed(&mut self, serial: &str, window: &mut Window, cx: &mut Context<Self>) {
        let feed = self.phone_feed.entry(serial.to_string()).or_default();
        feed.fetched = Some(Instant::now());
        feed.generation = feed.generation.wrapping_add(1);
        let generation = feed.generation;
        // Ask the companion for the media only where it was seen (or not looked for yet).
        let try_companion = !feed.loaded || feed.companion != Companion::Absent;
        let target = serial.to_string();
        let key = serial.to_string();
        self.run(
            window,
            cx,
            async move {
                tokio::join!(
                    companion::read_notifications(&target),
                    companion::now_playing(&target, try_companion),
                    quick::read(&target)
                )
            },
            move |app, ((notifications, companion), media, quick), window, cx| {
                let feed = app.phone_feed.entry(key.clone()).or_default();
                if feed.generation != generation {
                    return;
                }
                let mut fresh = Vec::new();
                let watch = companion == Companion::Active && !feed.watching;
                feed.companion = companion;
                feed.error = notifications.as_ref().err().map(|e| e.to_string());
                if let Ok(list) = notifications {
                    // The first read only fills the list; later ones announce what is new.
                    if feed.loaded {
                        fresh = new_notifications(&feed.notifications, &list);
                    }
                    feed.notifications = list;
                }
                feed.loaded = true;
                if let Ok(media) = media {
                    feed.media = media;
                }
                if let Ok(quick) = quick {
                    feed.quick = Some(quick);
                }
                for n in fresh.iter().take(MAX_TOASTS) {
                    let label = app.app_label(&key, &n.package);
                    let title = if n.title.is_empty() { label.clone() } else { format!("{label}: {}", n.title) };
                    let text = if n.text.is_empty() { title } else { format!("{title} — {}", n.text) };
                    // The log dock keeps them after the toast is gone.
                    app.logs.push_with_level("phone", &text, droidiord_core::logbook::Level::Info);
                    app.info(window, cx, text);
                }
                if watch {
                    app.watch_companion(key, window, cx);
                }
            },
        );
    }

    /// Opens the companion's push connection; the 30 s poll stays as the fallback and for media and
    /// quick settings. A closed connection is opened again by the next read that finds the companion.
    fn watch_companion(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        self.phone_feed.entry(serial.clone()).or_default().watching = true;
        let core = self.core.clone();
        let target = serial.clone();
        self.run(window, cx, companion::watch(core, target), move |app, result, _, _| {
            if let Some(feed) = app.phone_feed.get_mut(&serial) {
                feed.watching = false;
            }
            if let Err(e) = result {
                app.logs.push_with_level("companion", &format!("{serial}: no live updates: {e}"), Level::Warn);
            }
        });
    }

    /// "Send to PC" on the phone: files go to the PC's Downloads folder, text onto the clipboard.
    pub fn on_phone_shared(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let feed = self.phone_feed.entry(serial.clone()).or_default();
        if let Some(again) = &mut feed.taking_shared {
            *again = true;
            return;
        }
        feed.taking_shared = Some(false);
        let target = serial.clone();
        let into = droidiord_core::paths::downloads_dir();
        self.run(
            window,
            cx,
            async move { companion::take_shared(&target, &into).await },
            move |app, result, window, cx| {
                let again = app.phone_feed.get_mut(&serial).and_then(|f| f.taking_shared.take()).unwrap_or(false);
                let label = app.device_label(&serial);
                match result {
                    Ok(shared) => {
                        if let Some(text) = shared.text {
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                            app.success(window, cx, format!("Text from {label} is on the clipboard"));
                        }
                        match shared.files.as_slice() {
                            [] => {}
                            [one] => app.success(window, cx, format!("Received {} from {label}", one.display())),
                            many => app.success(
                                window,
                                cx,
                                format!("Received {} files from {label} in Downloads", many.len()),
                            ),
                        }
                    }
                    Err(e) => app.error(window, cx, format!("Could not take what {label} shared: {e}")),
                }
                if again {
                    app.on_phone_shared(serial, window, cx);
                }
            },
        );
    }

    /// The companion pushed a change: re-read once the burst is over.
    pub fn on_phone_changed(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let feed = self.phone_feed.entry(serial.clone()).or_default();
        if feed.change_queued {
            return;
        }
        feed.change_queued = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = this.update_in(cx, |app, window, cx| {
                if let Some(feed) = app.phone_feed.get_mut(&serial) {
                    feed.change_queued = false;
                }
                app.refresh_phone_feed(&serial, window, cx);
            });
        })
        .detach();
    }

    /// Switches a quick setting, shows it at once, then re-reads what the phone made of it.
    fn set_quick_toggle(
        &mut self,
        serial: String,
        toggle: Toggle,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.phone_feed.get_mut(&serial).and_then(|f| f.quick.as_mut()) {
            state.toggles.retain(|(t, _)| *t != toggle);
            state.toggles.push((toggle, on));
        }
        cx.notify();
        let target = serial.clone();
        self.run(window, cx, async move { quick::set(&target, toggle, on).await }, move |app, result, window, cx| {
            if let Err(e) = result {
                app.error(window, cx, format!("{}: {e}", toggle.label()));
            }
            // `svc` and `cmd` return before the radio settles; read back a little later.
            app.refresh_phone_feed_later(serial, window, cx);
        });
    }

    /// Re-reads the feed in 2 s, once the phone has acted on a change.
    fn refresh_phone_feed_later(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update_in(cx, |app, window, cx| app.refresh_phone_feed(&serial, window, cx));
        })
        .detach();
    }

    /// Installs (or repairs) the companion app and turns on its notification access.
    fn install_companion(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = serial.clone();
        self.run_busy(
            "companion",
            window,
            cx,
            async move { companion::install(&target).await },
            move |app, result, window, cx| {
                match result {
                    Ok(()) => {
                        app.success(window, cx, "Companion app installed: reply to and dismiss notifications here.")
                    }
                    Err(e) => app.error(window, cx, format!("Companion app: {e}")),
                }
                // The system binds its notification listener a moment after access is granted.
                app.refresh_phone_feed_later(serial, window, cx);
            },
        );
    }

    fn remove_companion(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = serial.clone();
        self.run_busy(
            "companion",
            window,
            cx,
            async move { companion::uninstall(&target).await },
            move |app, result, window, cx| {
                if let Err(e) = result {
                    app.error(window, cx, format!("Companion app: {e}"));
                }
                app.refresh_phone_feed(&serial, window, cx);
            },
        );
    }

    /// Runs a companion command on a notification, then re-reads the feed.
    fn act_on_notification(
        &mut self,
        serial: String,
        what: &'static str,
        job: impl std::future::Future<Output = droidiord_core::Result<()>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(window, cx, job, move |app, result, window, cx| {
            if let Err(e) = result {
                app.error(window, cx, format!("{what}: {e}"));
            }
            app.refresh_phone_feed_later(serial, window, cx);
        });
    }

    fn dismiss_notification(&mut self, serial: String, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(feed) = self.phone_feed.get_mut(&serial) {
            feed.notifications.retain(|n| n.key != key);
        }
        cx.notify();
        let target = serial.clone();
        self.act_on_notification(serial, "Dismiss", async move { companion::dismiss(&target, &key).await }, window, cx);
    }

    fn press_notification_action(
        &mut self,
        serial: String,
        key: String,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = serial.clone();
        self.act_on_notification(
            serial,
            "Notification button",
            async move { companion::press(&target, &key, index).await },
            window,
            cx,
        );
    }

    /// Sends the text typed in the reply box ([`Modal::Reply`]).
    pub(crate) fn send_reply(
        &mut self,
        serial: String,
        key: String,
        index: usize,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        let target = serial.clone();
        self.act_on_notification(
            serial,
            "Reply",
            async move { companion::reply(&target, &key, index, &text).await },
            window,
            cx,
        );
    }

    fn nudge_brightness(&mut self, serial: String, step: i32, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.phone_feed.get_mut(&serial).and_then(|f| f.quick.as_mut()) else { return };
        let level = (state.brightness.unwrap_or(128) as i32 + step).clamp(1, 255) as u32;
        state.brightness = Some(level);
        state.toggles.retain(|(t, _)| *t != Toggle::AutoBrightness);
        state.toggles.push((Toggle::AutoBrightness, false));
        cx.notify();
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { quick::set_brightness(&target, level).await },
            move |app, result, window, cx| {
                if let Err(e) = result {
                    app.error(window, cx, format!("Brightness: {e}"));
                    app.refresh_phone_feed_later(serial, window, cx);
                }
            },
        );
    }

    fn set_volume_level(
        &mut self,
        serial: String,
        stream: VolumeStream,
        level: u32,
        max: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let level = level.min(max);
        if let Some(state) = self.phone_feed.get_mut(&serial).and_then(|f| f.quick.as_mut()) {
            if let Some(entry) = state.volumes.iter_mut().find(|(s, _, _)| *s == stream) {
                entry.1 = level;
            } else {
                state.volumes.push((stream, level, max));
            }
            if stream == VolumeStream::Media {
                state.volume = Some((level, max));
            }
        }
        cx.notify();
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { quick::set_stream_volume(&target, stream, level).await },
            move |app, result, window, cx| {
                if let Err(e) = result {
                    app.error(window, cx, format!("{} volume: {e}", stream.label()));
                    app.refresh_phone_feed_later(serial, window, cx);
                }
            },
        );
    }

    fn nudge_volume(
        &mut self,
        serial: String,
        stream: VolumeStream,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((cur, max)) =
            self.phone_feed.get(&serial).and_then(|f| f.quick.as_ref()).and_then(|q| q.volume_of(stream))
        else {
            return;
        };
        let next = (cur as i32 + delta).clamp(0, max as i32) as u32;
        self.set_volume_level(serial, stream, next, max, window, cx);
    }

    fn toggle_mute_stream(
        &mut self,
        serial: String,
        stream: VolumeStream,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((cur, max)) =
            self.phone_feed.get(&serial).and_then(|f| f.quick.as_ref()).and_then(|q| q.volume_of(stream))
        else {
            return;
        };
        let next = if cur > 0 { 0 } else { (max / 2).max(1) };
        self.set_volume_level(serial, stream, next, max, window, cx);
    }

    fn render_quick_volumes(
        &self,
        serial: &str,
        state: &QuickState,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = theme::palette(cx);
        let mut rows = Vec::new();
        for stream in VolumeStream::ALL {
            let Some((cur, max)) = state.volume_of(stream) else { continue };
            let pct = if max == 0 { 0.0 } else { (cur as f32 / max as f32 * 100.0).min(100.0) };
            let icon = match stream {
                VolumeStream::Media if cur == 0 => IconName::VolumeX,
                VolumeStream::Media => IconName::Volume2,
                VolumeStream::Ring => IconName::Phone,
                VolumeStream::Notification => IconName::Bell,
                VolumeStream::Alarm => IconName::AlarmClock,
            };
            let (s_mute, s_down, s_up) = (serial.to_string(), serial.to_string(), serial.to_string());
            let label_el = if stream == VolumeStream::Media {
                Button::new(ElementId::Name(format!("vol-mute-{stream:?}").into()))
                    .xsmall()
                    .ghost()
                    .icon(icon)
                    .tooltip(if cur == 0 { "Unmute media" } else { "Mute media" })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.toggle_mute_stream(s_mute.clone(), stream, window, cx)
                    }))
                    .into_any_element()
            } else {
                div()
                    .w(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(icon).xsmall().text_color(p.text_dim))
                    .into_any_element()
            };
            rows.push(
                v_flex()
                    .gap(px(2.0))
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(label_el)
                            .child(
                                div()
                                    .flex_1()
                                    .text_xs()
                                    .text_color(p.text_dim)
                                    .child(format!("{} {cur}/{max}", stream.label())),
                            )
                            .child(
                                Button::new(ElementId::Name(format!("vol-down-{stream:?}").into()))
                                    .xsmall()
                                    .icon(IconName::Minus)
                                    .tooltip("Quieter")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.nudge_volume(s_down.clone(), stream, -1, window, cx)
                                    })),
                            )
                            .child(
                                Button::new(ElementId::Name(format!("vol-up-{stream:?}").into()))
                                    .xsmall()
                                    .icon(IconName::Plus)
                                    .tooltip("Louder")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        this.nudge_volume(s_up.clone(), stream, 1, window, cx)
                                    })),
                            ),
                    )
                    .child(Progress::new(ElementId::Name(format!("vol-bar-{stream:?}").into())).value(pct)),
            );
        }
        (!rows.is_empty()).then(|| v_flex().gap_1p5().children(rows))
    }

    /// The Quick settings card's body; nothing until the first read.
    pub(super) fn render_quick_settings(
        &self,
        serial: &str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let p = theme::palette(cx);
        let state = self.phone_feed.get(serial)?.quick.as_ref()?;
        let mut toggles = h_flex().gap_1().flex_wrap();
        for toggle in Toggle::ALL {
            let Some(on) = state.get(toggle) else { continue };
            let serial = serial.to_string();
            toggles = toggles.child(
                Button::new(ElementId::Name(format!("qs-{toggle:?}").into()))
                    .xsmall()
                    .label(toggle.label())
                    .when(on, |b| b.primary())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_quick_toggle(serial.clone(), toggle, !on, window, cx)
                    })),
            );
        }
        let brightness = state.brightness.map(|level| {
            let pct = (level * 100 / 255).min(100);
            let (down, up) = (serial.to_string(), serial.to_string());
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(Icon::new(IconName::Sun).xsmall().text_color(theme::amber()))
                        .child(div().flex_1().text_xs().text_color(p.text_dim).child(format!("Brightness {pct}%")))
                        .child(Button::new("qs-dim").xsmall().icon(IconName::Minus).tooltip("Dimmer").on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.nudge_brightness(down.clone(), -25, window, cx)
                            }),
                        ))
                        .child(Button::new("qs-bright").xsmall().icon(IconName::Plus).tooltip("Brighter").on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.nudge_brightness(up.clone(), 25, window, cx)
                            }),
                        )),
                )
                .child(Progress::new("qs-brightness-bar").value(pct as f32))
        });
        let volumes = self.render_quick_volumes(serial, state, cx);
        Some(
            v_flex()
                .gap_2()
                .child(section_heading(&p, IconName::SlidersVertical, "Quick settings"))
                .child(toggles)
                .children(brightness)
                .children(volumes),
        )
    }

    /// Re-reads the feed of the selected device when the last read is old (on every tab, so new
    /// notifications reach the PC).
    pub fn poll_phone_feed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let online = self.devices.iter().any(|d| d.serial == serial && d.is_online());
        let due = self.phone_feed.get(&serial).and_then(|f| f.fetched).is_none_or(|at| at.elapsed() >= FEED_EVERY);
        if online && due {
            self.refresh_phone_feed(&serial, window, cx);
        }
    }

    /// The installed app's label, else one made from the package name.
    fn app_label(&self, serial: &str, package: &str) -> String {
        self.device_apps
            .get(serial)
            .and_then(|apps| apps.iter().find(|a| a.package_name == package))
            .map(|a| a.label.clone())
            .unwrap_or_else(|| droidiord_core::apps::humanize_package_label(package))
    }

    /// The "now playing" line of the Media card; nothing when the phone plays nothing.
    pub(super) fn render_now_playing(&self, serial: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let p = theme::palette(cx);
        let media = self.phone_feed.get(serial)?.media.as_ref()?;
        let label = self.app_label(serial, &media.package);
        let title = if media.title.is_empty() { label.clone() } else { media.title.clone() };
        let subtitle = if media.artist.is_empty() { label.clone() } else { media.artist.clone() };
        let state = if media.is_playing() { "Playing" } else { "Paused" };
        let cover = match &media.art {
            Some(path) => {
                gpui_kit::img(path.clone()).flex_none().w(px(44.0)).h(px(44.0)).rounded(px(6.0)).into_any_element()
            }
            None => self.badge_for(serial, &media.package, &label, 28.0),
        };
        Some(
            h_flex()
                .gap_2()
                .child(cover)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(div().text_xs().font_weight(FontWeight::BOLD).truncate().child(title))
                        .child(div().text_xs().text_color(p.text_dim).truncate().child(subtitle)),
                )
                .child(div().flex_none().text_size(px(10.0)).text_color(p.text_dim).child(state)),
        )
    }

    /// The Notifications card's body: newest first, a click opens the app in its own window.
    pub(super) fn render_notifications(&self, serial: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let feed = self.phone_feed.get(serial);
        let list = feed.map(|f| f.notifications.as_slice()).unwrap_or_default();
        let refresh_serial = serial.to_string();
        let mut column = v_flex().gap_1().child(
            h_flex()
                .justify_between()
                .items_center()
                .child(section_heading(&p, IconName::Bell, format!("Notifications ({})", list.len())))
                .child(
                    Button::new("feed-refresh")
                        .xsmall()
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .tooltip("Refresh notifications")
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.refresh_phone_feed(&refresh_serial, window, cx)
                        })),
                ),
        );
        for (ix, n) in list.iter().take(SHOWN).enumerate() {
            column = column.child(self.render_notification(serial, ix, n, cx));
        }
        let status = match feed {
            Some(f) if f.error.is_some() => f.error.clone(),
            Some(f) if f.loaded && list.is_empty() => Some("No notifications.".into()),
            Some(f) if f.loaded => None,
            _ => Some("Reading the phone's notifications…".into()),
        };
        let companion = feed.filter(|f| f.loaded).map(|f| self.render_companion_status(serial, &f.companion, cx));
        column
            .children(status.map(|s| hint(&p, s)))
            .when(list.len() > SHOWN, |el| el.child(hint(&p, format!("and {} more on the phone", list.len() - SHOWN))))
            .children(companion)
    }

    /// The companion app's offer, trouble, or a way to remove it.
    fn render_companion_status(
        &self,
        serial: &str,
        state: &Companion,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let serial = serial.to_string();
        let (note, button) = match state {
            Companion::Absent => (
                Some("Reply, press buttons and dismiss from here with the small companion app.".to_string()),
                Button::new("companion-install").xsmall().icon(IconName::Download).label("Install companion"),
            ),
            Companion::Broken(e) => (
                Some(format!("Companion app: {e}")),
                Button::new("companion-repair").xsmall().icon(IconName::Wrench).label("Repair"),
            ),
            Companion::Active => {
                (None, Button::new("companion-remove").xsmall().ghost().icon(IconName::Trash).label("Remove companion"))
            }
        };
        let remove = *state == Companion::Active;
        h_flex().gap_2().pt_1().child(div().flex_1().min_w_0().children(note.map(|n| hint(&p, n)))).child(
            button.loading(self.is_busy("companion")).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if remove {
                    this.remove_companion(serial.clone(), window, cx);
                } else {
                    this.install_companion(serial.clone(), window, cx);
                }
            })),
        )
    }

    /// The notification's buttons and Dismiss; needs the companion app.
    fn render_notification_actions(
        &self,
        serial: &str,
        n: &PhoneNotification,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut row = h_flex().gap_1().flex_wrap().pt_1();
        for (index, action) in n.actions.iter().enumerate() {
            let (serial, key, reply) = (serial.to_string(), n.key.clone(), action.reply);
            let label = if reply { format!("{}…", action.title) } else { action.title.clone() };
            row = row.child(
                Button::new(ElementId::Name(format!("na-{}-{index}", n.key).into()))
                    .xsmall()
                    .when(reply, |b| b.icon(IconName::MessageSquare))
                    .label(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation(); // the row behind opens the app
                        if reply {
                            this.open_modal(
                                Modal::Reply { serial: serial.clone(), key: key.clone(), index },
                                window,
                                cx,
                            );
                        } else {
                            this.press_notification_action(serial.clone(), key.clone(), index, window, cx);
                        }
                    })),
            );
        }
        if !n.ongoing {
            let (serial, key) = (serial.to_string(), n.key.clone());
            row = row.child(
                Button::new(ElementId::Name(format!("nd-{}", n.key).into()))
                    .xsmall()
                    .ghost()
                    .icon(IconName::X)
                    .label("Dismiss")
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.dismiss_notification(serial.clone(), key.clone(), window, cx);
                    })),
            );
        }
        row
    }

    fn render_notification(
        &self,
        serial: &str,
        ix: usize,
        n: &PhoneNotification,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let label = self.app_label(serial, &n.package);
        let launchable =
            self.device_apps.get(serial).is_some_and(|apps| apps.iter().any(|a| a.package_name == n.package))
                || self
                    .caps
                    .get(serial)
                    .and_then(|c| c.apps.as_ref())
                    .is_some_and(|apps| apps.iter().any(|a| a.package_name == n.package));
        let title = if n.title.is_empty() { label.clone() } else { n.title.clone() };
        let when = n
            .when_ms
            .and_then(|ms| chrono::DateTime::from_timestamp_millis(ms as i64))
            .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
            .unwrap_or_default();
        let package = n.package.clone();
        let open_label = label.clone();
        let active = self.phone_feed.get(serial).is_some_and(|f| f.companion == Companion::Active);
        let actions = active.then(|| self.render_notification_actions(serial, n, cx));
        h_flex()
            .id(ElementId::Name(format!("notif-{ix}").into()))
            .gap_2()
            .items_start()
            .p_1()
            .rounded(px(6.0))
            .child(self.badge_for(serial, &n.package, &label, 24.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .truncate()
                                    .child(title),
                            )
                            .child(div().flex_none().text_size(px(10.0)).text_color(p.text_dim).child(when)),
                    )
                    .when(!n.text.is_empty(), |el| {
                        el.child(div().text_xs().text_color(p.text_dim).line_clamp(2).child(n.text.clone()))
                    })
                    .child(div().text_size(px(10.0)).text_color(p.text_dim).truncate().child(label))
                    .children(actions),
            )
            .when(launchable, |el| {
                el.cursor_pointer().hover(move |s| s.bg(alpha(p.text, 0.06))).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let form_factor = this.shell.default_form_factor.clone();
                        this.launch_app_window(package.clone(), open_label.clone(), &form_factor, None, window, cx);
                    },
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(key: &str, ongoing: bool) -> PhoneNotification {
        PhoneNotification { key: key.into(), ongoing, ..Default::default() }
    }

    #[test]
    fn announces_only_new_dismissable_notifications() {
        let before = [note("a", false)];
        let now = [note("a", false), note("b", false), note("music", true)];
        let fresh: Vec<_> = new_notifications(&before, &now).into_iter().map(|n| n.key).collect();
        assert_eq!(fresh, ["b"]);

        let mut updated = note("a", false);
        updated.text = "second message".into();
        let fresh: Vec<_> = new_notifications(&before, &[updated]).into_iter().map(|n| n.key).collect();
        assert_eq!(fresh, ["a"]);
    }
}
