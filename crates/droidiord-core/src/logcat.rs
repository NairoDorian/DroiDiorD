//! Live `adb logcat -v threadtime` parser, bounded ring buffer, and batched streamer.
//!
//! Kept isolated from [`crate::logbook::Logbook`] so noisy Android logs never
//! displace scrcpy diagnostics used for start-failure classification.

use crate::adb::require_adb;
use crate::error::{Error, Result};
use crate::process::tokio_command;
use crate::{Core, CoreEvent};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::task::JoinHandle;

/// Maximum lines held in memory per live viewer buffer.
pub const CAPACITY: usize = 20_000;
const BATCH_INTERVAL: Duration = Duration::from_millis(80);
const BATCH_MAX: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LogcatLevel {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl LogcatLevel {
    pub const ALL: [LogcatLevel; 6] = [
        LogcatLevel::Verbose,
        LogcatLevel::Debug,
        LogcatLevel::Info,
        LogcatLevel::Warn,
        LogcatLevel::Error,
        LogcatLevel::Fatal,
    ];

    pub fn as_char(self) -> char {
        match self {
            LogcatLevel::Verbose => 'V',
            LogcatLevel::Debug => 'D',
            LogcatLevel::Info => 'I',
            LogcatLevel::Warn => 'W',
            LogcatLevel::Error => 'E',
            LogcatLevel::Fatal => 'F',
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LogcatLevel::Verbose => "Verbose",
            LogcatLevel::Debug => "Debug",
            LogcatLevel::Info => "Info",
            LogcatLevel::Warn => "Warn",
            LogcatLevel::Error => "Error",
            LogcatLevel::Fatal => "Fatal",
        }
    }

    pub fn from_char(c: char) -> Option<Self> {
        match c {
            'V' => Some(LogcatLevel::Verbose),
            'D' => Some(LogcatLevel::Debug),
            'I' => Some(LogcatLevel::Info),
            'W' => Some(LogcatLevel::Warn),
            'E' => Some(LogcatLevel::Error),
            'F' | 'A' => Some(LogcatLevel::Fatal),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogcatEntry {
    pub timestamp: String,
    pub pid: u32,
    pub tid: u32,
    pub level: LogcatLevel,
    pub tag: String,
    pub message: String,
}

impl LogcatEntry {
    pub fn format_line(&self) -> String {
        format!(
            "{} {:>5} {:>5} {} {}: {}",
            self.timestamp,
            self.pid,
            self.tid,
            self.level.as_char(),
            self.tag,
            self.message
        )
    }
}

/// Parses one `adb logcat -v threadtime` line:
/// `12-30 01:23:45.678  1234  5678 I My Tag: hello world`.
pub fn parse_threadtime_line(line: &str) -> Option<LogcatEntry> {
    let line = line.trim_end_matches(['\r', '\n']);
    if line.is_empty() || line.starts_with("--------- ") {
        return None;
    }
    let mut parts = line.split_whitespace();
    let date = parts.next()?;
    let time = parts.next()?;
    // Quick shape check for MM-DD HH:MM:SS.mmm
    if date.len() != 5 || date.as_bytes()[2] != b'-' || !time.contains(':') {
        return None;
    }
    let pid: u32 = parts.next()?.parse().ok()?;
    let tid: u32 = parts.next()?.parse().ok()?;
    let level_tok = parts.next()?;
    if level_tok.len() != 1 {
        return None;
    }
    let level = LogcatLevel::from_char(level_tok.chars().next()?)?;

    // Locate the level token in the original line to preserve spaces in tag and message.
    let after_time = line.find(time).map(|i| i + time.len())?;
    let after_pid_rel = line[after_time..].find(&pid.to_string()).map(|i| i + pid.to_string().len())?;
    let after_pid = after_time + after_pid_rel;
    let after_tid_rel = line[after_pid..].find(&tid.to_string()).map(|i| i + tid.to_string().len())?;
    let after_tid = after_pid + after_tid_rel;
    let after_level_ws = line[after_tid..].find(|c: char| !c.is_whitespace())?;
    let tag_start = after_tid + after_level_ws + 1;
    let remainder = line.get(tag_start..)?.trim_start();
    let (tag, message) = match remainder.find(": ") {
        Some(idx) => (remainder[..idx].trim_end().to_string(), remainder[idx + 2..].to_string()),
        None => match remainder.strip_suffix(':') {
            Some(t) => (t.trim_end().to_string(), String::new()),
            None => (String::new(), remainder.to_string()),
        },
    };
    Some(LogcatEntry { timestamp: format!("{date} {time}"), pid, tid, level, tag, message })
}

/// Bounded ring buffer of [`LogcatEntry`] with O(1) warning/error counters.
#[derive(Debug)]
pub struct LogcatBuffer {
    entries: VecDeque<LogcatEntry>,
    capacity: usize,
    warns: usize,
    errors: usize,
}

impl Default for LogcatBuffer {
    fn default() -> Self {
        Self::new(CAPACITY)
    }
}

impl LogcatBuffer {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self { entries: VecDeque::with_capacity(cap.min(4096)), capacity: cap, warns: 0, errors: 0 }
    }

    pub fn push_batch(&mut self, batch: impl IntoIterator<Item = LogcatEntry>) {
        for entry in batch {
            while self.entries.len() >= self.capacity {
                if let Some(old) = self.entries.pop_front() {
                    self.adjust_count(old.level, false);
                }
            }
            self.adjust_count(entry.level, true);
            self.entries.push_back(entry);
        }
    }

    fn adjust_count(&mut self, level: LogcatLevel, add: bool) {
        let counter = match level {
            LogcatLevel::Warn => &mut self.warns,
            LogcatLevel::Error | LogcatLevel::Fatal => &mut self.errors,
            _ => return,
        };
        if add {
            *counter += 1;
        } else {
            *counter = counter.saturating_sub(1);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.warns = 0;
        self.errors = 0;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn warn_count(&self) -> usize {
        self.warns
    }

    pub fn error_count(&self) -> usize {
        self.errors
    }

    pub fn get(&self, index: usize) -> Option<&LogcatEntry> {
        self.entries.get(index)
    }

    pub fn matching_indices(&self, min_level: Option<LogcatLevel>, query: &str) -> Vec<usize> {
        let needle = query.trim().to_ascii_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| min_level.is_none_or(|min| e.level >= min))
            .filter(|(_, e)| {
                needle.is_empty()
                    || e.tag.to_ascii_lowercase().contains(&needle)
                    || e.message.to_ascii_lowercase().contains(&needle)
                    || e.pid.to_string().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn export(&self, indices: &[usize]) -> String {
        let mut out = String::new();
        for &ix in indices {
            if let Some(entry) = self.entries.get(ix) {
                out.push_str(&entry.format_line());
                out.push('\n');
            }
        }
        out
    }
}

/// Clears the device's logcat ring buffer (`adb -s <serial> logcat -c`).
pub async fn clear_device(serial: &str) -> Result<()> {
    let adb = require_adb()?;
    let output = tokio_command(&adb).args(["-s", serial, "logcat", "-c"]).output().await?;
    if !output.status.success() {
        return Err(Error::Other(crate::adb::combined_output(&output)));
    }
    Ok(())
}

/// Captures the last `lines` logcat entries (`adb -s <serial> logcat -v threadtime -d -t N`).
pub async fn snapshot(serial: &str, lines: usize) -> Result<Vec<LogcatEntry>> {
    let adb = require_adb()?;
    let count = lines.clamp(1, 2000).to_string();
    let output =
        tokio_command(&adb).args(["-s", serial, "logcat", "-v", "threadtime", "-d", "-t", &count]).output().await?;
    if !output.status.success() {
        return Err(Error::Other(crate::adb::combined_output(&output)));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().filter_map(parse_threadtime_line).collect())
}

/// Handle for a running live `adb logcat` stream. Dropping it stops the process cleanly.
pub struct LogcatHandle {
    stop: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl LogcatHandle {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.task.abort();
    }
}

impl Drop for LogcatHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Streams `adb -s <serial> logcat -v threadtime -T 200`, batching lines every 80 ms.
pub fn spawn_stream(core: &Core, serial: String) -> LogcatHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let weak = core.downgrade();
    let task = core.spawn(async move {
        let adb = match require_adb() {
            Ok(p) => p,
            Err(e) => {
                weak.emit(CoreEvent::LogcatStopped { serial, reason: Some(e.to_string()) });
                return;
            }
        };
        let mut child = match tokio_command(&adb)
            .args(["-s", &serial, "logcat", "-v", "threadtime", "-T", "200"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                weak.emit(CoreEvent::LogcatStopped { serial, reason: Some(e.to_string()) });
                return;
            }
        };
        let Some(stdout) = child.stdout.take() else {
            weak.emit(CoreEvent::LogcatStopped { serial, reason: Some("no stdout pipe".into()) });
            return;
        };

        let mut reader = BufReader::new(stdout).lines();
        let mut batch = Vec::with_capacity(BATCH_MAX);
        let mut last_flush = Instant::now();
        let mut reason = None;

        while !stop_flag.load(Ordering::Acquire) && !weak.is_shutting_down() {
            let timeout = BATCH_INTERVAL.saturating_sub(last_flush.elapsed());
            match tokio::time::timeout(timeout, reader.next_line()).await {
                Ok(Ok(Some(line))) => {
                    if let Some(entry) = parse_threadtime_line(&line) {
                        batch.push(entry);
                    }
                    if batch.len() >= BATCH_MAX || last_flush.elapsed() >= BATCH_INTERVAL {
                        if !batch.is_empty() {
                            weak.emit(CoreEvent::LogcatBatch {
                                serial: serial.clone(),
                                entries: std::mem::take(&mut batch),
                            });
                        }
                        last_flush = Instant::now();
                    }
                }
                Ok(Ok(None)) => {
                    reason = Some("stream ended".into());
                    break;
                }
                Ok(Err(e)) => {
                    reason = Some(e.to_string());
                    break;
                }
                Err(_) => {
                    if !batch.is_empty() {
                        weak.emit(CoreEvent::LogcatBatch {
                            serial: serial.clone(),
                            entries: std::mem::take(&mut batch),
                        });
                    }
                    last_flush = Instant::now();
                }
            }
        }
        if !batch.is_empty() {
            weak.emit(CoreEvent::LogcatBatch { serial: serial.clone(), entries: batch });
        }
        let _ = child.start_kill();
        if !stop_flag.load(Ordering::Acquire) {
            weak.emit(CoreEvent::LogcatStopped { serial, reason });
        }
    });
    LogcatHandle { stop, task }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_threadtime_lines() {
        let e = parse_threadtime_line("12-30 01:23:45.678  1234  5678 I Activity Manager: Start proc\n").unwrap();
        assert_eq!(e.timestamp, "12-30 01:23:45.678");
        assert_eq!(e.pid, 1234);
        assert_eq!(e.tid, 5678);
        assert_eq!(e.level, LogcatLevel::Info);
        assert_eq!(e.tag, "Activity Manager");
        assert_eq!(e.message, "Start proc");

        let empty_msg = parse_threadtime_line("01-02 03:04:05.000   10   20 W SomeTag:").unwrap();
        assert_eq!(empty_msg.level, LogcatLevel::Warn);
        assert_eq!(empty_msg.tag, "SomeTag");
        assert_eq!(empty_msg.message, "");

        assert!(parse_threadtime_line("--------- beginning of main").is_none());
        assert!(parse_threadtime_line("").is_none());
        assert!(parse_threadtime_line("not a logcat line").is_none());
    }

    #[test]
    fn buffer_evicts_and_tracks_counts_and_filters() {
        let mut buf = LogcatBuffer::new(3);
        let mk = |level, tag: &str, msg: &str| LogcatEntry {
            timestamp: "12-30 00:00:00.000".into(),
            pid: 100,
            tid: 1,
            level,
            tag: tag.into(),
            message: msg.into(),
        };
        buf.push_batch([
            mk(LogcatLevel::Warn, "Net", "slow"),
            mk(LogcatLevel::Error, "Audio", "underrun"),
            mk(LogcatLevel::Info, "UI", "frame ok"),
            mk(LogcatLevel::Fatal, "Sys", "crash"),
        ]);
        // Oldest Warn evicted -> remaining are Error, Info, Fatal.
        assert_eq!(buf.len(), 3);
        assert_eq!(buf.warn_count(), 0);
        assert_eq!(buf.error_count(), 2);
        let err_only = buf.matching_indices(Some(LogcatLevel::Error), "");
        assert_eq!(err_only, vec![0, 2]);
        let search = buf.matching_indices(None, "audio");
        assert_eq!(search, vec![0]);
        assert!(buf.export(&search).contains("underrun"));
        buf.clear();
        assert!(buf.is_empty() && buf.warn_count() == 0 && buf.error_count() == 0);
    }
}
