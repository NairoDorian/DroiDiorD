//! Lightweight live device performance profiler (CPU %, RAM, battery mA, jank %).

use crate::error::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePerf {
    pub cpu_pct: Option<f32>,
    pub mem_used_mb: Option<u32>,
    pub mem_total_mb: Option<u32>,
    pub battery_current_ma: Option<i32>,
    pub janky_frames_pct: Option<f32>,
}

/// Parses `/proc/meminfo` (`MemTotal` + `MemAvailable`, fallback `MemFree`) into `(used_mb, total_mb)`.
pub fn parse_meminfo(text: &str) -> Option<(u32, u32)> {
    let kb_of = |key: &str| {
        text.lines().find_map(|l| {
            let rest = l.trim().strip_prefix(key)?.trim();
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
    };
    let total_kb = kb_of("MemTotal:")?;
    let avail_kb = kb_of("MemAvailable:").or_else(|| kb_of("MemFree:"))?;
    let used_kb = total_kb.saturating_sub(avail_kb);
    Some(((used_kb / 1024) as u32, (total_kb / 1024) as u32))
}

/// Parses the `TOTAL:` line from `dumpsys cpuinfo` (e.g. `24.5% TOTAL: 14% user + 10% kernel`).
pub fn parse_cpu_total(text: &str) -> Option<f32> {
    text.lines().find_map(|l| {
        let t = l.trim();
        let idx = t.find("TOTAL:")?;
        let head = t[..idx].trim();
        let num = head.rsplit_once('%').map(|(before, _)| before.trim())?;
        num.split_whitespace().next_back()?.parse::<f32>().ok()
    })
}

/// Parses signed battery current (`current_now`). Values with `|v| > 10_000` are converted µA -> mA.
pub fn parse_battery_current_ma(text: &str) -> Option<i32> {
    let raw: i64 = text.lines().map(str::trim).find_map(|l| l.parse::<i64>().ok())?;
    let ma = if raw.abs() > 10_000 { raw / 1000 } else { raw };
    Some(ma as i32)
}

/// Parses `Janky frames: 42 (3.51%)` from `dumpsys gfxinfo`.
pub fn parse_gfxinfo_jank(text: &str) -> Option<f32> {
    text.lines().find_map(|l| {
        let rest = l.split("Janky frames:").nth(1)?;
        let inside = rest.split_once('(')?.1.split_once(')')?.0;
        inside.trim().trim_end_matches('%').parse::<f32>().ok()
    })
}

/// Samples CPU, RAM, battery current, and optional package jank in one `adb shell` round-trip.
pub async fn sample(serial: &str, package: Option<&str>) -> Result<DevicePerf> {
    let mut cmd = String::from(
        "echo __MEM__; head -n 6 /proc/meminfo 2>/dev/null; \
         echo __CUR__; cat /sys/class/power_supply/battery/current_now 2>/dev/null; \
         echo __CPU__; dumpsys cpuinfo 2>/dev/null | tail -n 6",
    );
    if let Some(pkg) = package
        && crate::apps::validate_package(pkg).is_ok()
    {
        cmd.push_str(&format!(
            "; echo __GFX__; dumpsys gfxinfo {} 2>/dev/null | grep -m1 'Janky frames:'",
            crate::files::sh_quote(pkg)
        ));
    }
    let out = crate::device::run_shell(serial, &cmd).await?;
    let section = |marker: &str, next: &[&str]| -> &str {
        let Some(start) = out.find(marker).map(|i| i + marker.len()) else { return "" };
        let tail = &out[start..];
        let end = next.iter().filter_map(|m| tail.find(m)).min().unwrap_or(tail.len());
        &tail[..end]
    };
    let mem = parse_meminfo(section("__MEM__", &["__CUR__", "__CPU__", "__GFX__"]));
    let cur = parse_battery_current_ma(section("__CUR__", &["__CPU__", "__GFX__"]));
    let cpu = parse_cpu_total(section("__CPU__", &["__GFX__"]));
    let jank = parse_gfxinfo_jank(section("__GFX__", &[]));
    Ok(DevicePerf {
        cpu_pct: cpu,
        mem_used_mb: mem.map(|m| m.0),
        mem_total_mb: mem.map(|m| m.1),
        battery_current_ma: cur,
        janky_frames_pct: jank,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_meminfo_cpu_current_and_jank() {
        let mem = "MemTotal:       8192000 kB\nMemFree:         512000 kB\nMemAvailable:   3072000 kB\n";
        assert_eq!(parse_meminfo(mem), Some((5000, 8000)));
        assert_eq!(parse_cpu_total("24.5% TOTAL: 14% user + 10% kernel + 0.5% iowait\n"), Some(24.5));
        assert_eq!(parse_battery_current_ma("-485000\n"), Some(-485));
        assert_eq!(parse_battery_current_ma("1200\n"), Some(1200));
        assert_eq!(parse_gfxinfo_jank("Janky frames: 42 (3.51%)\n"), Some(3.51));
    }
}
