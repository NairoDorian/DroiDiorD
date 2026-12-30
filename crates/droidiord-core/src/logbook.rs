//! The log dock's ring buffer: scrcpy output, adb results and app notes.

use std::collections::VecDeque;

/// Oldest lines are dropped past this many.
pub const MAX_LINES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Error, Level::Warn, Level::Info, Level::Debug];

    pub fn as_str(self) -> &'static str {
        match self {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
        }
    }

    /// Guess the level of a scrcpy or adb line from its words.
    pub fn of_line(line: &str) -> Self {
        let lower = line.to_lowercase();
        if lower.contains("error") || lower.contains("fail") || lower.contains("fatal") {
            Level::Error
        } else if lower.contains("warn") {
            Level::Warn
        } else if lower.contains("debug") || lower.contains("verbose") {
            Level::Debug
        } else {
            Level::Info
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub id: u64,
    /// Device serial, DeX window id, or `app`.
    pub source: String,
    pub line: String,
    /// Local time, `HH:MM:SS`.
    pub time: String,
    pub level: Level,
}

#[derive(Debug, Default)]
pub struct Logbook {
    lines: VecDeque<LogLine>,
    next_id: u64,
    errors: usize,
    warns: usize,
}

impl Logbook {
    pub fn push(&mut self, source: &str, line: &str) {
        self.push_with_level(source, line, Level::of_line(line));
    }

    pub fn push_with_level(&mut self, source: &str, line: &str, level: Level) {
        if self.lines.len() >= MAX_LINES
            && let Some(evicted) = self.lines.pop_front()
        {
            match evicted.level {
                Level::Error => self.errors = self.errors.saturating_sub(1),
                Level::Warn => self.warns = self.warns.saturating_sub(1),
                _ => {}
            }
        }
        match level {
            Level::Error => self.errors += 1,
            Level::Warn => self.warns += 1,
            _ => {}
        }
        self.lines.push_back(LogLine {
            id: self.next_id,
            source: source.to_string(),
            line: line.to_string(),
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            level,
        });
        self.next_id += 1;
    }

    pub fn error_count(&self) -> usize {
        self.errors
    }

    pub fn warn_count(&self) -> usize {
        self.warns
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.errors = 0;
        self.warns = 0;
    }

    /// Lines matching `level` (all when `None`) and `query` (in the line or
    /// the source, case-insensitive).
    pub fn filtered(&self, level: Option<Level>, query: &str) -> Vec<&LogLine> {
        let query = query.trim().to_lowercase();
        self.lines
            .iter()
            .filter(|l| level.is_none_or(|want| l.level == want))
            .filter(|l| {
                query.is_empty() || l.line.to_lowercase().contains(&query) || l.source.to_lowercase().contains(&query)
            })
            .collect()
    }

    /// The last `n` lines of one source, oldest first (for error classification).
    pub fn tail_of(&self, source: &str, n: usize) -> Vec<String> {
        let mut tail: Vec<String> =
            self.lines.iter().rev().filter(|l| l.source == source).take(n).map(|l| l.line.clone()).collect();
        tail.reverse();
        tail
    }

    /// `[time] [source] [LEVEL] line`, one per line.
    pub fn export<'a>(lines: impl IntoIterator<Item = &'a LogLine>) -> String {
        lines
            .into_iter()
            .map(|l| format!("[{}] [{}] [{}] {}", l.time, l.source, l.level.as_str(), l.line))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_from_words() {
        assert_eq!(Level::of_line("ERROR: Could not open video stream"), Level::Error);
        assert_eq!(Level::of_line("WARN: Demuxer error"), Level::Error);
        assert_eq!(Level::of_line("WARN: Audio capture"), Level::Warn);
        assert_eq!(Level::of_line("DEBUG: frame"), Level::Debug);
        assert_eq!(Level::of_line("INFO: Renderer: direct3d"), Level::Info);
    }

    #[test]
    fn ring_buffer_drops_the_oldest() {
        let mut book = Logbook::default();
        for i in 0..(MAX_LINES + 10) {
            book.push("A", &format!("line {i}"));
        }
        assert_eq!(book.len(), MAX_LINES);
        assert_eq!(book.filtered(None, "line 9")[0].line, "line 90");
    }

    #[test]
    fn filters_and_tails() {
        let mut book = Logbook::default();
        book.push("A", "INFO: one");
        book.push("B", "ERROR: two");
        book.push("A", "ERROR: three");
        assert_eq!(book.filtered(Some(Level::Error), "").len(), 2);
        assert_eq!(book.filtered(None, "b").len(), 1);
        assert_eq!(book.tail_of("A", 5), vec!["INFO: one".to_string(), "ERROR: three".to_string()]);
    }

    #[test]
    fn tracks_error_and_warn_counts_across_eviction_and_clear() {
        let mut book = Logbook::default();
        book.push_with_level("A", "boom", Level::Error);
        book.push_with_level("A", "careful", Level::Warn);
        for i in 0..MAX_LINES {
            book.push_with_level("A", &format!("ok {i}"), Level::Info);
        }
        // Both initial Error and Warn were evicted when MAX_LINES + 2 items were pushed.
        assert_eq!(book.error_count(), 0);
        assert_eq!(book.warn_count(), 0);

        book.push_with_level("A", "err", Level::Error);
        book.push_with_level("A", "warn", Level::Warn);
        assert_eq!((book.error_count(), book.warn_count()), (1, 1));
        book.clear();
        assert_eq!((book.error_count(), book.warn_count()), (0, 0));
    }
}
