//! Browse the phone's storage over adb (`ls -la`), no app on the phone needed.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::AsyncReadExt as _;

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Dir,
    File,
    /// A symbolic link and its target as `ls` prints it.
    Link(String),
    /// Devices, sockets, pipes.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    /// `YYYY-MM-DD HH:MM` in the phone's local time.
    pub modified: String,
}

/// Lists `dir` on the device, directories first, then by name (case-insensitive).
pub async fn list_dir(serial: &str, dir: &str) -> Result<Vec<RemoteEntry>> {
    // The trailing slash lists the target of a link to a directory (`/sdcard`).
    let path = if dir.ends_with('/') { dir.to_string() } else { format!("{dir}/") };
    let adb = crate::adb::require_adb()?;
    let command = format!("ls -la -- {}", sh_quote(&path));
    let output = crate::process::tokio_command(&adb).args(["-s", serial, "shell", &command]).output().await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut entries = parse_ls(&stdout);
    if !output.status.success() && entries.is_empty() {
        let combined = crate::adb::combined_output(&output);
        return Err(Error::Other(if combined.is_empty() { format!("could not list {dir}") } else { combined }));
    }
    entries.sort_by(|a, b| {
        let dir_first = |e: &RemoteEntry| e.kind != EntryKind::Dir;
        dir_first(a).cmp(&dir_first(b)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Sanitizes a remote filename for safe local saving on Windows, macOS, and Linux.
/// Strips path separators, control chars, Windows-illegal chars, trailing dots/spaces,
/// and prefixes Windows reserved device names (`CON`, `NUL`, `COM1`..`9`, `LPT1`..`9`).
pub fn sanitize_local_filename(raw: &str) -> String {
    let mut cleaned: String =
        raw.chars()
            .map(|c| {
                if c.is_control() || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*') {
                    '_'
                } else {
                    c
                }
            })
            .collect();
    // Collapse any Windows-style traversal remnants and trim leading/trailing spaces & trailing dots.
    cleaned = cleaned.trim_start_matches(' ').trim_end_matches([' ', '.']).to_string();
    if cleaned.is_empty()
        || cleaned == "."
        || cleaned == ".."
        || (cleaned.chars().all(|c| c == '_') && !raw.contains('_'))
    {
        return "phone-file".to_string();
    }
    let stem = cleaned.split('.').next().unwrap_or(&cleaned);
    let upper = stem.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved { format!("_{cleaned}") } else { cleaned }
}

/// Returns `true` for image, video, or audio filenames that Android's MediaStore indexes.
pub fn is_media_filename(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some(
            "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "gif"
                | "heic"
                | "bmp"
                | "mp4"
                | "mkv"
                | "webm"
                | "mov"
                | "mp3"
                | "wav"
                | "flac"
                | "ogg"
                | "m4a"
                | "aac"
                | "opus"
        )
    )
}

/// Triggers Android's media scanner for a pushed file when no scrcpy control socket is open.
pub async fn scan_media_file(serial: &str, remote_path: &str) -> Result<()> {
    let uri = format!("file://{remote_path}");
    let command = format!("am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d {}", sh_quote(&uri));
    crate::device::run_shell(serial, &command).await.map(drop)
}

/// Copies `remote` (a file or a whole folder) into `local_dir` with `adb pull`.
/// Never overwrites: a taken name becomes `name (1).ext`. Returns the local path.
pub async fn pull(serial: &str, remote: &str, local_dir: &Path) -> Result<PathBuf> {
    let raw = remote.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("phone-file");
    let name = sanitize_local_filename(raw);
    let local = free_path(local_dir, &name);
    if local.parent() != Some(local_dir) {
        return Err(Error::Other(format!("refusing unsafe pull target for {raw:?}")));
    }
    crate::device::adb_checked(serial, &["pull", remote, &local.to_string_lossy()]).await?;
    Ok(local)
}

/// Shared between a running [`push_tracked`] and the UI.
#[derive(Debug, Default)]
pub struct PushProgress {
    /// Bytes to copy; 0 until the PC side has been measured.
    pub total: AtomicU64,
    /// Bytes that have arrived on the phone so far.
    pub sent: AtomicU64,
    /// Set to stop the copy.
    pub cancel: AtomicBool,
}

impl PushProgress {
    /// Percent done, held below 100 until the copy has finished.
    pub fn percent(&self) -> u8 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0;
        }
        (self.sent.load(Ordering::Relaxed).min(total) * 99 / total) as u8
    }
}

/// How often a running push checks the size on the phone.
const PUSH_POLL: Duration = Duration::from_millis(700);
/// How often a running push checks the cancel switch (never blocked by `remote_size`).
const CANCEL_POLL: Duration = Duration::from_millis(150);

/// Copies a PC file or folder into `dir` on the device with `adb push`, updating `progress`.
/// Returns `false` when cancelled. adb prints no progress when its output is not a terminal,
/// so the size that has arrived on the phone is polled instead. A cancelled or failed copy is
/// removed if it was not on the phone before; one that replaced or merged into an existing entry stays.
pub async fn push_tracked(serial: &str, local: &Path, dir: &str, progress: &PushProgress) -> Result<bool> {
    if !dir.starts_with('/') {
        return Err(Error::Other(format!("invalid remote folder: {dir}")));
    }
    let name = local.file_name().ok_or_else(|| Error::other("nothing to copy"))?.to_string_lossy().to_string();
    let target = join(dir, &name);
    let measured = local.to_path_buf();
    let total = tokio::task::spawn_blocking(move || local_size(&measured)).await.unwrap_or(0);
    progress.total.store(total, Ordering::Relaxed);
    let before = remote_size(serial, &target).await;
    // adb replaces a file from the start, but a folder merges into what is already there.
    let baseline = match before {
        Ok(Some(size)) if local.is_dir() => size,
        _ => 0,
    };
    let result = run_push(serial, local, dir, &target, baseline, progress).await;
    match &result {
        Ok(true) => progress.sent.store(total, Ordering::Relaxed),
        Ok(false) | Err(_) if matches!(before, Ok(None)) => {
            // Only what this copy created; a failed probe keeps everything.
            let _ = delete(serial, &target).await;
        }
        _ => {}
    }
    result
}

async fn run_push(
    serial: &str,
    local: &Path,
    dir: &str,
    target: &str,
    baseline: u64,
    progress: &PushProgress,
) -> Result<bool> {
    let adb = crate::adb::require_adb()?;
    let mut child = crate::process::tokio_command(&adb)
        .args(["-s", serial, "push"])
        .arg(local)
        .arg(format!("{}/", dir.trim_end_matches('/')))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let mut out_text = String::new();
    let mut err_text = String::new();
    let mut cancel_tick = tokio::time::interval(CANCEL_POLL);
    let mut size_tick = tokio::time::interval(PUSH_POLL);
    let mut probe_task: Option<tokio::task::JoinHandle<Option<u64>>> = None;

    let status = {
        let mut done = Box::pin(async {
            let read_out = async {
                if let Some(mut pipe) = stdout {
                    let _ = pipe.read_to_string(&mut out_text).await;
                }
            };
            let read_err = async {
                if let Some(mut pipe) = stderr {
                    let _ = pipe.read_to_string(&mut err_text).await;
                }
            };
            tokio::join!(read_out, read_err);
            child.wait().await
        });
        loop {
            tokio::select! {
                status = &mut done => break Some(status?),
                _ = cancel_tick.tick() => {
                    if progress.cancel.load(Ordering::Relaxed) {
                        break None;
                    }
                    if probe_task.as_ref().is_some_and(tokio::task::JoinHandle::is_finished)
                        && let Some(task) = probe_task.take()
                        && let Ok(Some(size)) = task.await
                    {
                        progress.sent.store(size.saturating_sub(baseline), Ordering::Relaxed);
                    }
                }
                _ = size_tick.tick() => {
                    if probe_task.is_none() {
                        let s = serial.to_string();
                        let t = target.to_string();
                        probe_task = Some(tokio::spawn(async move {
                            remote_size(&s, &t).await.ok().flatten()
                        }));
                    }
                }
            }
        }
    };
    if let Some(task) = probe_task.take() {
        task.abort();
    }
    let Some(status) = status else {
        let _ = child.kill().await;
        return Ok(false);
    };
    if status.success() {
        Ok(true)
    } else {
        let out = out_text.trim();
        let err = err_text.trim();
        let msg = if err.is_empty() {
            out.to_string()
        } else if out.is_empty() {
            err.to_string()
        } else {
            format!("{out}\n{err}")
        };
        Err(Error::Other(msg))
    }
}

/// Total bytes of the files at `path` on the device; `Ok(None)` when nothing is there,
/// `Err` when adb could not tell.
async fn remote_size(serial: &str, path: &str) -> Result<Option<u64>> {
    if !path.starts_with('/') {
        return Err(Error::Other(format!("invalid remote path: {path}")));
    }
    let path = sh_quote(path);
    // `true`: an unreadable subfolder makes `find` fail, but the sizes it printed still count.
    let script = format!("if [ -e {path} ]; then echo here; find {path} -type f -exec stat -c %s {{}} +; fi; true");
    Ok(parse_sizes(&crate::device::run_shell(serial, &script).await?))
}

/// `here` then one size per line, as the probe in [`remote_size`] prints them.
fn parse_sizes(output: &str) -> Option<u64> {
    let mut lines = output.lines().map(str::trim);
    lines.next().filter(|l| *l == "here")?;
    Some(lines.filter_map(|l| l.parse::<u64>().ok()).sum())
}

/// Bytes of a PC file, or of every file under a folder. Unreadable entries count as 0.
fn local_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path).map(|dir| dir.flatten().map(|e| local_size(&e.path())).sum()).unwrap_or(0)
}

/// Deletes `path` on the device, a whole folder included. Refuses `/` and top-level
/// folders such as `/sdcard`, so a bad path can never empty the phone's storage.
pub async fn delete(serial: &str, path: &str) -> Result<()> {
    let parts: Vec<_> = path.split('/').filter(|p| !p.is_empty()).collect();
    if !path.starts_with('/') || parts.len() < 2 || parts.iter().any(|p| *p == "." || *p == "..") {
        return Err(Error::Other(format!("refusing to delete {path}")));
    }
    crate::device::run_shell(serial, &format!("rm -rf -- {}", sh_quote(path))).await.map(drop)
}

/// Renames `path` to `new_name` in the same folder; never replaces an existing entry.
/// Returns the new path.
pub async fn rename(serial: &str, path: &str, new_name: &str) -> Result<String> {
    if !path.starts_with('/') {
        return Err(Error::Other(format!("invalid path: {path}")));
    }
    let to = join(&parent(path), check_name(new_name)?);
    let case_only = path.eq_ignore_ascii_case(&to) && path != to;
    let script = if case_only {
        format!("mv -- {} {}", sh_quote(path), sh_quote(&to))
    } else {
        format!(
            "if [ -e {to} ] || [ -L {to} ]; then echo taken; exit 1; fi; mv -- {} {to}",
            sh_quote(path),
            to = sh_quote(&to)
        )
    };
    taken_as_error(crate::device::run_shell(serial, &script).await, new_name)?;
    Ok(to)
}

/// Creates the folder `name` inside `dir`. Returns its path.
pub async fn make_dir(serial: &str, dir: &str, name: &str) -> Result<String> {
    if !dir.starts_with('/') {
        return Err(Error::Other(format!("invalid folder: {dir}")));
    }
    let path = join(dir, check_name(name)?);
    let script = format!(
        "if [ -e {path} ] || [ -L {path} ]; then echo taken; exit 1; fi; mkdir -- {path}",
        path = sh_quote(&path)
    );
    taken_as_error(crate::device::run_shell(serial, &script).await, name)?;
    Ok(path)
}

/// A single file or folder name: not empty, no `/`, not `.` or `..`. Trims spaces.
fn check_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name == "." || name == ".." {
        return Err(Error::Other(format!("\"{name}\" is not a valid name")));
    }
    Ok(name)
}

fn taken_as_error(result: Result<String>, name: &str) -> Result<()> {
    match result {
        Err(Error::Other(out)) if out.trim() == "taken" => {
            Err(Error::Other(format!("{} already exists in this folder", name.trim())))
        }
        other => other.map(drop),
    }
}

pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    std::iter::once(dir.join(name))
        .chain((1..).map(|n| dir.join(format!("{stem} ({n}){ext}"))))
        .find(|p| p.symlink_metadata().is_err())
        .expect("an unbounded range always finds a free name")
}

/// `1.5 MB`-style size for listings (1024 steps).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

/// `dir/name` with one slash between them.
pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// The folder above `dir`; `/` stays `/`.
pub fn parent(dir: &str) -> String {
    match dir.trim_end_matches('/').rsplit_once('/') {
        Some((up, _)) if !up.is_empty() => up.to_string(),
        _ => "/".to_string(),
    }
}

/// `(label, path)` for each folder from `/` down to `dir`, for a breadcrumb bar.
pub fn crumbs(dir: &str) -> Vec<(String, String)> {
    let mut out = vec![("/".to_string(), "/".to_string())];
    for part in dir.split('/').filter(|p| !p.is_empty()) {
        let path = join(&out[out.len() - 1].1, part);
        out.push((part.to_string(), path));
    }
    out
}

/// One argument for the device's `sh`, in single quotes.
pub fn sh_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

/// Parses toybox `ls -la` output of one directory. Skips `total`, `.`, `..`,
/// error lines and anything else that is not an entry.
pub fn parse_ls(output: &str) -> Vec<RemoteEntry> {
    output.lines().filter_map(parse_line).filter(|e| e.name != "." && e.name != "..").collect()
}

fn parse_line(line: &str) -> Option<RemoteEntry> {
    // perms links owner group size date time name: the name is the rest, spaces included.
    // Character/block devices print `major, minor` in place of size.
    let mut rest = line.trim_end_matches('\r');
    let mut fields = Vec::with_capacity(7);
    for i in 0..7 {
        rest = rest.trim_start();
        let end = rest.find(' ')?;
        let field = &rest[..end];
        rest = &rest[end..];
        if i == 4 && field.ends_with(',') {
            rest = rest.trim_start();
            let minor_end = rest.find(' ')?;
            rest = &rest[minor_end..];
            fields.push("0");
        } else {
            fields.push(field);
        }
    }
    let name = rest.strip_prefix(' ')?;
    let perms = fields[0];
    if perms.len() < 10 || name.is_empty() {
        return None;
    }
    let size = fields[4].parse().ok()?;
    let (name, kind) = match perms.as_bytes()[0] {
        b'd' => (name.to_string(), EntryKind::Dir),
        b'-' => (name.to_string(), EntryKind::File),
        b'l' => match name.split_once(" -> ") {
            Some((name, target)) => (name.to_string(), EntryKind::Link(target.to_string())),
            None => (name.to_string(), EntryKind::Link(String::new())),
        },
        b'c' | b'b' | b's' | b'p' => (name.to_string(), EntryKind::Other),
        _ => return None,
    };
    Some(RemoteEntry { name, kind, size, modified: format!("{} {}", fields[5], fields[6]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    // From an Android 15 emulator, plus a name with spaces and a link.
    const LS: &str = "total 104
drwxrws--- 2 u0_a206  media_rw 4096 2026-12-22 01:42 .
drwxrws--x 5 media_rw media_rw 4096 2026-12-22 01:42 ..
drwxrws--- 2 u0_a206  media_rw 4096 2026-12-22 01:42 Alarms
-rw-rw---- 1 u0_a206  media_rw 1048576 2026-12-21 23:10 My Holiday  photo.jpg
lrwxrwxrwx 1 root     root          21 2009-01-01 00:00 sdcard -> /storage/self/primary
ls: /sdcard/missing: No such file or directory
";

    #[test]
    fn parses_entries_and_keeps_spaces_in_names() {
        let entries = parse_ls(LS);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "Alarms");
        assert_eq!(entries[0].kind, EntryKind::Dir);
        assert_eq!(entries[1].name, "My Holiday  photo.jpg");
        assert_eq!(entries[1].size, 1_048_576);
        assert_eq!(entries[1].modified, "2026-12-21 23:10");
        assert_eq!(entries[2].kind, EntryKind::Link("/storage/self/primary".into()));
        assert_eq!(entries[2].name, "sdcard");
    }

    #[test]
    fn quotes_for_sh() {
        assert_eq!(sh_quote("/sdcard/it's here"), r"'/sdcard/it'\''s here'");
    }

    #[test]
    fn joins_and_goes_up() {
        assert_eq!(join("/sdcard/", "DCIM"), "/sdcard/DCIM");
        assert_eq!(join("/", "sdcard"), "/sdcard");
        assert_eq!(parent("/sdcard/DCIM/"), "/sdcard");
        assert_eq!(parent("/sdcard"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(1_048_576), "1.0 MB");
        let labels: Vec<_> =
            crumbs("/sdcard/DCIM/").into_iter().map(|(label, path)| format!("{label}={path}")).collect();
        assert_eq!(labels, ["/=/", "sdcard=/sdcard", "DCIM=/sdcard/DCIM"]);
    }

    #[test]
    fn checks_names_and_delete_targets() {
        assert_eq!(check_name("  Holiday 2026 ").unwrap(), "Holiday 2026");
        for bad in ["", "  ", ".", "..", "a/b"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        // Refused before adb is ever asked, so no device is needed.
        for bad in ["/", "/sdcard", "/sdcard/", "/sdcard/..", "/sdcard/./x/..", ""] {
            assert!(rt.block_on(delete("none", bad)).unwrap_err().to_string().starts_with("refusing"), "{bad:?}");
        }
        let taken = taken_as_error(Err(Error::Other("taken\n".into())), "a ");
        assert_eq!(taken.unwrap_err().to_string(), "a already exists in this folder");
    }

    #[test]
    fn push_progress_reads_the_phone_probe() {
        assert_eq!(parse_sizes(""), None);
        assert_eq!(parse_sizes("here\n"), Some(0));
        assert_eq!(parse_sizes("here\r\n1048576\r\nfind: ./x: Permission denied\n24\n"), Some(1_048_600));
        let progress = PushProgress::default();
        assert_eq!(progress.percent(), 0);
        progress.total.store(200, Ordering::Relaxed);
        progress.sent.store(100, Ordering::Relaxed);
        assert_eq!(progress.percent(), 49);
        progress.sent.store(500, Ordering::Relaxed);
        assert_eq!(progress.percent(), 99);

        let dir = std::env::temp_dir().join(format!("files-local-size-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a"), [0u8; 10]).unwrap();
        std::fs::write(dir.join("sub").join("b"), [0u8; 5]).unwrap();
        assert_eq!(local_size(&dir), 15);
        assert_eq!(local_size(&dir.join("a")), 10);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pull_target_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("files-free-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), dir.join("a.jpg"));
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        std::fs::write(dir.join(".nomedia"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), dir.join("a (1).jpg"));
        assert_eq!(free_path(&dir, ".nomedia"), dir.join(".nomedia (1)"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recognizes_media_filenames() {
        for name in ["photo.PNG", "clip.mp4", "song.flac", "shot.webp", "memo.m4a"] {
            assert!(is_media_filename(name), "{name}");
        }
        for name in ["notes.txt", "app.apk", "archive.zip", "noext"] {
            assert!(!is_media_filename(name), "{name}");
        }
    }

    #[test]
    fn sanitizes_local_filenames_and_parses_device_nodes() {
        assert_eq!(sanitize_local_filename("../../etc/passwd"), ".._.._etc_passwd");
        assert_eq!(sanitize_local_filename("a\\b\\c.txt"), "a_b_c.txt");
        assert_eq!(sanitize_local_filename("a\0b"), "a_b");
        assert_eq!(sanitize_local_filename("CON"), "_CON");
        assert_eq!(sanitize_local_filename("NUL.txt"), "_NUL.txt");
        assert_eq!(sanitize_local_filename(""), "phone-file");
        assert_eq!(sanitize_local_filename(".."), "phone-file");
        assert_eq!(sanitize_local_filename("."), "phone-file");

        let dev_ls = "crw-rw-rw- 1 root root 1, 3 2026-12-22 01:42 null\n\
                      brw------- 1 root root 8, 1 2026-12-22 01:42 sda1\n";
        let entries = parse_ls(dev_ls);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "null");
        assert_eq!(entries[0].kind, EntryKind::Other);
        assert_eq!(entries[1].name, "sda1");
        assert_eq!(entries[1].kind, EntryKind::Other);
    }
}
