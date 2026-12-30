//! Desktop mode ("DeX"): each Android app in its own scrcpy window, on its
//! own virtual display (`--new-display=WxH/dpi --start-app=+<package>`).
//!
//! Lessons from other scrcpy front ends:
//!   * Android-Dex #153: Samsung One UI throws a SecurityException for
//!     `--display-ime-policy=local` on non-rooted devices, so it is omitted there.
//!   * Android-Dex #132: hardware encoders reject sizes above 4096 px and odd
//!     sizes, so the virtual display is clamped to 3840x2160 and made even.
//!   * scrcpy `cli.c`: `--window-width/--window-height` are refused together
//!     with `--flex-display`, so they are left out when flex is on.
//!   * Only the first window of a device captures audio; the rest pass
//!     `--no-audio` (Android allows one AudioRecord capture at a time).

use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::scrcpy::resolve_binary;
use crate::state::DexSession;
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use std::process::Stdio;
use std::time::Duration;

/// A named window size for a virtual display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormFactor {
    pub id: &'static str,
    pub name: &'static str,
    pub badge: &'static str,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

pub const FORM_FACTORS: [FormFactor; 5] = [
    FormFactor {
        id: "desktop",
        name: "Desktop window (1280×800)",
        badge: "1280×800",
        width: 1280,
        height: 800,
        dpi: 200,
    },
    FormFactor { id: "hd", name: "Full HD window (1920×1080)", badge: "1080p", width: 1920, height: 1080, dpi: 240 },
    FormFactor {
        id: "phone",
        name: "Phone portrait (540×1140)",
        badge: "Portrait",
        width: 540,
        height: 1140,
        dpi: 240,
    },
    FormFactor { id: "tablet", name: "Tablet 4:3 (1024×768)", badge: "Tablet", width: 1024, height: 768, dpi: 200 },
    FormFactor {
        id: "ultrawide",
        name: "UltraWide 21:9 (2560×1080)",
        badge: "21:9",
        width: 2560,
        height: 1080,
        dpi: 240,
    },
];

/// The form factor with `id`, else the desktop one.
pub fn form_factor(id: &str) -> FormFactor {
    FORM_FACTORS.iter().copied().find(|f| f.id == id).unwrap_or(FORM_FACTORS[0])
}

/// Everything needed to open one app window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DexLaunch {
    pub serial: String,
    pub package: String,
    pub app_name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: Option<u32>,
    /// `h264` | `h265` | `av1`
    pub codec: Option<String>,
    pub max_fps: Option<u32>,
    /// Bits per second; scrcpy's own default (8 Mbps) when `None`.
    pub video_bit_rate: Option<u32>,
    /// scrcpy 5 hardware decoding: `auto` | `disabled` | `d3d11va` | `videotoolbox` | `vaapi`.
    pub hwdec: Option<String>,
    pub no_decorations: bool,
    pub turn_screen_off: bool,
    pub window_x: Option<i32>,
    pub window_y: Option<i32>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub flex_display: bool,
    pub keep_active: bool,
    pub always_on_top: bool,
    /// Force-stop the package (`+pkg`) before starting it. Default true.
    pub force_stop: bool,
    pub no_vd_destroy_content: bool,
    pub no_audio: bool,
    pub fullscreen: bool,
    /// Optional output path for per-window recording (`--record=<path>`).
    #[serde(default)]
    pub record_file: Option<String>,
}

impl Default for DexLaunch {
    fn default() -> Self {
        let ff = FORM_FACTORS[0];
        Self {
            serial: String::new(),
            package: String::new(),
            app_name: String::new(),
            width: ff.width,
            height: ff.height,
            dpi: Some(ff.dpi),
            codec: None,
            max_fps: None,
            video_bit_rate: None,
            hwdec: None,
            no_decorations: false,
            turn_screen_off: false,
            window_x: None,
            window_y: None,
            window_width: None,
            window_height: None,
            flex_display: true,
            keep_active: true,
            always_on_top: false,
            force_stop: true,
            no_vd_destroy_content: false,
            no_audio: false,
            fullscreen: false,
            record_file: None,
        }
    }
}

/// One open app window, as listed to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DexWindow {
    pub id: String,
    pub serial: String,
    pub package: String,
    pub app_name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub hwdec: String,
    pub pid: Option<u32>,
    pub started_at: i64,
}

/// Clamp to what hardware encoders accept: 320..=3840 x 320..=2160, even.
pub fn sanitize_dimensions(width: u32, height: u32) -> (u32, u32) {
    let w = width.clamp(320, 3840) & !1;
    let h = height.clamp(320, 2160) & !1;
    (w.max(320), h.max(320))
}

/// A density that keeps text readable at the given width.
pub fn auto_dpi(width: u32, explicit_dpi: Option<u32>) -> u32 {
    explicit_dpi.filter(|d| *d > 0).unwrap_or(match width {
        3840.. => 320,
        2560.. => 280,
        1920.. => 240,
        1280.. => 200,
        _ => 160,
    })
}

/// Where the `index`-th window of a device goes: a grid of `columns`,
/// scaled so no tile is larger than 560 px. With flex display only the
/// position is returned (scrcpy refuses a window size with `--flex-display`).
pub fn placement(index: usize, width: u32, height: u32, columns: usize, flex: bool) -> (i32, i32, Option<(u32, u32)>) {
    let columns = columns.max(1);
    let scale = (560.0 / width.max(height).max(1) as f32).min(1.0);
    let tile_w = (width as f32 * scale).round() as i32;
    let tile_h = (height as f32 * scale).round() as i32;
    let col = (index % columns) as i32;
    let row = (index / columns) as i32;
    let x = 48 + col * (tile_w + 20);
    let y = 48 + row * (tile_h + 20);
    let size = (!flex).then_some((tile_w as u32, tile_h as u32));
    (x, y, size)
}

/// The scrcpy argv for one app window.
pub fn build_args(p: &DexLaunch, mute_secondary_audio: bool, is_samsung_oneui: bool) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    if !p.serial.is_empty() {
        a.push("-s".into());
        a.push(p.serial.clone());
    }

    let (w, h) = sanitize_dimensions(p.width, p.height);
    let dpi = auto_dpi(w, p.dpi);
    a.push(format!("--new-display={w}x{h}/{dpi}"));

    if p.no_decorations {
        a.push("--no-vd-system-decorations".into());
    }
    if p.no_vd_destroy_content {
        a.push("--no-vd-destroy-content".into());
    }
    if !is_samsung_oneui {
        a.push("--display-ime-policy=local".into());
    }

    let pkg = p.package.trim_start_matches('+');
    if p.force_stop {
        a.push(format!("--start-app=+{pkg}"));
    } else {
        a.push(format!("--start-app={pkg}"));
    }

    let hwdec = p.hwdec.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("auto");
    a.push(format!("--hwdec={hwdec}"));

    if let Some(c) = p.codec.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        a.push(format!("--video-codec={c}"));
    }
    if let Some(f) = p.max_fps.filter(|f| *f > 0) {
        a.push(format!("--max-fps={f}"));
    }
    if let Some(b) = p.video_bit_rate.filter(|b| *b > 0) {
        a.push(format!("--video-bit-rate={b}"));
    }
    if p.flex_display {
        a.push("--flex-display".into());
    }
    if p.keep_active {
        a.push("--keep-active".into());
    }
    if p.always_on_top {
        a.push("--always-on-top".into());
    }
    if p.fullscreen {
        a.push("--fullscreen".into());
    }
    if p.turn_screen_off {
        a.push("--turn-screen-off".into());
    }
    if p.no_audio || mute_secondary_audio {
        a.push("--no-audio".into());
    }
    if let Some(rec) = p.record_file.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        a.push(format!("--record={rec}"));
    }

    a.push("--keyboard=uhid".into());
    a.push("--video-buffer=20".into());
    let title = if p.app_name.is_empty() { pkg } else { p.app_name.as_str() };
    a.push(format!("--window-title={title} · DeX"));

    if let Some(x) = p.window_x {
        a.push(format!("--window-x={x}"));
    }
    if let Some(y) = p.window_y {
        a.push(format!("--window-y={y}"));
    }
    if !p.flex_display {
        if let Some(win_w) = p.window_width {
            a.push(format!("--window-width={win_w}"));
        }
        if let Some(win_h) = p.window_height {
            a.push(format!("--window-height={win_h}"));
        }
    }
    a
}

/// Whether `serial` runs Samsung One UI (`ro.build.version.oneui`), cached per device.
pub async fn is_samsung_oneui(core: &Core, serial: &str) -> bool {
    if serial.is_empty() {
        return false;
    }
    if let Some(&cached) = core.state().oneui_cache.lock().ok().and_then(|c| c.get(serial).copied()).as_ref() {
        return cached;
    }
    let Some(adb) = resolve_binary("adb", None) else { return false };
    let Ok(output) = tokio_command(&adb.display().to_string())
        .args(["-s", serial, "shell", "getprop", "ro.build.version.oneui"])
        .output()
        .await
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let is_oneui = !String::from_utf8_lossy(&output.stdout).trim().is_empty();
    if let Ok(mut cache) = core.state().oneui_cache.lock() {
        cache.insert(serial.to_string(), is_oneui);
    }
    is_oneui
}

/// Watch a window until it closes, so the taskbar updates at once when the
/// user closes it with MOD+q or the OS close button.
fn spawn_exit_watcher(core: Core, id: String) {
    let watcher_core = core.clone();
    core.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let exited = {
                let Ok(mut map) = watcher_core.state().dex.lock() else { return };
                match map.get_mut(&id) {
                    Some(s) => match s.child.try_wait() {
                        Ok(None) => false,
                        Ok(Some(_)) | Err(_) => {
                            map.remove(&id);
                            true
                        }
                    },
                    None => return,
                }
            };
            if exited {
                watcher_core.emit(CoreEvent::DexChanged);
                return;
            }
        }
    });
}

/// Open one app window. Returns its id. Must run on the core runtime.
pub async fn launch_app(core: &Core, params: DexLaunch) -> Result<String> {
    let bin = resolve_binary("scrcpy", None).ok_or(Error::BinaryNotFound)?;
    let id = core.state().new_id();
    let is_oneui = is_samsung_oneui(core, &params.serial).await;

    // A second window on the same device must not fight for the audio capture.
    let has_audio_session = {
        let has_mirror = core.state().sessions.lock().map(|m| m.contains_key(&params.serial)).unwrap_or(false);
        let has_dex = core
            .state()
            .dex
            .lock()
            .map(|mut map| {
                map.retain(|_, s| matches!(s.child.try_wait(), Ok(None)));
                map.values().any(|s| s.serial == params.serial)
            })
            .unwrap_or(false);
        let has_mic = core
            .state()
            .mic
            .lock()
            .map(|m| m.pid.is_some() && m.serial.as_deref() == Some(params.serial.as_str()))
            .unwrap_or(false);
        has_mirror || has_dex || has_mic
    };

    let (w, h) = sanitize_dimensions(params.width, params.height);
    let dpi = auto_dpi(w, params.dpi);
    let hwdec = params.hwdec.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "auto".into());

    let args = build_args(&params, has_audio_session, is_oneui);
    tracing::info!(id, ?args, "opening DeX window");

    let mut child = crate::process::scrcpy_command(&bin.display().to_string())
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    crate::session::tie_child(&child);
    let pid = child.id();

    if let Some(out) = child.stdout.take() {
        crate::session::stream_lines(core.clone(), id.clone(), out);
    }
    if let Some(err) = child.stderr.take() {
        crate::session::stream_lines(core.clone(), id.clone(), err);
    }

    core.state().dex.lock().map_err(|_| Error::other("DeX table is poisoned"))?.insert(
        id.clone(),
        DexSession {
            serial: params.serial,
            package: params.package,
            app_name: params.app_name,
            width: w,
            height: h,
            dpi,
            hwdec,
            pid,
            started_at: chrono::Utc::now().timestamp(),
            child,
        },
    );
    spawn_exit_watcher(core.clone(), id.clone());
    core.emit(CoreEvent::DexChanged);
    Ok(id)
}

/// "Desktop mode": the device's home launcher on a new virtual display.
pub async fn launch_desktop(core: &Core, mut params: DexLaunch) -> Result<String> {
    let launcher = crate::adb::default_launcher(&params.serial)
        .await
        .ok()
        .flatten()
        .ok_or_else(|| Error::other("could not find the device's home launcher"))?;
    params.package = launcher;
    params.app_name = "Desktop".into();
    params.force_stop = true;
    params.no_vd_destroy_content = false;
    params.no_audio = false;
    params.window_x = None;
    params.window_y = None;
    params.window_width = None;
    params.window_height = None;
    launch_app(core, params).await
}

/// Close one window.
pub fn stop(core: &Core, id: &str) {
    let session = core.state().dex.lock().ok().and_then(|mut map| map.remove(id));
    if let Some(mut s) = session {
        let _ = s.child.start_kill();
    }
    core.emit(CoreEvent::DexChanged);
}

/// Close every window of `serial` (or of every device when `None`).
pub fn stop_all(core: &Core, serial: Option<&str>) -> usize {
    let ids: Vec<String> = core
        .state()
        .dex
        .lock()
        .map(|map| {
            map.iter().filter(|(_, s)| serial.is_none_or(|want| s.serial == want)).map(|(id, _)| id.clone()).collect()
        })
        .unwrap_or_default();
    for id in &ids {
        stop(core, id);
    }
    ids.len()
}

/// Open windows, oldest first, pruning any whose scrcpy exited on its own.
pub fn list(core: &Core) -> Vec<DexWindow> {
    let Ok(mut map) = core.state().dex.lock() else { return Vec::new() };
    map.retain(|_, s| matches!(s.child.try_wait(), Ok(None)));
    let mut list: Vec<DexWindow> = map
        .iter()
        .map(|(id, s)| DexWindow {
            id: id.clone(),
            serial: s.serial.clone(),
            package: s.package.clone(),
            app_name: s.app_name.clone(),
            width: s.width,
            height: s.height,
            dpi: s.dpi,
            hwdec: s.hwdec.clone(),
            pid: s.pid,
            started_at: s.started_at,
        })
        .collect();
    list.sort_by_key(|w| (w.started_at, w.id.strip_prefix("dex-").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0)));
    list
}

fn pid_of(core: &Core, id: &str) -> Option<u32> {
    core.state().dex.lock().ok().and_then(|map| map.get(id).and_then(|s| s.pid))
}

/// Bring a window to the front. Blocking Win32 calls: run it off the UI thread.
pub fn focus(core: &Core, id: &str) -> bool {
    pid_of(core, id).is_some_and(crate::dex_wm::focus_pid)
}

pub fn minimize(core: &Core, id: &str) -> bool {
    pid_of(core, id).is_some_and(crate::dex_wm::minimize_pid)
}

/// Window layouts for [`arrange`].
pub const LAYOUTS: [(&str, &str); 4] =
    [("grid", "Grid"), ("side-by-side", "Side by side"), ("cascade", "Cascade"), ("minimize-all", "Show desktop")];

/// Arrange every window of `serial`. Returns how many moved.
pub fn arrange(core: &Core, serial: &str, layout: &str) -> usize {
    let pids: Vec<u32> = list(core).into_iter().filter(|w| w.serial == serial).filter_map(|w| w.pid).collect();
    crate::dex_wm::arrange_pids(&pids, layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(flex: bool) -> DexLaunch {
        DexLaunch {
            serial: "R58M123456".into(),
            package: "org.mozilla.firefox".into(),
            app_name: "Firefox".into(),
            width: 1280,
            height: 720,
            dpi: Some(200),
            codec: Some("h264".into()),
            max_fps: Some(60),
            no_decorations: true,
            window_x: Some(40),
            window_y: Some(40),
            window_width: Some(640),
            window_height: Some(360),
            flex_display: flex,
            ..DexLaunch::default()
        }
    }

    #[test]
    fn flex_display_omits_window_width_and_height() {
        let args = build_args(&sample(true), false, false);
        assert!(args.iter().any(|a| a == "--flex-display"));
        assert!(args.iter().any(|a| a == "--window-x=40"));
        assert!(!args.iter().any(|a| a.starts_with("--window-width=")));
        assert!(!args.iter().any(|a| a.starts_with("--window-height=")));
        assert!(args.iter().any(|a| a == "--hwdec=auto"));
        assert!(args.iter().any(|a| a == "--display-ime-policy=local"));
        assert!(args.iter().any(|a| a == "--start-app=+org.mozilla.firefox"));
        assert!(!args.iter().any(|a| a.starts_with("--video-bit-rate=")));
        let fast = DexLaunch { video_bit_rate: Some(3_000_000), ..sample(true) };
        assert!(build_args(&fast, false, false).iter().any(|a| a == "--video-bit-rate=3000000"));
        let rec = DexLaunch { record_file: Some("C:/Videos/app.mp4".into()), ..sample(true) };
        assert!(build_args(&rec, false, false).iter().any(|a| a == "--record=C:/Videos/app.mp4"));
    }

    #[test]
    fn fixed_windows_keep_their_size() {
        let args = build_args(&sample(false), false, false);
        assert!(!args.iter().any(|a| a == "--flex-display"));
        assert!(args.iter().any(|a| a == "--window-width=640"));
        assert!(args.iter().any(|a| a == "--window-height=360"));
    }

    #[test]
    fn samsung_skips_ime_policy_and_large_sizes_are_clamped_even() {
        let mut p = sample(true);
        p.width = 5120;
        p.height = 2881;
        let args = build_args(&p, true, true);
        assert!(args.iter().any(|a| a == "--new-display=3840x2160/200"));
        assert!(!args.iter().any(|a| a.starts_with("--display-ime-policy=")));
        assert!(args.iter().any(|a| a == "--no-audio"));
    }

    #[test]
    fn auto_dpi_follows_width() {
        assert_eq!(auto_dpi(3840, None), 320);
        assert_eq!(auto_dpi(1920, None), 240);
        assert_eq!(auto_dpi(800, None), 160);
        assert_eq!(auto_dpi(800, Some(300)), 300);
    }

    #[test]
    fn placement_tiles_a_grid_and_drops_the_size_with_flex() {
        let (x0, y0, size) = placement(0, 1280, 800, 3, false);
        assert_eq!((x0, y0), (48, 48));
        assert_eq!(size, Some((560, 350)));
        let (x3, y3, flex_size) = placement(3, 1280, 800, 3, true);
        assert_eq!((x3, y3), (48, 48 + 350 + 20));
        assert_eq!(flex_size, None);
    }
}
