//! The update flow in the UI: check the lane, download and verify in the
//! background, then "Restart to update" hands over to the helper.

use crate::app::DroidApp;
use droidiord_core::paths;
use droidiord_update::apply::{self, ApplyPlan, Outcome};
use droidiord_update::stage::{self, Staged};
use droidiord_update::{DEFAULT_REPO, Manifest, Source, UpdateCheck, install};
use gpui_kit::{Context, Window};
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum UpdatePhase {
    NotChecked,
    Checking,
    Failed(String),
    UpToDate,
    /// A local build: shows the lane's newest, never installs it.
    LocalBuild(Manifest),
    Older(Manifest),
    NoBuildForThisComputer,
    Available(Manifest),
    Downloading {
        done: u64,
        total: u64,
    },
    Ready(Staged),
    Installing,
}

enum DownloadMessage {
    Progress(u64, u64),
    Done(Result<Staged, String>),
}

fn updates_dir() -> PathBuf {
    stage::updates_dir(&paths::data_dir())
}

fn outcome_file() -> PathBuf {
    updates_dir().join("last-update.json")
}

/// Startup: report the last update's outcome, pick up a build staged by an
/// earlier session, and check the lane when the user wants that.
pub fn on_start(app: &mut DroidApp, window: &mut Window, cx: &mut Context<DroidApp>) {
    if let Some(outcome) = Outcome::take(&outcome_file()) {
        if outcome.ok {
            app.success(window, cx, outcome.message);
        } else {
            app.error(window, cx, outcome.message);
        }
    }
    let lane = app.lane();
    if let Some(staged) = stage::find_staged(&updates_dir(), lane)
        && !staged.manifest.commit.eq_ignore_ascii_case(&app.build.commit)
        && staged.manifest.time > app.build.time
        && !app.build.is_local_build()
    {
        app.update = UpdatePhase::Ready(staged);
        return;
    }
    // A local build never updates itself; checking at start would only show noise.
    if app.update_settings.check_on_start && !app.build.is_local_build() {
        let task = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update_in(cx, |app, window, cx| app.check_updates(window, cx));
        });
        app._tasks.push(task);
    }
}

impl DroidApp {
    /// The lane this install follows.
    pub fn lane(&self) -> &'static str {
        droidiord_update::effective_lane(self.update_settings.lane.as_deref(), &self.build.lane)
    }

    pub fn set_lane(&mut self, lane: String) {
        self.update_settings.lane = Some(lane);
        let _ = self.store.set_setting("updates", &self.update_settings);
        self.update = UpdatePhase::NotChecked;
    }

    pub fn save_update_settings(&mut self) {
        let _ = self.store.set_setting("updates", &self.update_settings);
    }

    pub fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.update, UpdatePhase::Checking | UpdatePhase::Downloading { .. } | UpdatePhase::Installing) {
            return;
        }
        self.update = UpdatePhase::Checking;
        let lane = self.lane();
        let source = Source::from_env(DEFAULT_REPO);
        self.run(
            window,
            cx,
            async move { droidiord_update::fetch_manifest(&source, lane).await },
            |app, result, window, cx| {
                app.update = match result {
                    Err(e) => UpdatePhase::Failed(e.to_string()),
                    Ok(manifest) => match droidiord_update::compare(&app.build, &manifest) {
                        UpdateCheck::UpToDate => UpdatePhase::UpToDate,
                        UpdateCheck::LocalBuild => UpdatePhase::LocalBuild(manifest),
                        UpdateCheck::Older => UpdatePhase::Older(manifest),
                        UpdateCheck::NoAssetForTarget => UpdatePhase::NoBuildForThisComputer,
                        UpdateCheck::Newer => {
                            if app.update_settings.download_in_background {
                                app.download_update(manifest, window, cx);
                                return;
                            }
                            UpdatePhase::Available(manifest)
                        }
                    },
                };
            },
        );
    }

    pub fn download_update(&mut self, manifest: Manifest, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.build.target.clone();
        let Some(asset) = manifest.asset_for(&target).cloned() else {
            self.update = UpdatePhase::NoBuildForThisComputer;
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DownloadMessage>();
        let source = Source::from_env(DEFAULT_REPO);
        let updates = updates_dir();
        let total = asset.size;
        let worker = manifest.clone();
        self.core.spawn(async move {
            let progress = tx.clone();
            let staged = match stage::download(&source, &worker, &asset, move |done, total| {
                let _ = progress.send(DownloadMessage::Progress(done, total));
            })
            .await
            {
                Ok((bytes, signature)) => tokio::task::spawn_blocking(move || {
                    stage::stage(&bytes, signature.as_deref(), &worker, &target, &updates)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string())),
                Err(e) => Err(e.to_string()),
            };
            let _ = tx.send(DownloadMessage::Done(staged));
        });
        self.update = UpdatePhase::Downloading { done: 0, total };
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(message) = rx.recv().await {
                let last = matches!(message, DownloadMessage::Done(_));
                let alive = this.update_in(cx, |app, window, cx| {
                    match message {
                        DownloadMessage::Progress(done, total) => app.update = UpdatePhase::Downloading { done, total },
                        DownloadMessage::Done(Ok(staged)) => {
                            app.info(
                                window,
                                cx,
                                format!("{} {} is ready: restart to update.", brand::NAME, staged.manifest.version),
                            );
                            app.update = UpdatePhase::Ready(staged);
                        }
                        DownloadMessage::Done(Err(e)) => app.update = UpdatePhase::Failed(e),
                    }
                    cx.notify();
                });
                if last || alive.is_err() {
                    break;
                }
            }
        });
        self._tasks.push(task);
    }

    /// Hand over to the helper and quit.
    pub fn restart_to_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let UpdatePhase::Ready(staged) = &self.update else { return };
        let install = match std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
            Some(dir) => dir,
            None => return,
        };
        let plan = ApplyPlan {
            staged: staged.dir.clone(),
            install,
            wait_pid: Some(std::process::id()),
            outcome: outcome_file(),
            relaunch_args: Vec::new(),
        };
        match apply::launch_helper(&updates_dir(), &plan) {
            Ok(()) => {
                self.update = UpdatePhase::Installing;
                cx.quit();
            }
            Err(e) => self.error(window, cx, format!("Could not start the updater: {e}")),
        }
    }

    pub fn install_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = install::default_install_dir();
        let result = std::env::current_exe()
            .map_err(droidiord_update::Error::from)
            .and_then(|exe| install::install_from(&exe, &target, &self.build));
        match result {
            Ok(installed) => {
                self.confirm(
                    window,
                    cx,
                    format!("{} is installed for this user.", brand::NAME),
                    format!("{}\nStart the installed copy now? This window closes.", installed.display()),
                    "Start it",
                    move |_, _, cx| {
                        let _ = droidiord_update::platform::spawn_detached(&installed, &[]);
                        cx.quit();
                    },
                );
            }
            Err(e) => self.error(window, cx, format!("Install failed: {e}")),
        }
    }

    pub fn is_installed_copy(&self) -> bool {
        std::env::current_exe().map(|e| install::is_installed(&e)).unwrap_or(false)
    }
}
