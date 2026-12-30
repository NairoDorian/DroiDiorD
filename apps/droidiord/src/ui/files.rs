//! Files tab: browse the phone's storage and copy files both ways, over plain adb
//! with nothing installed on the phone.

use super::widgets::{hint, section_heading, select_with_icon};
use crate::app::{DroidApp, Modal, Tab};
use crate::theme::{self, alpha};
use droidiord_core::files::{self, EntryKind, PushProgress, RemoteEntry};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{Disableable as _, Icon, Side, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, ClickEvent, Context, ElementId, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// PC-to-phone copies, oldest first, for every device.
#[derive(Default)]
pub struct Transfers {
    pub items: Vec<Transfer>,
    next_id: u64,
    /// A redraw timer runs while a copy does.
    ticking: bool,
}

impl Transfers {
    pub fn active_count(&self) -> usize {
        self.items.iter().filter(|t| t.is_active()).count()
    }
}

pub struct Transfer {
    pub id: u64,
    pub serial: String,
    pub local: PathBuf,
    /// The phone folder it goes into.
    pub dir: String,
    pub progress: Arc<PushProgress>,
    pub state: TransferState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TransferState {
    Queued,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

impl Transfer {
    fn is_active(&self) -> bool {
        matches!(self.state, TransferState::Queued | TransferState::Running)
    }

    fn name(&self) -> String {
        self.local.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }
}

pub struct FilesView {
    pub dir: String,
    pub entries: Vec<RemoteEntry>,
    pub error: Option<String>,
    pub loading: bool,
    pub loaded: bool,
    pub generation: u64,
}

impl Default for FilesView {
    fn default() -> Self {
        Self { dir: "/sdcard".into(), entries: Vec::new(), error: None, loading: false, loaded: false, generation: 0 }
    }
}

impl DroidApp {
    /// Shows `dir` of the device in the Files tab.
    pub fn open_phone_folder(&mut self, serial: &str, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.files.entry(serial.to_string()).or_default();
        view.dir = dir.clone();
        view.loading = true;
        view.generation = view.generation.wrapping_add(1);
        let generation = view.generation;
        cx.notify();
        let target = serial.to_string();
        let key = serial.to_string();
        let listing = dir.clone();
        self.run(window, cx, async move { files::list_dir(&target, &listing).await }, move |app, result, _, _| {
            let Some(view) = app.files.get_mut(&key) else { return };
            // The user may have moved on while this folder loaded.
            if view.generation != generation || view.dir != dir {
                return;
            }
            view.loading = false;
            view.loaded = true;
            match result {
                Ok(entries) => {
                    view.entries = entries;
                    view.error = None;
                }
                Err(e) => {
                    view.entries.clear();
                    view.error = Some(e.to_string());
                }
            }
        });
    }

    /// Loads the selected device's folder the first time the Files tab shows it.
    pub fn load_files_if_needed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(serial) = self.selected.clone() else { return };
        let online = self.devices.iter().any(|d| d.serial == serial && d.is_online());
        let view = self.files.entry(serial.clone()).or_default();
        if self.tab == Tab::Files && online && !view.loaded && !view.loading {
            let dir = view.dir.clone();
            self.open_phone_folder(&serial, dir, window, cx);
        }
    }

    /// Copies PC files or folders into the folder the Files tab shows (APKs too: no install here).
    pub fn push_into_folder(
        &mut self,
        serial: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dir = self.files.get(&serial).map(|v| v.dir.clone()).unwrap_or_else(|| FilesView::default().dir);
        self.queue_push(serial, paths, dir, window, cx);
    }

    /// Queues PC files or folders for copying into `dir` on the phone. One copy runs per
    /// device at a time; the Files tab shows the queue.
    pub fn queue_push(
        &mut self,
        serial: String,
        paths: Vec<PathBuf>,
        dir: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let queue = &mut self.transfers;
        // A new batch on an idle device starts a fresh list.
        if !queue.items.iter().any(|t| t.serial == serial && t.is_active()) {
            queue.items.retain(|t| t.serial != serial);
        }
        for local in paths {
            queue.next_id += 1;
            let id = queue.next_id;
            let (serial, dir, state) = (serial.clone(), dir.clone(), TransferState::Queued);
            queue.items.push(Transfer { id, serial, local, dir, progress: Arc::default(), state });
        }
        self.pump_transfers(window, cx);
    }

    /// Starts the next queued copy of every device that has none running.
    fn pump_transfers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut busy: HashSet<String> = self
            .transfers
            .items
            .iter()
            .filter(|t| t.state == TransferState::Running)
            .map(|t| t.serial.clone())
            .collect();
        let mut starting = Vec::new();
        for t in &mut self.transfers.items {
            if t.state == TransferState::Queued && busy.insert(t.serial.clone()) {
                t.state = TransferState::Running;
                starting.push((t.id, t.serial.clone(), t.local.clone(), t.dir.clone(), t.progress.clone()));
            }
        }
        for (id, serial, local, dir, progress) in starting {
            self.run(
                window,
                cx,
                async move { files::push_tracked(&serial, &local, &dir, &progress).await },
                move |app, result, window, cx| app.on_push_done(id, result, window, cx),
            );
            self.tick_transfers(window, cx);
        }
    }

    fn on_push_done(
        &mut self,
        id: u64,
        result: droidiord_core::Result<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(t) = self.transfers.items.iter_mut().find(|t| t.id == id) else { return };
        t.state = match result {
            Ok(true) => TransferState::Done,
            Ok(false) => TransferState::Cancelled,
            Err(e) => TransferState::Failed(e.to_string()),
        };
        let (serial, dir, name) = (t.serial.clone(), t.dir.clone(), t.name());
        if matches!(t.state, TransferState::Done) && files::is_media_filename(&name) {
            let remote = files::join(&dir, &name);
            let mut sent_via_socket = false;
            for w in self.app_windows.iter().filter(|w| w.serial == serial && w.live) {
                let r = remote.clone();
                if w.handle.update(cx, |view, _, _| view.scan_file(r)).is_ok() {
                    sent_via_socket = true;
                    break;
                }
            }
            if !sent_via_socket && let Some(pane) = self.desk.panes.iter().find(|p| p.serial == serial && p.live) {
                pane.view.read(cx).scan_file(remote.clone());
                sent_via_socket = true;
            }
            if !sent_via_socket {
                let s = serial.clone();
                let r = remote;
                self.core.spawn(async move {
                    let _ = files::scan_media_file(&s, &r).await;
                });
            }
        }
        if let TransferState::Failed(e) = &t.state {
            let message = format!("Could not copy {name} to the phone: {e}");
            self.error(window, cx, message);
        }
        let mine = || self.transfers.items.iter().filter(|t| t.serial == serial);
        let done = mine().filter(|t| t.state == TransferState::Done).count();
        if done > 0 && !mine().any(Transfer::is_active) {
            let label = self.device_label(&serial);
            self.success(window, cx, format!("Copied {done} item(s) to {label}"));
        }
        if self.files.get(&serial).is_some_and(|v| v.dir == dir) {
            self.open_phone_folder(&serial, dir, window, cx);
        }
        self.pump_transfers(window, cx);
    }

    fn cancel_transfer(&mut self, id: u64) {
        let Some(t) = self.transfers.items.iter_mut().find(|t| t.id == id) else { return };
        match t.state {
            TransferState::Queued => t.state = TransferState::Cancelled,
            // The copy stops at its next check; `on_push_done` records it.
            TransferState::Running => t.progress.cancel.store(true, Ordering::Relaxed),
            _ => {}
        }
    }

    /// Redraws the queue while copies run (their progress lives in atomics, not events).
    fn tick_transfers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.transfers.ticking, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let running = this.update(cx, |app, cx| {
                    cx.notify();
                    app.transfers.ticking = app.transfers.items.iter().any(|t| t.state == TransferState::Running);
                    app.transfers.ticking
                });
                if !running.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn pick_into_folder(&mut self, serial: String, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Copy to the phone".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update_in(cx, |app, window, cx| app.push_into_folder(serial, paths, window, cx));
        })
        .detach();
    }

    /// Copies a phone file or folder to `Downloads/<app name>` on the PC.
    fn save_to_pc(&mut self, serial: String, remote: String, window: &mut Window, cx: &mut Context<Self>) {
        self.info(window, cx, format!("Copying {remote} to the PC…"));
        self.run(
            window,
            cx,
            async move { files::pull(&serial, &remote, &droidiord_core::paths::downloads_dir()).await },
            |app, result, window, cx| match result {
                Ok(path) => app.success(window, cx, format!("Saved {}", path.display())),
                Err(e) => app.error(window, cx, format!("Could not copy: {e}")),
            },
        );
    }

    /// Asks, then deletes a phone file or folder and reloads its folder.
    fn delete_phone_file(
        &mut self,
        serial: String,
        path: String,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let detail = if folder {
            format!("{path} and everything in it will be gone. This cannot be undone.")
        } else {
            format!("{path} will be gone. This cannot be undone.")
        };
        let name = path.rsplit('/').next().unwrap_or_default().to_string();
        self.confirm(window, cx, format!("Delete {name} from the phone?"), detail, "Delete", move |app, window, cx| {
            let target = serial.clone();
            let gone = path.clone();
            app.run(window, cx, async move { files::delete(&target, &gone).await }, move |app, result, window, cx| {
                match result {
                    Ok(()) => app.success(window, cx, format!("Deleted {name}")),
                    Err(e) => app.error(window, cx, format!("Could not delete {name}: {e}")),
                }
                let target_dir = files::parent(&path);
                if app.files.get(&serial).is_some_and(|v| v.dir == target_dir) {
                    app.open_phone_folder(&serial, target_dir, window, cx);
                }
            });
        });
    }

    pub(crate) fn rename_phone_file(
        &mut self,
        serial: String,
        path: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = serial.clone();
        self.run(
            window,
            cx,
            async move { files::rename(&target, &path, &name).await },
            move |app, result, window, cx| match result {
                Ok(to) => {
                    let target_dir = files::parent(&to);
                    if app.files.get(&serial).is_some_and(|v| v.dir == target_dir) {
                        app.open_phone_folder(&serial, target_dir, window, cx);
                    }
                }
                Err(e) => app.error(window, cx, format!("Could not rename: {e}")),
            },
        );
    }

    pub(crate) fn make_phone_folder(
        &mut self,
        serial: String,
        dir: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = serial.clone();
        let parent = dir.clone();
        self.run(
            window,
            cx,
            async move { files::make_dir(&target, &parent, &name).await },
            move |app, result, window, cx| match result {
                Ok(_) => {
                    if app.files.get(&serial).is_some_and(|v| v.dir == dir) {
                        app.open_phone_folder(&serial, dir, window, cx);
                    }
                }
                Err(e) => app.error(window, cx, format!("Could not create the folder: {e}")),
            },
        );
    }

    pub(crate) fn render_files(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(empty) = self.when_no_device(cx) {
            return empty;
        }
        let p = theme::palette(cx);
        let serial = self.selected.clone().unwrap_or_default();
        let online = self.devices.iter().any(|d| d.serial == serial && d.is_online());
        let query = self.input_text(&self.inputs.files_search, cx).to_lowercase();
        let default_view = FilesView::default();
        let view = self.files.get(&serial).unwrap_or(&default_view);
        let filtered_count =
            view.entries.iter().filter(|e| query.is_empty() || e.name.to_lowercase().contains(&query)).count();
        // Only the rows in sight are built, so folders with thousands of files stay quick.
        let list_serial = serial.clone();
        let list = gpui_kit::uniform_list(
            "files-list",
            filtered_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let query = this.input_text(&this.inputs.files_search, cx).to_lowercase();
                let Some(view) = this.files.get(&list_serial) else { return Vec::new() };
                let matches: Vec<(usize, &RemoteEntry)> = view
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| query.is_empty() || e.name.to_lowercase().contains(&query))
                    .collect();
                let range = range.start.min(matches.len())..range.end.min(matches.len());
                range
                    .map(|pos| {
                        let (ix, entry) = matches[pos];
                        this.render_file_row(&list_serial, &view.dir, ix, entry, cx).into_any_element()
                    })
                    .collect()
            }),
        );
        let status = if let Some(error) = &view.error {
            Some(error.clone())
        } else if view.loading && view.entries.is_empty() {
            Some("Reading the folder…".into())
        } else if view.loaded && view.entries.is_empty() {
            Some("This folder is empty.".into())
        } else if view.loaded && filtered_count == 0 {
            Some("No files match the filter.".into())
        } else {
            None
        };
        let columns = h_flex()
            .w_full()
            .gap_3()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(p.border)
            .text_xs()
            .text_color(p.text_dim)
            .child(div().flex_1().child("NAME"))
            .child(div().w(px(80.0)).flex_none().text_right().child("SIZE"))
            .child(div().w(px(120.0)).flex_none().child("MODIFIED"))
            .child(div().w(px(230.0)).flex_none().text_right().child("ACTIONS"));
        v_flex()
            .size_full()
            .p_4()
            .gap_2p5()
            .child(self.render_files_toolbar(&serial, &view.dir, view.loading, online, cx))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div().w(px(280.0)).child(
                            Input::new(&self.inputs.files_search)
                                .small()
                                .prefix(Icon::new(IconName::Search).xsmall())
                                .cleanable(true),
                        ),
                    )
                    .child(hint(&p, "Drop files from the PC on this window to copy them into this folder.")),
            )
            .children(self.render_transfers(&serial, cx))
            .child(columns)
            .children(status.map(|s| hint(&p, s)))
            .child(list.flex_1().min_h_0())
            .into_any_element()
    }

    /// The copy queue of one device, with progress and Cancel; nothing when it is empty.
    fn render_transfers(&self, serial: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mut mine: Vec<&Transfer> = self.transfers.items.iter().filter(|t| t.serial == serial).collect();
        if mine.is_empty() {
            return None;
        }
        mine.reverse();
        mine.sort_by_key(|t| u8::from(t.state != TransferState::Running));
        let p = theme::palette(cx);
        let active = mine.iter().any(|t| t.is_active());
        let clear_serial = serial.to_string();
        let mut list = v_flex().id("transfers-list").gap_1().max_h(px(180.0)).overflow_y_scroll();
        for t in mine {
            let id = t.id;
            let status: AnyElement = match &t.state {
                TransferState::Running => {
                    let total = t.progress.total.load(Ordering::Relaxed);
                    let sent = t.progress.sent.load(Ordering::Relaxed).min(total);
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(120.0))
                                .child(Progress::new(("transfer", id)).value(f32::from(t.progress.percent()))),
                        )
                        .child(format!("{} of {}", files::human_size(sent), files::human_size(total)))
                        .into_any_element()
                }
                TransferState::Queued => "Waiting".into_any_element(),
                TransferState::Done => "Copied".into_any_element(),
                TransferState::Cancelled => "Cancelled".into_any_element(),
                TransferState::Failed(e) => {
                    div().text_color(theme::rose()).truncate().child(e.clone()).into_any_element()
                }
            };
            list = list.child(
                h_flex()
                    .gap_3()
                    .text_xs()
                    .child(div().flex_1().min_w_0().truncate().child(format!("{} → {}", t.name(), t.dir)))
                    .child(div().flex_none().max_w(px(320.0)).text_color(p.text_dim).child(status))
                    .when(t.is_active(), |el| {
                        el.child(Button::new(("transfer-cancel", id)).xsmall().ghost().label("Cancel").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.cancel_transfer(id);
                                cx.notify();
                            }),
                        ))
                    }),
            );
        }
        let header = h_flex()
            .gap_2()
            .items_center()
            .child(div().flex_1().child(section_heading(&p, IconName::Upload, "Copies to the phone")))
            .when(!active, |el| {
                el.child(Button::new("transfers-clear").xsmall().ghost().label("Clear").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.transfers.items.retain(|t| t.serial != clear_serial);
                        cx.notify();
                    },
                )))
            });
        Some(
            v_flex()
                .gap_1()
                .p_2()
                .rounded(px(8.0))
                .bg(alpha(p.text, 0.04))
                .child(header)
                .child(list)
                .into_any_element(),
        )
    }

    fn render_files_toolbar(
        &self,
        serial: &str,
        dir: &str,
        loading: bool,
        online: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let open = |id: String, label: String, path: String, serial: String| {
            Button::new(ElementId::Name(id.into())).xsmall().ghost().label(label).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| this.open_phone_folder(&serial, path.clone(), window, cx),
            ))
        };
        let mut crumbs = h_flex().flex_1().min_w_0().overflow_hidden().gap_px();
        for (ix, (label, path)) in files::crumbs(dir).into_iter().enumerate() {
            if ix > 1 {
                crumbs = crumbs.child(div().text_xs().text_color(p.text_dim).child("/"));
            }
            crumbs = crumbs.child(open(format!("crumb-{ix}"), label, path, serial.to_string()).disabled(!online));
        }
        let (pick_serial, save_serial, save_dir) = (serial.to_string(), serial.to_string(), dir.to_string());
        let jump_serial = serial.to_string();
        let new_folder = Modal::NewPhoneFolder { serial: serial.to_string(), dir: dir.to_string() };
        let quick_folders = vec![
            ("Storage (/sdcard)".into(), "/sdcard".into()),
            ("Downloads".into(), "/sdcard/Download".into()),
            ("Camera (DCIM)".into(), "/sdcard/DCIM".into()),
            ("Pictures".into(), "/sdcard/Pictures".into()),
            ("Documents".into(), "/sdcard/Documents".into()),
        ];
        h_flex()
            .gap_1p5()
            .flex_wrap()
            .child(
                open("files-up".into(), String::new(), files::parent(dir), serial.to_string())
                    .icon(IconName::ArrowUp)
                    .tooltip("Parent folder")
                    .disabled(!online || dir == "/"),
            )
            .child(
                open("files-refresh".into(), String::new(), dir.to_string(), serial.to_string())
                    .icon(IconName::RefreshCw)
                    .tooltip("Refresh folder")
                    .loading(loading)
                    .disabled(!online),
            )
            .child(select_with_icon(
                "files-quick",
                IconName::HardDrive,
                quick_folders,
                dir,
                "Quick folders",
                !online,
                super::widgets::picker(cx, move |app, target_dir, window, cx| {
                    app.open_phone_folder(&jump_serial, target_dir, window, cx);
                }),
            ))
            .child(crumbs)
            .child(
                Button::new("files-mkdir")
                    .small()
                    .icon(IconName::FolderPlus)
                    .label("New folder")
                    .disabled(!online)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_modal(new_folder.clone(), window, cx)
                    })),
            )
            .child(
                Button::new("files-push")
                    .small()
                    .icon(IconName::Upload)
                    .label("Copy files…")
                    .disabled(!online)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.pick_into_folder(pick_serial.clone(), window, cx)
                    })),
            )
            .child(
                Button::new("files-pull-dir")
                    .small()
                    .icon(IconName::Download)
                    .label("Save folder")
                    .disabled(!online)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.save_to_pc(save_serial.clone(), save_dir.clone(), window, cx)
                    })),
            )
            .child(
                Button::new("files-downloads")
                    .small()
                    .ghost()
                    .icon(IconName::ExternalLink)
                    .label("PC folder")
                    .tooltip("Open received files folder on this PC")
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.open_with_system(&droidiord_core::paths::downloads_dir())
                    })),
            )
    }

    fn render_file_row(
        &self,
        serial: &str,
        dir: &str,
        ix: usize,
        entry: &RemoteEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = theme::palette(cx);
        let path = files::join(dir, &entry.name);
        let (name, folder, row_icon) = match &entry.kind {
            EntryKind::Dir => (format!("{}/", entry.name), true, IconName::Folder),
            EntryKind::Link(target) => (format!("{} → {target}", entry.name), true, IconName::Link),
            EntryKind::File | EntryKind::Other => (entry.name.clone(), false, IconName::File),
        };
        let size = if entry.kind == EntryKind::File { files::human_size(entry.size) } else { String::new() };
        let (open_serial, open_path) = (serial.to_string(), path.clone());
        let is_dir = entry.kind == EntryKind::Dir;
        let actions = self.render_file_actions(serial, ix, path.clone(), is_dir, cx);
        let weak_ctx = cx.entity().downgrade();
        let (ctx_serial, ctx_path) = (serial.to_string(), path);
        h_flex()
            .id(ElementId::Name(format!("file-{ix}").into()))
            .w_full()
            .gap_3()
            .px_2()
            .py_1()
            .items_center()
            .rounded(px(6.0))
            .hover(move |s| s.bg(alpha(p.text, 0.06)))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(Icon::new(row_icon).xsmall().text_color(if is_dir { p.accent } else { p.text_dim }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .when(folder, |el| el.text_color(p.accent))
                            .child(name),
                    ),
            )
            .child(div().w(px(80.0)).flex_none().text_right().text_xs().text_color(p.text_dim).child(size))
            .child(div().w(px(120.0)).flex_none().text_xs().text_color(p.text_dim).child(entry.modified.clone()))
            .child(actions)
            .when(folder, |el| {
                el.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_phone_folder(&open_serial, open_path.clone(), window, cx)
                }))
            })
            .context_menu(move |menu, _, _| {
                let w_open = weak_ctx.clone();
                let w_save = weak_ctx.clone();
                let w_ren = weak_ctx.clone();
                let w_del = weak_ctx.clone();
                let (s1, s2, s3, s4) = (ctx_serial.clone(), ctx_serial.clone(), ctx_serial.clone(), ctx_serial.clone());
                let (p1, p2, p3, p4) = (ctx_path.clone(), ctx_path.clone(), ctx_path.clone(), ctx_path.clone());
                menu.min_w(px(180.0))
                    .check_side(Side::Right)
                    .when(folder, |m| {
                        m.item(PopupMenuItem::new("Open").icon(IconName::FolderOpen).on_click(move |_, window, cx| {
                            let _ = w_open.update(cx, |app, cx| app.open_phone_folder(&s1, p1.clone(), window, cx));
                        }))
                    })
                    .when(!is_dir, |m| {
                        m.item(PopupMenuItem::new("Save to PC").icon(IconName::Download).on_click(
                            move |_, window, cx| {
                                let _ = w_save.update(cx, |app, cx| app.save_to_pc(s2.clone(), p2.clone(), window, cx));
                            },
                        ))
                    })
                    .item(PopupMenuItem::new("Rename").icon(IconName::Pencil).on_click(move |_, window, cx| {
                        let _ = w_ren.update(cx, |app, cx| {
                            app.open_modal(Modal::RenamePhoneFile { serial: s3.clone(), path: p3.clone() }, window, cx);
                        });
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Delete").icon(IconName::Trash).danger().on_click(move |_, window, cx| {
                        let _ = w_del
                            .update(cx, |app, cx| app.delete_phone_file(s4.clone(), p4.clone(), is_dir, window, cx));
                    }))
            })
    }

    /// Save / Rename / Delete for one row. Folder rows open on click, so each button stops the click.
    fn render_file_actions(
        &self,
        serial: &str,
        ix: usize,
        path: String,
        is_dir: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let button = |id: &str, icon: IconName, tip: &'static str| {
            Button::new(ElementId::Name(format!("file-{id}-{ix}").into())).xsmall().ghost().icon(icon).tooltip(tip)
        };
        let (save_serial, rename_serial, delete_serial) = (serial.to_string(), serial.to_string(), serial.to_string());
        let (save_path, rename_path) = (path.clone(), path.clone());
        h_flex()
            .w(px(230.0))
            .flex_none()
            .gap_1()
            .justify_end()
            .when(!is_dir, |el| {
                el.child(button("save", IconName::Download, "Save to PC").on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.save_to_pc(save_serial.clone(), save_path.clone(), window, cx)
                    },
                )))
            })
            .child(button("rename", IconName::Pencil, "Rename").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let modal = Modal::RenamePhoneFile { serial: rename_serial.clone(), path: rename_path.clone() };
                    this.open_modal(modal, window, cx)
                },
            )))
            .child(button("delete", IconName::Trash, "Delete").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.delete_phone_file(delete_serial.clone(), path.clone(), is_dir, window, cx)
                },
            )))
    }
}
