//! Make an unhandled panic leave evidence in `crash.log` in the data directory.

use std::panic::PanicHookInfo;

fn describe(info: &PanicHookInfo<'_>) -> String {
    let message = info
        .payload()
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| info.payload().downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "<non-string panic payload>".to_string());

    let location = info
        .location()
        .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
        .unwrap_or_else(|| "<unknown location>".to_string());

    let thread = std::thread::current();
    let thread_name = thread.name().unwrap_or("<unnamed>");

    format!("[panic] thread '{thread_name}' panicked at {location}: {message}")
}

/// Installs the panic logger hook. Call once at application boot, after
/// [`crate::portable::init`] so the data directory is already decided.
pub fn install() {
    let default_hook = std::panic::take_hook();
    let log_path = crate::paths::crash_log_path();

    std::panic::set_hook(Box::new(move |info| {
        let panic_desc = describe(info);
        // Also lands in the session log, next to what led up to it.
        tracing::error!("{panic_desc}");
        let backtrace = std::backtrace::Backtrace::force_capture();

        let timestamp = chrono::Utc::now().to_rfc3339();
        let log_line = format!("[{timestamp}] {panic_desc}\n{backtrace}\n");
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, log_line.as_bytes()));

        default_hook(info);
    }));
}
