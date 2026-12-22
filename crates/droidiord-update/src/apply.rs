//! Put a staged build in place: the helper side of "Restart to update".
//!
//! The running app cannot overwrite its own executable (Windows locks it), so
//! it copies itself to `<updates>/helper/`, starts that copy with
//! `--apply-update …` and quits. The helper waits for the app's process to
//! end, moves the installed files that the new build replaces into
//! `.previous/`, copies the new files in, starts the new app and watches it
//! for [`START_WATCH`]. If the new app fails to start (exits non-zero within
//! the watch), the previous files come back and the old app is started. The
//! outcome is written to `<updates>/last-update.json` for the next start.

use crate::platform::{exe_name, spawn_detached, wait_for_exit};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a freshly installed app must survive to count as started.
pub const START_WATCH: Duration = Duration::from_secs(15);
/// How long the helper waits for the old app to quit.
pub const QUIT_WAIT: Duration = Duration::from_secs(60);
/// The flag that switches the executable into helper mode.
pub const APPLY_FLAG: &str = "--apply-update";
/// Name of the folder holding replaced files, inside the install folder.
pub const PREVIOUS_DIR: &str = ".previous";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyPlan {
    pub staged: PathBuf,
    pub install: PathBuf,
    /// Process to wait for (the app that asked for the update).
    pub wait_pid: Option<u32>,
    /// Where to write the outcome.
    pub outcome: PathBuf,
    /// Arguments for the relaunched app.
    pub relaunch_args: Vec<String>,
}

impl ApplyPlan {
    pub fn to_args(&self) -> Vec<String> {
        let mut args = vec![
            APPLY_FLAG.to_string(),
            "--staged".into(),
            self.staged.display().to_string(),
            "--install".into(),
            self.install.display().to_string(),
            "--outcome".into(),
            self.outcome.display().to_string(),
        ];
        if let Some(pid) = self.wait_pid {
            args.extend(["--wait".into(), pid.to_string()]);
        }
        args.push("--".into());
        args.extend(self.relaunch_args.iter().cloned());
        args
    }

    /// Parse helper-mode arguments (without the program name). `None` when
    /// [`APPLY_FLAG`] is absent.
    pub fn from_args(args: &[String]) -> Option<Result<Self>> {
        if args.first().map(String::as_str) != Some(APPLY_FLAG) {
            return None;
        }
        let mut staged = None;
        let mut install = None;
        let mut outcome = None;
        let mut wait_pid = None;
        let mut relaunch_args = Vec::new();
        let mut iter = args[1..].iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--staged" => staged = iter.next().map(PathBuf::from),
                "--install" => install = iter.next().map(PathBuf::from),
                "--outcome" => outcome = iter.next().map(PathBuf::from),
                "--wait" => wait_pid = iter.next().and_then(|p| p.parse().ok()),
                "--" => {
                    relaunch_args = iter.by_ref().cloned().collect();
                }
                other => return Some(Err(Error::Other(format!("unknown helper argument {other}")))),
            }
        }
        Some(match (staged, install, outcome) {
            (Some(staged), Some(install), Some(outcome)) => {
                Ok(Self { staged, install, wait_pid, outcome, relaunch_args })
            }
            _ => Err(Error::Other("--staged, --install and --outcome are required".into())),
        })
    }
}

/// What happened, for the next start to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub ok: bool,
    pub message: String,
    /// Unix seconds.
    pub at: i64,
}

impl Outcome {
    pub fn write(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, serde_json::to_vec_pretty(self).unwrap_or_default());
    }

    /// Read and delete the outcome file.
    pub fn take(path: &Path) -> Option<Self> {
        let json = std::fs::read_to_string(path).ok()?;
        let _ = std::fs::remove_file(path);
        serde_json::from_str(&json).ok()
    }
}

/// Files `swap_in` replaced or added, to undo it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SwapRecord {
    /// Relative paths moved into `.previous/`.
    pub moved_aside: Vec<PathBuf>,
    /// Relative paths that did not exist before.
    pub added: Vec<PathBuf>,
}

fn staged_files(staged: &Path) -> Result<Vec<PathBuf>> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                walk(root, &path, out)?;
            } else if path.file_name().is_some_and(|n| n != "staged.json")
                && let Ok(relative) = path.strip_prefix(root)
            {
                out.push(relative.to_path_buf());
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(staged, staged, &mut out)?;
    Ok(out)
}

/// Copy the staged files into `install`, moving each file they replace to
/// `install/.previous/` first.
pub fn swap_in(staged: &Path, install: &Path) -> Result<SwapRecord> {
    let previous = install.join(PREVIOUS_DIR);
    let _ = std::fs::remove_dir_all(&previous);
    let mut record = SwapRecord::default();
    for relative in staged_files(staged)? {
        let target = install.join(&relative);
        if target.exists() {
            let aside = previous.join(&relative);
            if let Some(parent) = aside.parent() {
                std::fs::create_dir_all(parent)?;
            }
            if let Err(e) = std::fs::rename(&target, &aside) {
                roll_back(install, &record);
                return Err(e.into());
            }
            record.moved_aside.push(relative.clone());
        } else {
            record.added.push(relative.clone());
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Err(e) = std::fs::copy(staged.join(&relative), &target) {
            roll_back(install, &record);
            return Err(e.into());
        }
    }
    Ok(record)
}

/// Undo [`swap_in`]: remove added files, bring replaced ones back.
pub fn roll_back(install: &Path, record: &SwapRecord) {
    for relative in &record.added {
        let _ = std::fs::remove_file(install.join(relative));
    }
    for relative in &record.moved_aside {
        let target = install.join(relative);
        let _ = std::fs::remove_file(&target);
        let _ = std::fs::rename(install.join(PREVIOUS_DIR).join(relative), &target);
    }
}

/// Start the installed app and watch it. `Ok(true)` when it is still running
/// (or exited cleanly) after [`START_WATCH`].
fn start_and_watch(exe: &Path, args: &[String], watch: Duration) -> Result<bool> {
    let mut child = std::process::Command::new(exe).args(args).spawn()?;
    let deadline = Instant::now() + watch;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(true)
}

/// Run the helper: wait, swap, start, watch, roll back on failure. Never
/// panics; the outcome is written either way.
pub fn run(plan: &ApplyPlan) -> Outcome {
    let now = || chrono::Utc::now().timestamp();
    let outcome = |ok: bool, message: String| {
        let outcome = Outcome { ok, message, at: now() };
        outcome.write(&plan.outcome);
        outcome
    };

    if let Some(pid) = plan.wait_pid
        && !wait_for_exit(pid, QUIT_WAIT)
    {
        return outcome(false, format!("The update was not applied: {} did not quit within a minute.", brand::NAME));
    }
    // Windows may hold the exe for a moment after the process ends.
    std::thread::sleep(Duration::from_millis(300));

    let record = match swap_in(&plan.staged, &plan.install) {
        Ok(record) => record,
        Err(e) => return outcome(false, format!("The update was not applied: {e}")),
    };

    let exe = plan.install.join(brand::exe_file());
    match start_and_watch(&exe, &plan.relaunch_args, START_WATCH) {
        Ok(true) => outcome(true, format!("{} was updated.", brand::NAME)),
        Ok(false) | Err(_) => {
            roll_back(&plan.install, &record);
            let _ = spawn_detached(&exe, &plan.relaunch_args);
            outcome(false, "The new version failed to start, so the previous version was restored.".into())
        }
    }
}

/// From the running app: copy this executable to `<updates>/helper/`, start it
/// in helper mode with `plan`, and return. The caller quits right after.
pub fn launch_helper(updates: &Path, plan: &ApplyPlan) -> Result<()> {
    let current = std::env::current_exe()?;
    let helper_dir = updates.join("helper");
    std::fs::create_dir_all(&helper_dir)?;
    let helper = helper_dir.join(exe_name(&format!("{}-update-helper", brand::SLUG)));
    std::fs::copy(&current, &helper)?;
    spawn_detached(&helper, &plan.to_args())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("droidiord-apply-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn plan_arguments_round_trip() {
        let plan = ApplyPlan {
            staged: PathBuf::from("C:/s"),
            install: PathBuf::from("C:/i"),
            wait_pid: Some(42),
            outcome: PathBuf::from("C:/o.json"),
            relaunch_args: vec!["--updated".into()],
        };
        let parsed = ApplyPlan::from_args(&plan.to_args()).unwrap().unwrap();
        assert_eq!(parsed, plan);
        assert!(ApplyPlan::from_args(&["--other".into()]).is_none());
        assert!(ApplyPlan::from_args(&[APPLY_FLAG.into()]).unwrap().is_err());
    }

    #[test]
    fn swap_then_roll_back_restores_the_install() {
        let staged = temp("staged");
        let install = temp("install");
        std::fs::write(staged.join("droidiord.exe"), b"new").unwrap();
        std::fs::write(staged.join("NEW.txt"), b"added").unwrap();
        std::fs::write(staged.join("staged.json"), b"{}").unwrap();
        std::fs::write(install.join("droidiord.exe"), b"old").unwrap();
        std::fs::write(install.join("keep.txt"), b"user file").unwrap();

        let record = swap_in(&staged, &install).unwrap();
        assert_eq!(std::fs::read(install.join("droidiord.exe")).unwrap(), b"new");
        assert!(install.join("NEW.txt").exists());
        assert!(!install.join("staged.json").exists());
        assert_eq!(std::fs::read(install.join(PREVIOUS_DIR).join("droidiord.exe")).unwrap(), b"old");

        roll_back(&install, &record);
        assert_eq!(std::fs::read(install.join("droidiord.exe")).unwrap(), b"old");
        assert!(!install.join("NEW.txt").exists());
        assert_eq!(std::fs::read(install.join("keep.txt")).unwrap(), b"user file");
        let _ = std::fs::remove_dir_all(&staged);
        let _ = std::fs::remove_dir_all(&install);
    }

    #[test]
    fn outcomes_are_read_once() {
        let dir = temp("outcome");
        let path = dir.join("last-update.json");
        Outcome { ok: true, message: "done".into(), at: 1 }.write(&path);
        assert_eq!(Outcome::take(&path).map(|o| o.ok), Some(true));
        assert!(Outcome::take(&path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
