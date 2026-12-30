//! Local stdio MCP (Model Context Protocol) server for AI agent automation.
//!
//! Zero extra crates: pure JSON-RPC 2.0 over newline-delimited stdin/stdout.
//! Never write logs to stdout — stdout carries strictly JSON-RPC frames.
//! Supports `--readonly` mode, semantic `uiautomator` UI tree parsing with
//! password/OTP/card redaction, and payment/banking foreground safety guards.

use crate::error::{Error, Result};
use crate::quick::{Toggle, VolumeStream};
use crate::{adb, apps, device, files, logcat, media, notifications, quick, system, tasks};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};

pub const PROTOCOL_VERSION: &str = "2024-11-05";
const MAX_UI_NODES: usize = 150;

const READONLY_TOOLS: &[&str] = &[
    "list_devices",
    "doctor",
    "get_telemetry",
    "get_perf",
    "list_apps",
    "list_users",
    "list_files",
    "read_notifications",
    "get_quick_settings",
    "get_now_playing",
    "read_logcat",
    "screenshot",
    "read_ui_tree",
    "list_macros",
    "get_mic_status",
];

const SENSITIVE_KEYWORDS: &[&str] = &[
    "wallet",
    "paypal",
    "venmo",
    "cashapp",
    "square.cash",
    "bank",
    "chase",
    "wellsfargo",
    "bofa",
    "citibank",
    "revolut",
    "wise",
    "stripe",
    "phonepe",
    "paytm",
    "gpay",
    "paisa",
    "authenticator",
    "authy",
    "1password",
    "bitwarden",
    "keepass",
    "dashlane",
    "keyguard",
    "bouncer",
    "biometric",
    ".pay",
];

const OTP_KEYWORDS: &[&str] =
    &["otp", "verification", "verify", "passcode", "one-time", "onetime", "2fa", "mfa", "pin"];

#[derive(Debug, Clone, Copy, Default)]
pub struct McpConfig {
    pub readonly: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNode {
    pub id: String,
    pub class: String,
    pub text: String,
    pub desc: String,
    pub package: String,
    pub clickable: bool,
    pub enabled: bool,
    pub focused: bool,
    pub password: bool,
    /// Normalized `[x1, y1, x2, y2]` in `0.0..=1.0`.
    pub bounds: [f32; 4],
    /// Normalized tap center.
    pub cx: f32,
    pub cy: f32,
}

/// RFC 4648 base64 encoder with `=` padding (no external crate needed).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3f) as usize] as char } else { '=' });
    }
    out
}

/// True when `pkg` matches a payment, banking, wallet, password-manager, or lockscreen app.
pub fn is_sensitive_package(pkg: &str) -> bool {
    let lower = pkg.to_ascii_lowercase();
    if SENSITIVE_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return true;
    }
    // Check standalone segment `pay` (e.g. `com.google.android.apps.nbu.paisa.user` or `com.samsung.pay`).
    lower.split('.').any(|seg| seg == "pay" || seg == "payments" || seg == "upi")
}

/// Scrubs card-number-like sequences (13–19 digits) and OTP codes near security keywords.
pub fn redact_sensitive_text(text: &str) -> String {
    let cards_scrubbed = scrub_card_numbers(text);
    scrub_otp_codes(&cards_scrubbed)
}

fn scrub_card_numbers(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut j = i;
            let mut digits = 0usize;
            while j < bytes.len() {
                if bytes[j].is_ascii_digit() {
                    digits += 1;
                    j += 1;
                } else if (bytes[j] == b' ' || bytes[j] == b'-') && j + 1 < bytes.len() && bytes[j + 1].is_ascii_digit()
                {
                    j += 1;
                } else {
                    break;
                }
            }
            if (13..=19).contains(&digits) {
                out.push_str("[CARD REDACTED]");
                i = j;
                continue;
            }
            out.push_str(&input[i..j]);
            i = j;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn scrub_otp_codes(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let has_otp_context = OTP_KEYWORDS.iter().any(|kw| lower.contains(kw)) || lower.contains("code");
    if !has_otp_context {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let len = j - i;
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let next_ok = j == bytes.len() || !bytes[j].is_ascii_alphanumeric();
            if prev_ok && next_ok && (4..=8).contains(&len) {
                out.push_str("[OTP REDACTED]");
            } else {
                out.push_str(&input[i..j]);
            }
            i = j;
        } else {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let Some(semi) = rest.find(';') else {
            out.push('&');
            continue;
        };
        let entity = &rest[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            num if num.starts_with("#x") || num.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&num[2..], 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            num if num.starts_with('#') => {
                if let Some(ch) = num[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            other => {
                out.push('&');
                out.push_str(other);
                out.push(';');
            }
        }
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn parse_xml_attrs(tag: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut i = 0usize;
    let bytes = tag.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\n' | b'\r' | b'/' | b'>') {
            i += 1;
        }
        if i == key_start {
            i += 1;
            continue;
        }
        let key = &tag[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || !matches!(bytes[i], b'"' | b'\'') {
            continue;
        }
        let quote = bytes[i];
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = unescape_xml(&tag[val_start..i]);
        map.insert(key.to_string(), val);
        if i < bytes.len() {
            i += 1;
        }
    }
    map
}

fn parse_bounds(raw: &str) -> Option<(i32, i32, i32, i32)> {
    // "[x1,y1][x2,y2]"
    let rest = raw.strip_prefix('[')?;
    let (a, b) = rest.split_once("][")?;
    let b = b.strip_suffix(']')?;
    let (x1, y1) = a.split_once(',')?;
    let (x2, y2) = b.split_once(',')?;
    Some((x1.parse().ok()?, y1.parse().ok()?, x2.parse().ok()?, y2.parse().ok()?))
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (idx, ch) in s.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return Some(idx),
            None => {}
        }
    }
    None
}

/// Parses `uiautomator dump` XML into compact normalized interactive/labelled nodes,
/// masking password fields and redacting card/OTP values.
pub fn parse_ui_tree(xml: &str, screen_w: u32, screen_h: u32) -> Vec<UiNode> {
    let w = screen_w.max(1) as f32;
    let h = screen_h.max(1) as f32;
    let round3 = |v: f32| (v.clamp(0.0, 1.0) * 1000.0).round() / 1000.0;
    let mut nodes = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<node ") {
        rest = &rest[pos + 6..];
        let Some(end) = find_tag_end(rest) else { break };
        let attrs = parse_xml_attrs(&rest[..end]);
        rest = &rest[end + 1..];

        let password = attrs.get("password").is_some_and(|v| v == "true");
        let clickable = attrs.get("clickable").is_some_and(|v| v == "true");
        let enabled = attrs.get("enabled").is_none_or(|v| v != "false");
        let focused = attrs.get("focused").is_some_and(|v| v == "true");
        let raw_text = attrs.get("text").map(String::as_str).unwrap_or("");
        let text = if password && !raw_text.is_empty() { "***".to_string() } else { redact_sensitive_text(raw_text) };
        let desc = redact_sensitive_text(attrs.get("content-desc").map(String::as_str).unwrap_or(""));
        let id = attrs.get("resource-id").cloned().unwrap_or_default();
        if !clickable && !focused && text.is_empty() && desc.is_empty() && id.is_empty() {
            continue;
        }
        let (x1, y1, x2, y2) = attrs.get("bounds").and_then(|b| parse_bounds(b)).unwrap_or((0, 0, 0, 0));
        let bounds = [round3(x1 as f32 / w), round3(y1 as f32 / h), round3(x2 as f32 / w), round3(y2 as f32 / h)];
        let cx = round3((bounds[0] + bounds[2]) * 0.5);
        let cy = round3((bounds[1] + bounds[3]) * 0.5);
        nodes.push(UiNode {
            id,
            class: attrs.get("class").cloned().unwrap_or_default(),
            text,
            desc,
            package: attrs.get("package").cloned().unwrap_or_default(),
            clickable,
            enabled,
            focused,
            password,
            bounds,
            cx,
            cy,
        });
        if nodes.len() >= MAX_UI_NODES {
            break;
        }
    }
    nodes
}

fn tool_def(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
        }
    })
}

fn tool_catalog(readonly: bool) -> Vec<Value> {
    let serial_prop = json!({ "type": "string", "description": "ADB device serial (optional when only 1 online device is connected)." });
    let mut tools = vec![
        tool_def("list_devices", "List connected Android devices and their states.", json!({}), &[]),
        tool_def("doctor", "Run a privacy-redacted environment & adb diagnostics report.", json!({}), &[]),
        tool_def(
            "get_telemetry",
            "Read battery, model, Android version, and screen size.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "get_perf",
            "Sample live CPU %, RAM used/total MB, battery current mA, and optional app jank %.",
            json!({ "serial": serial_prop, "package": { "type": "string" } }),
            &[],
        ),
        tool_def(
            "list_apps",
            "List installed packages (optionally including system apps or targeting a Work Profile user_id).",
            json!({
                "serial": serial_prop,
                "include_system": { "type": "boolean" },
                "user_id": { "type": "integer" }
            }),
            &[],
        ),
        tool_def(
            "list_users",
            "List Android users and Work/Clone profiles on the device.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "list_files",
            "List files inside an Android directory.",
            json!({ "serial": serial_prop, "path": { "type": "string", "default": "/sdcard" } }),
            &[],
        ),
        tool_def(
            "read_notifications",
            "Read active notifications with OTP and card values redacted.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "get_quick_settings",
            "Read Wi-Fi, Bluetooth, DND, brightness, and per-stream volumes.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "get_now_playing",
            "Read active media playback session metadata.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "read_logcat",
            "Read a snapshot of recent adb logcat entries (threadtime).",
            json!({
                "serial": serial_prop,
                "lines": { "type": "integer", "default": 200, "minimum": 1, "maximum": 2000 },
                "level": { "type": "string", "description": "Minimum severity: V, D, I, W, E, F" },
                "query": { "type": "string" }
            }),
            &[],
        ),
        tool_def(
            "screenshot",
            "Capture the device screen and return it as a PNG image.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def(
            "read_ui_tree",
            "Dump semantic interactive UI nodes with normalized bounds and password/OTP masking.",
            json!({ "serial": serial_prop }),
            &[],
        ),
        tool_def("list_macros", "List saved touch & key macros from the local database.", json!({}), &[]),
        tool_def(
            "get_mic_status",
            "Check SAR virtual microphone driver availability, Windows render/capture audio devices, and saved mic config.",
            json!({ "show_all_devices": { "type": "boolean", "default": false } }),
            &[],
        ),
    ];
    if !readonly {
        tools.extend([
            tool_def(
                "configure_mic",
                "Update saved Audio / Mic and virtual microphone settings in the local store.",
                json!({
                    "virtual_mic_name": { "type": "string" },
                    "audio_source": { "type": "string" },
                    "audio_codec": { "type": "string" },
                    "audio_buffer": { "type": "integer" },
                    "audio_output_buffer": { "type": "integer" },
                    "audio_bit_rate": { "type": "integer" },
                    "use_virtual_mic": { "type": "boolean" },
                    "no_window": { "type": "boolean" },
                    "require_audio": { "type": "boolean" },
                    "stay_awake": { "type": "boolean" },
                    "turn_screen_off": { "type": "boolean" },
                    "audio_dup": { "type": "boolean" },
                    "output_device": { "type": "string" },
                    "volume": { "type": "integer", "minimum": 0, "maximum": 100 },
                    "mute": { "type": "boolean" },
                    "sar_sample_rate": { "type": "integer", "enum": [44100, 48000] },
                    "sar_channels": { "type": "integer", "minimum": 1, "maximum": 2 },
                    "sar_gain_pct": { "type": "integer", "minimum": 0, "maximum": 200 },
                    "sar_gate_pct": { "type": "integer", "minimum": 0, "maximum": 100 }
                }),
                &[],
            ),
            tool_def(
                "play_macro",
                "Replay a saved touch/key macro by id or name on a device. Blocked on sensitive apps.",
                json!({
                    "serial": serial_prop,
                    "macro": { "type": "string", "description": "Macro id or case-insensitive name." },
                    "speed": { "type": "number", "default": 1.0 }
                }),
                &["macro"],
            ),
            tool_def(
                "tap",
                "Tap at pixel coordinates (x, y) or normalized coordinates (nx, ny in 0..1). Blocked on sensitive apps.",
                json!({
                    "serial": serial_prop,
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "nx": { "type": "number" },
                    "ny": { "type": "number" }
                }),
                &[],
            ),
            tool_def(
                "swipe",
                "Swipe from (x1, y1) to (x2, y2) over duration_ms. Blocked on sensitive apps.",
                json!({
                    "serial": serial_prop,
                    "x1": { "type": "integer" },
                    "y1": { "type": "integer" },
                    "x2": { "type": "integer" },
                    "y2": { "type": "integer" },
                    "duration_ms": { "type": "integer", "default": 300 }
                }),
                &["x1", "y1", "x2", "y2"],
            ),
            tool_def(
                "type_text",
                "Type text into the focused Android input field. Blocked on sensitive apps.",
                json!({ "serial": serial_prop, "text": { "type": "string" } }),
                &["text"],
            ),
            tool_def(
                "press_key",
                "Send an Android keycode or named key (home, back, recents, power, enter, volume_up, volume_down, mute). Blocked on sensitive apps.",
                json!({ "serial": serial_prop, "key": { "type": "string" } }),
                &["key"],
            ),
            tool_def(
                "launch_app",
                "Launch an Android package (optionally for a specific user_id / Work Profile).",
                json!({ "serial": serial_prop, "package": { "type": "string" }, "user_id": { "type": "integer" } }),
                &["package"],
            ),
            tool_def(
                "force_stop_app",
                "Force-stop an Android package (optionally for a specific user_id).",
                json!({ "serial": serial_prop, "package": { "type": "string" }, "user_id": { "type": "integer" } }),
                &["package"],
            ),
            tool_def(
                "set_quick_setting",
                "Set a quick setting toggle (wifi, bluetooth, mobile_data, airplane, location, dnd, auto_rotate, auto_brightness).",
                json!({ "serial": serial_prop, "toggle": { "type": "string" }, "on": { "type": "boolean" } }),
                &["toggle", "on"],
            ),
            tool_def(
                "set_volume",
                "Set volume level for stream (media, ring, notification, alarm).",
                json!({
                    "serial": serial_prop,
                    "stream": { "type": "string", "default": "media" },
                    "level": { "type": "integer" }
                }),
                &["level"],
            ),
        ]);
    }
    tools
}

fn is_readonly_tool(name: &str) -> bool {
    READONLY_TOOLS.contains(&name)
}

async fn resolve_serial(args: &Value) -> Result<String> {
    if let Some(s) = args.get("serial").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        return Ok(s.trim().to_string());
    }
    let online: Vec<_> = adb::list_devices().await?.into_iter().filter(|d| d.is_online()).collect();
    match online.as_slice() {
        [only] => Ok(only.serial.clone()),
        [] => Err(Error::other("no online Android device connected")),
        _ => Err(Error::other("multiple online devices connected; pass explicit \"serial\"")),
    }
}

async fn check_sensitive_foreground(serial: &str) -> Result<()> {
    let list =
        tasks::list(serial).await.map_err(|e| Error::other(format!("could not verify foreground app safety: {e}")))?;
    if let Some(sensitive) = list.iter().find(|t| t.visible && !t.home && is_sensitive_package(&t.package)) {
        return Err(Error::other(format!(
            "blocked input: foreground app '{}' appears sensitive (banking/wallet/auth/lockscreen)",
            sensitive.package
        )));
    }
    Ok(())
}

fn parse_logcat_level_arg(raw: Option<&str>) -> Result<Option<logcat::LogcatLevel>> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let ch = s.chars().next().expect("non-empty").to_ascii_uppercase();
    logcat::LogcatLevel::from_char(ch)
        .map(Some)
        .ok_or_else(|| Error::other(format!("unknown logcat level '{s}' (expected V/D/I/W/E/F)")))
}
fn parse_toggle(name: &str) -> Option<Toggle> {
    match name.trim().to_ascii_lowercase().as_str() {
        "wifi" | "wi-fi" => Some(Toggle::Wifi),
        "bluetooth" | "bt" => Some(Toggle::Bluetooth),
        "mobile_data" | "data" => Some(Toggle::MobileData),
        "airplane" | "airplane_mode" => Some(Toggle::Airplane),
        "location" | "gps" => Some(Toggle::Location),
        "dnd" | "do_not_disturb" => Some(Toggle::DoNotDisturb),
        "auto_rotate" | "rotate" => Some(Toggle::AutoRotate),
        "auto_brightness" => Some(Toggle::AutoBrightness),
        _ => None,
    }
}

fn parse_stream(name: &str) -> Option<VolumeStream> {
    match name.trim().to_ascii_lowercase().as_str() {
        "media" | "music" => Some(VolumeStream::Media),
        "ring" => Some(VolumeStream::Ring),
        "notification" | "notif" => Some(VolumeStream::Notification),
        "alarm" => Some(VolumeStream::Alarm),
        _ => None,
    }
}

fn parse_key(raw: &str) -> Option<u32> {
    if let Ok(code) = raw.trim().parse::<u32>() {
        return Some(code);
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "home" => Some(device::keycode::HOME),
        "back" => Some(device::keycode::BACK),
        "recents" | "app_switch" => Some(device::keycode::APP_SWITCH),
        "power" => Some(device::keycode::POWER),
        "volume_up" | "vol_up" => Some(device::keycode::VOLUME_UP),
        "volume_down" | "vol_down" => Some(device::keycode::VOLUME_DOWN),
        "mute" => Some(device::keycode::VOLUME_MUTE),
        "menu" => Some(device::keycode::MENU),
        "enter" => Some(66),
        "wakeup" => Some(device::keycode::WAKEUP),
        "sleep" => Some(device::keycode::SLEEP),
        _ => None,
    }
}

fn text_result(val: Value) -> Value {
    let text = match val {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
    };
    json!({ "content": [{ "type": "text", "text": text }] })
}

fn err_result(msg: impl Into<String>) -> Value {
    json!({ "isError": true, "content": [{ "type": "text", "text": msg.into() }] })
}

async fn run_tool(name: &str, args: &Value, cfg: &McpConfig) -> Result<Value> {
    if cfg.readonly && !is_readonly_tool(name) {
        return Err(Error::other(format!("tool '{name}' is disabled in --readonly mode")));
    }
    match name {
        "list_devices" => Ok(text_result(serde_json::to_value(adb::list_devices().await?)?)),
        "doctor" => {
            let devices = adb::list_devices().await.unwrap_or_default();
            let checks = system::run_doctor(&devices).await;
            let serials: Vec<String> = devices.iter().map(|d| d.serial.clone()).collect();
            let report = system::format_doctor_report(&checks);
            Ok(text_result(Value::String(system::redact_diagnostics(&report, &serials))))
        }
        "get_telemetry" => {
            let serial = resolve_serial(args).await?;
            Ok(text_result(serde_json::to_value(device::get_telemetry(&serial).await?)?))
        }
        "get_perf" => {
            let serial = resolve_serial(args).await?;
            let package = args.get("package").and_then(Value::as_str).filter(|s| !s.trim().is_empty());
            Ok(text_result(serde_json::to_value(crate::perf::sample(&serial, package).await?)?))
        }
        "list_macros" => {
            let store = crate::store::Store::open_default()?;
            let macros: Vec<crate::macros::TouchMacro> = store.setting_or("macros", Vec::new());
            let summary: Vec<Value> =
                macros.into_iter().map(|m| json!({ "id": m.id, "name": m.name, "stepCount": m.steps.len() })).collect();
            Ok(text_result(Value::Array(summary)))
        }
        "get_mic_status" => {
            let show_all = args.get("show_all_devices").and_then(Value::as_bool).unwrap_or(false);
            let store = crate::store::Store::open_default()?;
            let saved_config: crate::mic::MicConfig = store.setting_or("mic_config", Default::default());
            let sar = crate::mic::sar_installer::local_sar_status();
            let (scrcpy_path, scrcpy_source) = match crate::scrcpy::resolve_binary_with_source("scrcpy", None) {
                Some((p, src)) => (Some(p.display().to_string()), Some(src.label())),
                None => (None, None),
            };
            let render_devices =
                crate::mic::routing::list_audio_devices(crate::mic::routing::AudioFlow::Render, show_all);
            let capture_devices =
                crate::mic::routing::list_audio_devices(crate::mic::routing::AudioFlow::Capture, show_all);
            Ok(text_result(json!({
                "sarAvailable": sar.installed,
                "sarInstalledVersion": sar.installed_version,
                "sarBundledVersion": sar.bundled_version,
                "sarBundledMsiPresent": sar.bundled_msi_present,
                "sarReleaseUrl": sar.release_url,
                "scrcpyPath": scrcpy_path,
                "scrcpySource": scrcpy_source,
                "renderDevices": render_devices,
                "captureDevices": capture_devices,
                "savedConfig": saved_config,
            })))
        }
        "configure_mic" => {
            let store = crate::store::Store::open_default()?;
            let mut cfg: crate::mic::MicConfig = store.setting_or("mic_config", Default::default());
            if let Some(v) = args.get("virtual_mic_name").and_then(Value::as_str) {
                let clean = crate::mic::sar::sanitize_endpoint_name(v);
                if clean.is_empty() {
                    return Err(Error::other("virtual_mic_name cannot be empty"));
                }
                cfg.virtual_mic_name = clean;
            }
            if let Some(v) = args.get("audio_source").and_then(Value::as_str) {
                if !crate::mic::AUDIO_SOURCES.iter().any(|(id, _, _)| *id == v) {
                    return Err(Error::other(format!("unknown audio_source: {v}")));
                }
                cfg.audio_source = v.to_string();
            }
            if let Some(v) = args.get("audio_codec").and_then(Value::as_str) {
                if !crate::mic::AUDIO_CODECS.iter().any(|(id, _)| *id == v) {
                    return Err(Error::other(format!("unknown audio_codec: {v}")));
                }
                cfg.audio_codec = v.to_string();
            }
            if let Some(v) = args.get("audio_buffer").and_then(Value::as_u64) {
                cfg.audio_buffer = v.clamp(1, 5000) as u32;
            }
            if let Some(v) = args.get("audio_output_buffer").and_then(Value::as_u64) {
                cfg.audio_output_buffer = v.clamp(1, 5000) as u32;
            }
            if let Some(v) = args.get("audio_bit_rate").and_then(Value::as_u64) {
                cfg.audio_bit_rate = v.clamp(16_000, 1_000_000) as u32;
            }
            if let Some(v) = args.get("use_virtual_mic").and_then(Value::as_bool) {
                cfg.use_virtual_mic = v;
            }
            if let Some(v) = args.get("no_window").and_then(Value::as_bool) {
                cfg.no_window = v;
            }
            if let Some(v) = args.get("require_audio").and_then(Value::as_bool) {
                cfg.require_audio = v;
            }
            if let Some(v) = args.get("stay_awake").and_then(Value::as_bool) {
                cfg.stay_awake = v;
            }
            if let Some(v) = args.get("turn_screen_off").and_then(Value::as_bool) {
                cfg.turn_screen_off = v;
            }
            if let Some(v) = args.get("audio_dup").and_then(Value::as_bool) {
                cfg.audio_dup = v;
            }
            if let Some(v) = args.get("output_device").and_then(Value::as_str) {
                let trimmed = v.trim();
                cfg.output_device = (!trimmed.is_empty()).then(|| trimmed.to_string());
            }
            if let Some(v) = args.get("volume").and_then(Value::as_u64) {
                cfg.volume = v.min(100) as u8;
            }
            if let Some(v) = args.get("mute").and_then(Value::as_bool) {
                cfg.mute = v;
            }
            if let Some(v) = args.get("sar_sample_rate").and_then(Value::as_u64) {
                cfg.sar_sample_rate = if v == 44_100 { 44_100 } else { 48_000 };
            }
            if let Some(v) = args.get("sar_channels").and_then(Value::as_u64) {
                cfg.sar_channels = v.clamp(1, 2) as u32;
            }
            if let Some(v) = args.get("sar_gain_pct").and_then(Value::as_u64) {
                cfg.sar_gain_pct = v.min(200) as u32;
            }
            if let Some(v) = args.get("sar_gate_pct").and_then(Value::as_u64) {
                cfg.sar_gate_pct = v.min(100) as u32;
            }
            store.set_setting("mic_config", &cfg)?;
            Ok(text_result(serde_json::to_value(cfg)?))
        }
        "play_macro" => {
            let serial = resolve_serial(args).await?;
            check_sensitive_foreground(&serial).await?;
            let needle = args
                .get("macro")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Error::other("missing macro id or name"))?;
            let speed = args.get("speed").and_then(Value::as_f64).unwrap_or(1.0);
            if !speed.is_finite() {
                return Err(Error::other("speed must be a finite number"));
            }
            let speed = speed as f32;
            let store = crate::store::Store::open_default()?;
            let macros: Vec<crate::macros::TouchMacro> = store.setting_or("macros", Vec::new());
            let found = macros
                .into_iter()
                .find(|m| m.id == needle || m.name.eq_ignore_ascii_case(needle))
                .ok_or_else(|| Error::other(format!("macro not found: {needle}")))?;
            let count = crate::macros::replay_over_adb(
                &serial,
                &found,
                speed,
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            )
            .await?;
            Ok(text_result(Value::String(format!("replayed '{}' ({count} actions)", found.name))))
        }
        "list_apps" => {
            let serial = resolve_serial(args).await?;
            let include_system = args.get("include_system").and_then(Value::as_bool).unwrap_or(false);
            let user_id = args.get("user_id").and_then(Value::as_u64).map(|u| u as u32);
            let list = apps::list_installed_for_user(&serial, user_id, include_system).await?;
            Ok(text_result(serde_json::to_value(list)?))
        }
        "list_users" => {
            let serial = resolve_serial(args).await?;
            Ok(text_result(serde_json::to_value(apps::list_users(&serial).await?)?))
        }
        "list_files" => {
            let serial = resolve_serial(args).await?;
            let path = args.get("path").and_then(Value::as_str).unwrap_or("/sdcard");
            Ok(text_result(serde_json::to_value(files::list_dir(&serial, path).await?)?))
        }
        "read_notifications" => {
            let serial = resolve_serial(args).await?;
            let mut list = notifications::list(&serial).await?;
            for n in &mut list {
                n.title = redact_sensitive_text(&n.title);
                n.text = redact_sensitive_text(&n.text);
            }
            Ok(text_result(serde_json::to_value(list)?))
        }
        "get_quick_settings" => {
            let serial = resolve_serial(args).await?;
            Ok(text_result(serde_json::to_value(quick::read(&serial).await?)?))
        }
        "get_now_playing" => {
            let serial = resolve_serial(args).await?;
            Ok(text_result(serde_json::to_value(media::now_playing(&serial).await?)?))
        }
        "read_logcat" => {
            let serial = resolve_serial(args).await?;
            let lines = args.get("lines").and_then(Value::as_u64).unwrap_or(200) as usize;
            let min_level = parse_logcat_level_arg(args.get("level").and_then(Value::as_str))?;
            let query = args.get("query").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
            let entries: Vec<_> = logcat::snapshot(&serial, lines)
                .await?
                .into_iter()
                .filter(|e| min_level.is_none_or(|m| e.level >= m))
                .filter(|e| {
                    query.is_empty()
                        || e.tag.to_ascii_lowercase().contains(&query)
                        || e.message.to_ascii_lowercase().contains(&query)
                })
                .map(|e| e.format_line())
                .collect();
            Ok(text_result(Value::String(entries.join("\n"))))
        }
        "screenshot" => {
            let serial = resolve_serial(args).await?;
            let png = device::capture_png(&serial).await?;
            Ok(json!({
                "content": [{ "type": "image", "data": encode_base64(&png), "mimeType": "image/png" }]
            }))
        }
        "read_ui_tree" => {
            let serial = resolve_serial(args).await?;
            let dump = device::run_shell(
                &serial,
                "uiautomator dump /data/local/tmp/ui_mcp.xml >/dev/null && cat /data/local/tmp/ui_mcp.xml; rm -f /data/local/tmp/ui_mcp.xml",
            )
            .await?;
            let (w, h) = device::screen_size(&serial).await?.unwrap_or((1080, 2400));
            let nodes = parse_ui_tree(&dump, w, h);
            Ok(text_result(json!({ "width": w, "height": h, "nodes": nodes })))
        }
        "tap" => {
            let serial = resolve_serial(args).await?;
            check_sensitive_foreground(&serial).await?;
            if let (Some(nx), Some(ny)) =
                (args.get("nx").and_then(Value::as_f64), args.get("ny").and_then(Value::as_f64))
            {
                if !nx.is_finite() || !ny.is_finite() {
                    return Err(Error::other("nx and ny must be finite numbers"));
                }
                device::send_tap_normalized(&serial, nx as f32, ny as f32, None).await?;
                return Ok(text_result(Value::String(format!("tapped normalized ({nx:.3}, {ny:.3})"))));
            }
            let x = args.get("x").and_then(Value::as_u64).ok_or_else(|| Error::other("provide (x, y) or (nx, ny)"))?;
            let y = args.get("y").and_then(Value::as_u64).ok_or_else(|| Error::other("provide (x, y) or (nx, ny)"))?;
            device::send_tap(&serial, x as u32, y as u32).await?;
            Ok(text_result(Value::String(format!("tapped ({x}, {y})"))))
        }
        "swipe" => {
            let serial = resolve_serial(args).await?;
            check_sensitive_foreground(&serial).await?;
            let x1 = args.get("x1").and_then(Value::as_u64).ok_or_else(|| Error::other("missing x1"))? as u32;
            let y1 = args.get("y1").and_then(Value::as_u64).ok_or_else(|| Error::other("missing y1"))? as u32;
            let x2 = args.get("x2").and_then(Value::as_u64).ok_or_else(|| Error::other("missing x2"))? as u32;
            let y2 = args.get("y2").and_then(Value::as_u64).ok_or_else(|| Error::other("missing y2"))? as u32;
            let dur = args.get("duration_ms").and_then(Value::as_u64).unwrap_or(300) as u32;
            device::send_swipe(&serial, x1, y1, x2, y2, dur).await?;
            Ok(text_result(Value::String(format!("swiped ({x1},{y1}) -> ({x2},{y2}) in {dur}ms"))))
        }
        "type_text" => {
            let serial = resolve_serial(args).await?;
            check_sensitive_foreground(&serial).await?;
            let text = args.get("text").and_then(Value::as_str).ok_or_else(|| Error::other("missing text"))?;
            device::send_text(&serial, text).await?;
            Ok(text_result(Value::String("text sent".into())))
        }
        "press_key" => {
            let serial = resolve_serial(args).await?;
            check_sensitive_foreground(&serial).await?;
            let raw = args.get("key").and_then(Value::as_str).ok_or_else(|| Error::other("missing key"))?;
            let code = parse_key(raw).ok_or_else(|| Error::other(format!("unknown key: {raw}")))?;
            device::send_keyevent(&serial, code).await?;
            Ok(text_result(Value::String(format!("sent key {raw} ({code})"))))
        }
        "launch_app" => {
            let serial = resolve_serial(args).await?;
            let pkg = args.get("package").and_then(Value::as_str).ok_or_else(|| Error::other("missing package"))?;
            let user_id = args.get("user_id").and_then(Value::as_u64).map(|u| u as u32);
            let out = apps::launch_for_user(&serial, user_id, pkg).await?;
            Ok(text_result(Value::String(if out.trim().is_empty() { format!("launched {pkg}") } else { out })))
        }
        "force_stop_app" => {
            let serial = resolve_serial(args).await?;
            let pkg = args.get("package").and_then(Value::as_str).ok_or_else(|| Error::other("missing package"))?;
            let user_id = args.get("user_id").and_then(Value::as_u64).map(|u| u as u32);
            apps::force_stop_for_user(&serial, user_id, pkg).await?;
            Ok(text_result(Value::String(format!("force-stopped {pkg}"))))
        }
        "set_quick_setting" => {
            let serial = resolve_serial(args).await?;
            let raw = args.get("toggle").and_then(Value::as_str).ok_or_else(|| Error::other("missing toggle"))?;
            let on = args.get("on").and_then(Value::as_bool).ok_or_else(|| Error::other("missing on"))?;
            let toggle = parse_toggle(raw).ok_or_else(|| Error::other(format!("unknown toggle: {raw}")))?;
            quick::set(&serial, toggle, on).await?;
            Ok(text_result(Value::String(format!("{} set to {}", toggle.label(), if on { "on" } else { "off" }))))
        }
        "set_volume" => {
            let serial = resolve_serial(args).await?;
            let raw_stream = args.get("stream").and_then(Value::as_str).unwrap_or("media");
            let stream =
                parse_stream(raw_stream).ok_or_else(|| Error::other(format!("unknown stream: {raw_stream}")))?;
            let level = args.get("level").and_then(Value::as_u64).ok_or_else(|| Error::other("missing level"))? as u32;
            quick::set_stream_volume(&serial, stream, level).await?;
            Ok(text_result(Value::String(format!("{} volume set to {level}", stream.label()))))
        }
        other => Err(Error::other(format!("unknown tool: {other}"))),
    }
}

/// Handles one JSON-RPC 2.0 message. Returns `None` for notifications (no `id`).
pub async fn handle_request(req: Value, cfg: &McpConfig) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or(Value::Null);
    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap_or(Value::Null);
    let response = match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": brand::SLUG,
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_catalog(cfg.readonly) }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let res = match run_tool(name, &args, cfg).await {
                Ok(v) => v,
                Err(e) => err_result(e.to_string()),
            };
            json!({ "jsonrpc": "2.0", "id": id, "result": res })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {method}") }
        }),
    };
    Some(response)
}

/// Runs the MCP JSON-RPC 2.0 server over stdin/stdout until EOF.
pub async fn serve_stdio(cfg: McpConfig) -> Result<()> {
    loop {
        let line = tokio::task::spawn_blocking(|| -> Result<Option<String>> {
            let stdin = std::io::stdin();
            let mut buf = String::new();
            let n = BufReader::new(stdin.lock()).read_line(&mut buf)?;
            Ok((n > 0).then_some(buf))
        })
        .await
        .map_err(|e| Error::other(format!("stdin reader failed: {e}")))??;
        let Some(line) = line else { break };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(trimmed) {
            Ok(req) => handle_request(req, &cfg).await,
            Err(e) => Some(json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {e}") }
            })),
        };
        if let Some(msg) = reply {
            let mut bytes = serde_json::to_vec(&msg)?;
            bytes.push(b'\n');
            tokio::task::spawn_blocking(move || -> Result<()> {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                out.write_all(&bytes)?;
                out.flush()?;
                Ok(())
            })
            .await
            .map_err(|e| Error::other(format!("stdout writer failed: {e}")))??;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn detects_sensitive_packages() {
        assert!(is_sensitive_package("com.google.android.apps.walletnfcrel"));
        assert!(is_sensitive_package("com.paypal.android.p2pmobile"));
        assert!(is_sensitive_package("com.chase.sig.android"));
        assert!(is_sensitive_package("com.android.keyguard"));
        assert!(is_sensitive_package("com.example.pay"));
        assert!(!is_sensitive_package("com.android.settings"));
        assert!(!is_sensitive_package("org.mozilla.firefox"));
    }

    #[test]
    fn redacts_cards_and_otps_without_touching_normal_numbers() {
        assert_eq!(redact_sensitive_text("Card 4111 2222 3333 4444 charged"), "Card [CARD REDACTED] charged");
        assert_eq!(
            redact_sensitive_text("Your verification code is 482913"),
            "Your verification code is [OTP REDACTED]"
        );
        assert_eq!(redact_sensitive_text("OTP: 1234"), "OTP: [OTP REDACTED]");
        assert_eq!(redact_sensitive_text("Unread messages: 12345"), "Unread messages: 12345");
    }

    #[test]
    fn parses_ui_tree_normalizes_bounds_and_masks_secrets() {
        let xml = r#"<hierarchy>
            <node text="" resource-id="" class="android.view.ViewGroup" package="com.demo" clickable="false" enabled="true" focused="false" password="false" bounds="[0,0][1000,2000]" />
            <node text="Sign in &amp; continue" resource-id="com.demo:id/btn" class="android.widget.Button" package="com.demo" clickable="true" enabled="true" focused="false" password="false" bounds="[100,1000][900,1200]" />
            <node text="hunter2" resource-id="com.demo:id/pw" class="android.widget.EditText" package="com.demo" clickable="true" enabled="true" focused="true" password="true" bounds="[100,400][900,500]" />
            <node text="Your OTP is 778899" resource-id="" class="android.widget.TextView" package="com.demo" clickable="false" enabled="true" focused="false" password="false" bounds="[100,200][900,300]" />
        </hierarchy>"#;
        let nodes = parse_ui_tree(xml, 1000, 2000);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].text, "Sign in & continue");
        assert_eq!(nodes[0].bounds, [0.1, 0.5, 0.9, 0.6]);
        assert_eq!((nodes[0].cx, nodes[0].cy), (0.5, 0.55));
        assert_eq!(nodes[1].text, "***");
        assert_eq!(nodes[2].text, "Your OTP is [OTP REDACTED]");
    }

    #[test]
    fn handles_initialize_tools_list_and_readonly_guard() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let ro = McpConfig { readonly: true };
            let rw = McpConfig { readonly: false };

            let init = handle_request(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }), &ro).await.unwrap();
            assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
            assert_eq!(init["result"]["serverInfo"]["name"], brand::SLUG);

            let ro_list = handle_request(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }), &ro).await.unwrap();
            let ro_tools = ro_list["result"]["tools"].as_array().unwrap();
            assert_eq!(ro_tools.len(), 15);
            assert!(!ro_tools.iter().any(|t| t["name"] == "tap"));
            assert!(!ro_tools.iter().any(|t| t["name"] == "play_macro"));
            assert!(!ro_tools.iter().any(|t| t["name"] == "configure_mic"));
            assert!(ro_tools.iter().any(|t| t["name"] == "get_perf"));
            assert!(ro_tools.iter().any(|t| t["name"] == "list_macros"));
            assert!(ro_tools.iter().any(|t| t["name"] == "get_mic_status"));

            let rw_list = handle_request(json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }), &rw).await.unwrap();
            assert_eq!(rw_list["result"]["tools"].as_array().unwrap().len(), 25);

            let blocked = handle_request(
                json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "tap", "arguments": { "x": 10, "y": 10 } } }),
                &ro,
            )
            .await
            .unwrap();
            assert_eq!(blocked["result"]["isError"], true);
            assert!(blocked["result"]["content"][0]["text"].as_str().unwrap().contains("--readonly"));

            let blocked_mac = handle_request(
                json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "play_macro", "arguments": { "macro": "demo" } } }),
                &ro,
            )
            .await
            .unwrap();
            assert_eq!(blocked_mac["result"]["isError"], true);
            assert!(blocked_mac["result"]["content"][0]["text"].as_str().unwrap().contains("--readonly"));

            let blocked_mic = handle_request(
                json!({ "jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": { "name": "configure_mic", "arguments": { "volume": 50 } } }),
                &ro,
            )
            .await
            .unwrap();
            assert_eq!(blocked_mic["result"]["isError"], true);
            assert!(blocked_mic["result"]["content"][0]["text"].as_str().unwrap().contains("--readonly"));
        });
    }

    #[test]
    fn parse_ui_tree_handles_unescaped_gt_before_password_attr() {
        let xml = r#"<hierarchy><node text="a -> secret123" password="true" clickable="true" bounds="[0,0][100,100]" /></hierarchy>"#;
        let nodes = parse_ui_tree(xml, 1000, 1000);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].text, "***");
        assert!(nodes[0].password);
        assert!(nodes[0].clickable);
    }

    #[test]
    fn logcat_level_arg_accepts_lowercase_and_rejects_invalid() {
        assert_eq!(parse_logcat_level_arg(Some("warn")).unwrap(), Some(logcat::LogcatLevel::Warn));
        assert_eq!(parse_logcat_level_arg(Some("e")).unwrap(), Some(logcat::LogcatLevel::Error));
        assert_eq!(parse_logcat_level_arg(None).unwrap(), None);
        assert!(parse_logcat_level_arg(Some("bogus")).is_err());
    }
}
