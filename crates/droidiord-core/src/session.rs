//! Mirror sessions: start, stop, list, and the exit watcher.
//!
//! scrcpy's exit status is a protocol (see `scrcpy --help`):
//!   * `0`: normal termination (user closed the window / MOD+q)
//!   * `1`: start failure (bad flag, encoder error, adb error, …)
//!   * `2`: device disconnected while running
//!
//! Every session gets a watcher task that observes the child and emits
//! [`CoreEvent::MirrorExit`], so the UI can show the right message and, for
//! code 2, hand the serial to the reconnect schedule in [`crate::reconnect`].

use crate::error::{Error, Result};
use crate::scrcpy::{ScrcpyConfig, resolve_binary};
use crate::state::MirrorSession;
use crate::{Core, CoreEvent};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};

/// The full argv for a config, as shown in the live command preview.
pub fn preview_command(config: &ScrcpyConfig) -> Vec<String> {
    let mut argv = vec!["scrcpy".to_string()];
    argv.extend(session_args(config));
    argv
}

/// `-s <serial>` (when set) followed by the config's flags.
fn session_args(config: &ScrcpyConfig) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(serial) = config.serial.as_deref().filter(|s| !s.is_empty()) {
        args.push("-s".into());
        args.push(serial.to_string());
    }
    args.extend(config.to_args());
    args
}

/// Quote one argument for display in a shell-pasteable command line.
pub fn quote_arg(arg: &str) -> String {
    if arg.is_empty() || arg.contains(char::is_whitespace) || arg.contains('"') {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

/// [`preview_command`] as one shell-pasteable line.
pub fn preview_command_line(config: &ScrcpyConfig) -> String {
    preview_command(config).iter().map(|a| quote_arg(a)).collect::<Vec<_>>().join(" ")
}

pub(crate) fn stream_lines<R>(core: Core, source: String, reader: R)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            core.emit(CoreEvent::Log { source: source.clone(), line });
        }
    });
}

/// Poll the tracked child until it exits (or is replaced / removed), then emit
/// `MirrorExit` + `MirrorStatus { running: false }`. Polling (250 ms) instead
/// of `child.wait()` because the `Child` lives inside the state map so `stop`
/// can kill it; the lock is never held across an await.
fn spawn_exit_watcher(core: Core, serial: String, generation: u64) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let outcome = {
                let Ok(mut map) = core.state().sessions.lock() else { return };
                match map.get_mut(&serial) {
                    // Replaced by a newer session for the same serial: stand down.
                    Some(s) if s.generation != generation => return,
                    Some(s) => match s.child.try_wait() {
                        Ok(Some(status)) => {
                            map.remove(&serial);
                            Some(status.code())
                        }
                        Ok(None) => None,
                        Err(_) => {
                            map.remove(&serial);
                            Some(None)
                        }
                    },
                    // Removed by `stop`: it already emitted "stopped".
                    None => return,
                }
            };
            if let Some(code) = outcome {
                tracing::info!(serial, ?code, "scrcpy exited");
                core.emit(CoreEvent::MirrorExit { serial: serial.clone(), code });
                core.emit(CoreEvent::MirrorStatus { serial: serial.clone(), running: false });
                return;
            }
        }
    });
}

/// Launch a scrcpy session for `config` and stream its output as
/// [`CoreEvent::Log`]. Tracks the child keyed by serial so several devices can
/// run in parallel. Must run on the core runtime ([`Core::spawn`]).
/// [`crate::process::tie_to_app`] for a tokio child (its handle is gone once it exited).
pub(crate) fn tie_child(child: &tokio::process::Child) {
    #[cfg(windows)]
    if let Some(raw) = child.raw_handle() {
        struct Raw(std::os::windows::io::RawHandle);
        impl std::os::windows::io::AsRawHandle for Raw {
            fn as_raw_handle(&self) -> std::os::windows::io::RawHandle {
                self.0
            }
        }
        crate::process::tie_to_app(&Raw(raw));
    }
    #[cfg(not(windows))]
    let _ = child;
}

pub async fn start(core: &Core, config: ScrcpyConfig) -> Result<()> {
    let bin = resolve_binary("scrcpy", None).ok_or(Error::BinaryNotFound)?;
    let serial = config.serial.clone().unwrap_or_default();
    let args = session_args(&config);
    tracing::debug!(?args, "spawning scrcpy");

    let mut child = crate::process::scrcpy_command(&bin.display().to_string())
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    tie_child(&child);

    if let Some(stdout) = child.stdout.take() {
        stream_lines(core.clone(), serial.clone(), stdout);
    }
    if let Some(stderr) = child.stderr.take() {
        stream_lines(core.clone(), serial.clone(), stderr);
    }

    let generation = core.state().next_generation();
    // Replace (and kill) any previous session for this serial.
    let previous = core
        .state()
        .sessions
        .lock()
        .map_err(|_| Error::other("session table is poisoned"))?
        .insert(serial.clone(), MirrorSession { child, generation });
    if let Some(mut old) = previous {
        let _ = old.child.start_kill();
    }

    spawn_exit_watcher(core.clone(), serial.clone(), generation);
    core.emit(CoreEvent::MirrorStatus { serial, running: true });
    Ok(())
}

/// Stop a running session. A serial with no session is not an error.
pub fn stop(core: &Core, serial: &str) {
    let session = core.state().sessions.lock().ok().and_then(|mut map| map.remove(serial));
    if let Some(mut session) = session {
        let _ = session.child.start_kill();
    }
    core.emit(CoreEvent::MirrorStatus { serial: serial.to_string(), running: false });
}

/// Stop every mirror session. Returns how many were running.
pub fn stop_all(core: &Core) -> usize {
    let serials = core.state().running_serials();
    for serial in &serials {
        stop(core, serial);
    }
    serials.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_puts_serial_first() {
        let mut config = ScrcpyConfig::default();
        config.serial = Some("R58M".into());
        config.video.max_size = Some(1080);
        assert_eq!(preview_command(&config), vec!["scrcpy", "-s", "R58M", "--max-size=1080"]);
    }

    #[test]
    fn preview_line_quotes_spaces() {
        let mut config = ScrcpyConfig::default();
        config.window.title = Some("My Phone".into());
        assert_eq!(preview_command_line(&config), "scrcpy \"--window-title=My Phone\"");
    }
}
