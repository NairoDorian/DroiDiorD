//! Parsers for `scrcpy --list-*` command output.
//!
//! ## Provenance
//! Ported faithfully from **escrcpy** (Apache-2.0 — code reuse OK), file
//! `repos/escrcpy/desktop/electron/middleware/scrcpy/helper.js`:
//!   * `parseScrcpyCodecList` → [`parse_codec_list`]
//!   * `parseDisplayIds`      → [`parse_display_ids`]
//!   * `parseScrcpyAppList`   → [`parse_app_list`]
//!
//! Why DroiDiorD needs these: before launching a session we run `scrcpy
//! --list-encoders` / `--list-displays` / `--list-apps` against the selected
//! device and parse stdout to populate the UI dropdowns with **only what the
//! device actually supports** (the escrcpy approach — far better UX than a fixed
//! list that may not match the hardware). See `docs/architecture/05-PROVENANCE.md`
//! §"Codec / display / camera detection".
//!
//! These functions are pure (string in → data out), so they are fully unit-
//! tested below against representative scrcpy v2/v3 output without a device.

use serde::{Deserialize, Serialize};

/// One `--video-codec=X --video-encoder=Y` (or audio) pair from `--list-encoders`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    /// "video" | "audio"
    pub kind: String,
    pub codec: String,
    pub encoder: String,
}

/// Result of parsing `scrcpy --list-encoders`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodecList {
    pub video: Vec<EncoderInfo>,
    pub audio: Vec<EncoderInfo>,
}

/// One installed app from `scrcpy --list-apps`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub package_name: String,
    /// `true` for system apps (the ` * ` prefix), `false` for user apps (` - `).
    pub system: bool,
}

/// Collect the `--key=value` pairs on a single line into a small lookup.
/// scrcpy prints e.g. `    --video-codec=h264 --video-encoder=c2.android.avc.encoder`.
/// Encoder names contain dots/dashes (`OMX.qcom.video.encoder.avc`) but never
/// spaces, so whitespace tokenization is safe.
fn kv_pairs(line: &str) -> Vec<(String, String)> {
    line.split_whitespace()
        .filter_map(|tok| tok.strip_prefix("--"))
        .filter_map(|rest| rest.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect()
}

/// Parse `scrcpy --list-encoders` output into video + audio encoder lists.
/// Mirrors escrcpy's `parseScrcpyCodecList`.
pub fn parse_codec_list(raw: &str) -> CodecList {
    let mut out = CodecList::default();

    for line in raw.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("--") {
            continue;
        }
        let pairs = kv_pairs(trimmed);
        let get = |k: &str| pairs.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());

        if let (Some(codec), Some(encoder)) = (get("video-codec"), get("video-encoder")) {
            out.video.push(EncoderInfo { kind: "video".into(), codec, encoder });
            continue;
        }
        if let (Some(codec), Some(encoder)) = (get("audio-codec"), get("audio-encoder")) {
            out.audio.push(EncoderInfo { kind: "audio".into(), codec, encoder });
        }
    }

    out
}

/// Parse `scrcpy --list-displays` output into a sorted, de-duplicated list of
/// display IDs. Mirrors escrcpy's `parseDisplayIds` (regex `/--display-id=(\d+)/`).
pub fn parse_display_ids(raw: &str) -> Vec<u32> {
    let mut ids: Vec<u32> = raw
        .split_whitespace()
        .filter_map(|tok| tok.strip_prefix("--display-id="))
        // tolerate a trailing non-digit (e.g. punctuation) just in case
        .filter_map(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u32>().ok()
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// One camera from `scrcpy --list-cameras`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraInfo {
    pub id: String,
    /// "front" | "back" | "external" | ""
    pub facing: String,
    /// Sensor size, e.g. "4000x3000" (may be empty).
    pub size: String,
    /// Advertised frame rates, e.g. [15, 30].
    pub fps: Vec<u32>,
}

/// Parse `scrcpy --list-cameras` output. Lines look like:
/// `    --camera-id=0    (back, 4000x3000, fps=[15, 30])`
/// `    --camera-id=1    (front, 3264x2448, fps=[15, 30])`
pub fn parse_camera_list(raw: &str) -> Vec<CameraInfo> {
    let mut cams = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("--camera-id=") else {
            continue;
        };
        let (id, tail) = match rest.split_once(char::is_whitespace) {
            Some((id, tail)) => (id.trim(), tail.trim()),
            None => (rest.trim(), ""),
        };
        if id.is_empty() {
            continue;
        }
        // Strip the surrounding parentheses, then split on commas outside `[...]`.
        let inner = tail.trim_start_matches('(').trim_end_matches(')');
        let mut facing = String::new();
        let mut size = String::new();
        let mut fps = Vec::new();
        let mut depth = 0i32;
        let mut part = String::new();
        let mut parts: Vec<String> = Vec::new();
        for ch in inner.chars() {
            match ch {
                '[' => {
                    depth += 1;
                    part.push(ch);
                }
                ']' => {
                    depth -= 1;
                    part.push(ch);
                }
                ',' if depth == 0 => parts.push(std::mem::take(&mut part)),
                _ => part.push(ch),
            }
        }
        if !part.trim().is_empty() {
            parts.push(part);
        }
        for p in parts {
            let p = p.trim();
            if let Some(list) = p.strip_prefix("fps=") {
                fps = list
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .filter_map(|n| n.trim().parse::<u32>().ok())
                    .collect();
            } else if p.contains('x') && p.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                size = p.to_string();
            } else if matches!(p, "front" | "back" | "external") {
                facing = p.to_string();
            }
        }
        cams.push(CameraInfo { id: id.to_string(), facing, size, fps });
    }
    cams
}

/// Parse `scrcpy --list-apps` output. Lines look like:
/// ` * Settings              com.android.settings`   (system, `*`)
/// ` - WhatsApp              com.whatsapp`            (user,   `-`)
/// Mirrors escrcpy's `parseScrcpyAppList` (split on the LAST space — app display
/// names may contain spaces, package names never do).
pub fn parse_app_list(raw: &str) -> Vec<AppInfo> {
    let mut apps = Vec::new();

    for line in raw.lines() {
        let (system, rest) = if let Some(r) = line.strip_prefix(" * ") {
            (true, r)
        } else if let Some(r) = line.strip_prefix(" - ") {
            (false, r)
        } else {
            continue;
        };

        let content = rest.trim();
        if content.is_empty() {
            continue;
        }
        match content.rsplit_once(char::is_whitespace) {
            Some((name, package)) => {
                apps.push(AppInfo { name: name.trim().to_string(), package_name: package.trim().to_string(), system })
            }
            // No space → treat the whole token as the package name.
            None => apps.push(AppInfo { name: content.to_string(), package_name: content.to_string(), system }),
        }
    }

    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENCODERS: &str = "\
[server] INFO: List of video encoders:
    --video-codec=h264 --video-encoder=c2.android.avc.encoder
    --video-codec=h264 --video-encoder=OMX.google.h264.encoder
    --video-codec=h265 --video-encoder=c2.android.hevc.encoder
    --video-codec=av1 --video-encoder=c2.android.av1.encoder
[server] INFO: List of audio encoders:
    --audio-codec=opus --audio-encoder=c2.android.opus.encoder
    --audio-codec=aac --audio-encoder=c2.android.aac.encoder
    --audio-codec=flac --audio-encoder=c2.android.flac.encoder";

    const DISPLAYS: &str = "\
[server] INFO: List of displays:
    --display-id=0    (1080x2340)
    --display-id=2    (1920x1080)
    --display-id=0    (duplicate on purpose)";

    const APPS: &str = "\
[server] INFO: List of apps:
 * Settings              com.android.settings
 - WhatsApp              com.whatsapp
 - Google Chrome         com.android.chrome";

    #[test]
    fn parses_encoders() {
        let list = parse_codec_list(ENCODERS);
        assert_eq!(list.video.len(), 4);
        assert_eq!(list.audio.len(), 3);
        assert_eq!(list.video[0].codec, "h264");
        assert_eq!(list.video[0].encoder, "c2.android.avc.encoder");
        assert_eq!(list.audio[1].codec, "aac");
        // av1 present
        assert!(list.video.iter().any(|e| e.codec == "av1"));
    }

    #[test]
    fn parses_display_ids_sorted_unique() {
        assert_eq!(parse_display_ids(DISPLAYS), vec![0, 2]);
    }

    #[test]
    fn parses_apps_with_spaces_in_name() {
        let apps = parse_app_list(APPS);
        assert_eq!(apps.len(), 3);
        assert!(apps[0].system);
        assert_eq!(apps[0].package_name, "com.android.settings");
        assert!(!apps[2].system);
        assert_eq!(apps[2].name, "Google Chrome");
        assert_eq!(apps[2].package_name, "com.android.chrome");
    }

    const CAMERAS: &str = "\
[server] INFO: List of cameras:
    --camera-id=0    (back, 4000x3000, fps=[15, 30])
    --camera-id=1    (front, 3264x2448, fps=[15, 30, 60])
    --camera-id=2    (external)";

    #[test]
    fn parses_cameras() {
        let cams = parse_camera_list(CAMERAS);
        assert_eq!(cams.len(), 3);
        assert_eq!(cams[0].id, "0");
        assert_eq!(cams[0].facing, "back");
        assert_eq!(cams[0].size, "4000x3000");
        assert_eq!(cams[0].fps, vec![15, 30]);
        assert_eq!(cams[1].fps, vec![15, 30, 60]);
        assert_eq!(cams[2].facing, "external");
        assert!(cams[2].size.is_empty());
        assert!(cams[2].fps.is_empty());
    }

    #[test]
    fn ignores_noise_lines() {
        assert_eq!(parse_codec_list("nothing here\n[server] hi"), CodecList::default());
        assert!(parse_display_ids("no ids here").is_empty());
        assert!(parse_app_list("no apps here").is_empty());
        assert!(parse_camera_list("no cameras").is_empty());
    }
}
