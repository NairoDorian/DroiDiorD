//! Install DroiDiorD for the current user, with no administrator rights:
//! `%LOCALAPPDATA%\Programs\DroiDiorD` on Windows, plus a Start menu shortcut
//! and an entry in Settings › Apps (so it can be uninstalled like any app).
//! Elsewhere: `~/.local/share/DroiDiorD` (Linux) or `~/Applications/DroiDiorD`.
//!
//! Every update path ends here too: an installed copy is what the updater swaps.

use crate::{BuildFacts, Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Written next to the installed executable; its presence means "installed".
pub const RECORD_FILE: &str = "install.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRecord {
    pub version: String,
    pub lane: String,
    pub commit: String,
    /// Unix seconds.
    pub installed_at: i64,
}

/// The per-user install folder. `{ENV_PREFIX}_INSTALL_DIR` overrides it (tests).
pub fn default_install_dir() -> PathBuf {
    if let Ok(dir) = std::env::var(brand::env("INSTALL_DIR"))
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    let base = directories::BaseDirs::new();
    if cfg!(windows) {
        base.map(|b| b.data_local_dir().join("Programs").join(brand::NAME))
    } else if cfg!(target_os = "macos") {
        base.map(|b| b.home_dir().join("Applications").join(brand::NAME))
    } else {
        base.map(|b| b.data_local_dir().join(brand::NAME))
    }
    .unwrap_or_else(|| PathBuf::from(brand::NAME))
}

/// Whether `exe` runs from an installed copy.
pub fn is_installed(exe: &Path) -> bool {
    exe.parent().is_some_and(|dir| dir.join(RECORD_FILE).exists())
}

pub fn read_record(install: &Path) -> Option<InstallRecord> {
    serde_json::from_str(&std::fs::read_to_string(install.join(RECORD_FILE)).ok()?).ok()
}

/// Files of a build that belong in the install folder.
fn payload(source_dir: &Path) -> Vec<PathBuf> {
    let mut files = vec![PathBuf::from(brand::exe_file())];
    for extra in ["LICENSE", "LICENSE-APACHE", "NOTICE", "README.md", "THIRD-PARTY-LICENSES.md"] {
        if source_dir.join(extra).exists() {
            files.push(PathBuf::from(extra));
        }
    }
    let drivers_dir = source_dir.join("drivers");
    if let Ok(entries) = std::fs::read_dir(&drivers_dir) {
        let mut drivers: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("msi")))
            .filter_map(|p| p.file_name().map(|name| PathBuf::from("drivers").join(name)))
            .collect();
        drivers.sort();
        files.extend(drivers);
    }
    files
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let a = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let b = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    if cfg!(windows) { a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()) } else { a == b }
}

fn copy_payload(source_exe: &Path, source_dir: &Path, install: &Path) -> std::io::Result<()> {
    let previous = install.join(crate::apply::PREVIOUS_DIR);
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut added: Vec<PathBuf> = Vec::new();
    let copy_result = (|| -> std::io::Result<()> {
        for relative in payload(source_dir) {
            let from = if relative == Path::new(&brand::exe_file()) {
                source_exe.to_path_buf()
            } else {
                source_dir.join(&relative)
            };
            let to = install.join(&relative);
            if to.exists() {
                let mut aside = previous.join(&relative);
                if let Some(parent) = aside.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                if std::fs::remove_file(&aside).is_err() && aside.exists() {
                    aside =
                        install.join(format!("{}.{}", crate::apply::PREVIOUS_DIR, std::process::id())).join(&relative);
                    if let Some(parent) = aside.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                std::fs::rename(&to, &aside)?;
                moved.push((aside, to.clone()));
            } else {
                added.push(to.clone());
            }
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(&from, &to)?;
        }
        Ok(())
    })();
    if let Err(e) = copy_result {
        for path in added {
            let _ = std::fs::remove_file(path);
        }
        for (aside, to) in moved {
            let _ = std::fs::remove_file(&to);
            let _ = std::fs::rename(aside, to);
        }
        return Err(e);
    }
    Ok(())
}

/// Copy the running build into `install`, register it, and return the
/// installed executable. Installing over an existing copy keeps the replaced
/// files in `.previous/`.
pub fn install_from(source_exe: &Path, install: &Path, facts: &BuildFacts) -> Result<PathBuf> {
    let source_dir = source_exe.parent().ok_or_else(|| Error::Other("the executable has no folder".into()))?;
    std::fs::create_dir_all(install)?;
    if same_folder(source_dir, install) {
        return Err(Error::Other(format!("{} already runs from its install folder", brand::NAME)));
    }
    copy_payload(source_exe, source_dir, install)?;
    let record = InstallRecord {
        version: facts.version.clone(),
        lane: facts.lane.clone(),
        commit: facts.commit.clone(),
        installed_at: chrono::Utc::now().timestamp(),
    };
    std::fs::write(install.join(RECORD_FILE), serde_json::to_vec_pretty(&record).unwrap_or_default())?;
    let exe = install.join(brand::exe_file());
    register(&exe, &record);
    Ok(exe)
}

/// Refresh `install.json` and the OS Apps entry after a self-update boots successfully.
pub fn refresh_registration(exe: &Path, facts: &BuildFacts) -> Result<()> {
    let Some(install) = exe.parent() else {
        return Err(Error::Other("the executable has no folder".into()));
    };
    let record = InstallRecord {
        version: facts.version.clone(),
        lane: facts.lane.clone(),
        commit: facts.commit.clone(),
        installed_at: chrono::Utc::now().timestamp(),
    };
    std::fs::write(install.join(RECORD_FILE), serde_json::to_vec_pretty(&record).unwrap_or_default())?;
    register(exe, &record);
    Ok(())
}

/// The per-user "Installed apps" registry key.
#[cfg(windows)]
fn uninstall_key() -> String {
    format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", brand::NAME)
}

/// Start menu shortcut and the Settings › Apps entry (Windows). Failures are
/// logged, not fatal: the copy itself is what matters.
#[cfg(windows)]
fn register(exe: &Path, record: &InstallRecord) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    if let Some(dirs) = directories::BaseDirs::new() {
        let shortcut =
            dirs.data_dir().join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{}.lnk", brand::NAME));
        // Pass paths via environment variables instead of interpolating into PowerShell code
        // (avoids quote/Unicode-apostrophe injection).
        let (env_link, env_exe, env_work, env_desc) = (
            brand::env("INSTALL_LINK"),
            brand::env("INSTALL_EXE"),
            brand::env("INSTALL_DIR_WORK"),
            brand::env("INSTALL_DESC"),
        );
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:{env_link});\
             $s.TargetPath=$env:{env_exe};$s.WorkingDirectory=$env:{env_work};\
             $s.Description=$env:{env_desc};$s.Save()"
        );
        let work_dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env(&env_link, &shortcut)
            .env(&env_exe, exe)
            .env(&env_work, work_dir)
            .env(&env_desc, brand::NAME)
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        if !status.is_ok_and(|s| s.success()) {
            tracing::warn!("could not create the Start menu shortcut");
        }
    }

    let key = uninstall_key();
    let key = key.as_str();
    let install_dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let values = [
        ("DisplayName", brand::NAME.to_string()),
        ("DisplayVersion", format!("{} ({})", record.version, record.lane)),
        ("Publisher", brand::PUBLISHER.to_string()),
        ("DisplayIcon", exe.display().to_string()),
        ("InstallLocation", install_dir),
        ("UninstallString", format!("\"{}\" --uninstall", exe.display())),
    ];
    for (name, value) in values {
        let _ = std::process::Command::new("reg")
            .args(["add", key, "/v", name, "/t", "REG_SZ", "/d", &value, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    for name in ["NoModify", "NoRepair"] {
        let _ = std::process::Command::new("reg")
            .args(["add", key, "/v", name, "/t", "REG_DWORD", "/d", "1", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

#[cfg(not(windows))]
fn register(_exe: &Path, _record: &InstallRecord) {}

/// Remove the shortcut and the Apps entry, then delete the install folder
/// once this process has exited (it may be the installed exe itself).
///
/// Refuses any folder that is not an install: `--uninstall` run from a
/// portable copy in Downloads must not delete Downloads.
pub fn uninstall(install: &Path) -> Result<()> {
    check_uninstall_target(install)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Some(dirs) = directories::BaseDirs::new() {
            let _ = std::fs::remove_file(
                dirs.data_dir().join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{}.lnk", brand::NAME)),
            );
        }
        let _ = std::process::Command::new("reg")
            .args(["delete", uninstall_key().as_str(), "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        let (env_dir, env_pid) = (brand::env("UNINSTALL_DIR"), brand::env("UNINSTALL_PID"));
        let script = format!(
            "$p=[int]$env:{env_pid}; if ($p -gt 0) {{ Wait-Process -Id $p -Timeout 15 -ErrorAction SilentlyContinue }}; \
             for ($i=0; $i -lt 10; $i++) {{ \
               if (-not (Test-Path -LiteralPath $env:{env_dir})) {{ break }}; \
               Remove-Item -LiteralPath $env:{env_dir} -Recurse -Force -ErrorAction SilentlyContinue; \
               Start-Sleep -Milliseconds 300 \
             }}"
        );
        let install_str = install.display().to_string();
        let pid_str = std::process::id().to_string();
        let temp_dir = std::env::temp_dir();
        crate::platform::spawn_detached_in_with_env(
            Path::new("powershell"),
            &["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), script],
            Some(&temp_dir),
            &[(&env_dir, &install_str), (&env_pid, &pid_str)],
        )?;
    }
    #[cfg(not(windows))]
    {
        std::fs::remove_dir_all(install)?;
    }
    Ok(())
}

/// Only an absolute, non-root folder holding an install record may be deleted.
fn check_uninstall_target(install: &Path) -> Result<()> {
    if !install.is_absolute() || install.parent().is_none() {
        return Err(Error::Other(format!("refusing to uninstall from {}", install.display())));
    }
    if read_record(install).is_none() {
        return Err(Error::Other(format!(
            "{} is not an installed copy (no valid {RECORD_FILE}); nothing was removed",
            install.display()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstall_refuses_folders_without_a_record() {
        let dir = std::env::temp_dir().join(format!("{}-uninstall-guard-{}", brand::SLUG, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A portable copy: no record, so nothing may be deleted.
        assert!(check_uninstall_target(&dir).is_err());
        std::fs::write(dir.join(RECORD_FILE), "not json").unwrap();
        assert!(check_uninstall_target(&dir).is_err());
        let record = InstallRecord { version: "1".into(), lane: "dev".into(), commit: "x".into(), installed_at: 0 };
        std::fs::write(dir.join(RECORD_FILE), serde_json::to_string(&record).unwrap()).unwrap();
        assert!(check_uninstall_target(&dir).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(check_uninstall_target(Path::new("relative")).is_err());
        let root = if cfg!(windows) { Path::new(r"C:\") } else { Path::new("/") };
        assert!(check_uninstall_target(root).is_err());
    }

    #[test]
    fn the_override_folder_is_used() {
        // Only read the variable; never install into the real profile from tests.
        if std::env::var(brand::env("INSTALL_DIR")).is_ok() {
            assert!(!default_install_dir().as_os_str().is_empty());
        } else {
            assert!(default_install_dir().ends_with(brand::NAME));
        }
    }

    #[test]
    fn the_install_record_marks_an_installed_copy() {
        let dir = std::env::temp_dir().join(format!("{}-install-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(brand::exe_file());
        assert!(!is_installed(&exe));
        let record =
            InstallRecord { version: "0.1.0".into(), lane: "dev".into(), commit: "abc".into(), installed_at: 1 };
        std::fs::write(dir.join(RECORD_FILE), serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(is_installed(&exe));
        assert_eq!(read_record(&dir), Some(record));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_payload_bundles_and_rotates_driver_msi() {
        let root = std::env::temp_dir().join(format!("{}-driver-payload-{}", brand::SLUG, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("src");
        let dst = root.join("dst");
        std::fs::create_dir_all(src.join("drivers")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        let exe_src = src.join(brand::exe_file());
        std::fs::write(&exe_src, b"exe-v1").unwrap();
        std::fs::write(src.join("drivers").join("sample.msi"), b"msi-v1").unwrap();
        std::fs::write(src.join("drivers").join("ignore.txt"), b"nope").unwrap();

        copy_payload(&exe_src, &src, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("drivers").join("sample.msi")).unwrap(), b"msi-v1");
        assert!(!dst.join("drivers").join("ignore.txt").exists());

        std::fs::write(&exe_src, b"exe-v2").unwrap();
        std::fs::write(src.join("drivers").join("sample.msi"), b"msi-v2").unwrap();
        copy_payload(&exe_src, &src, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("drivers").join("sample.msi")).unwrap(), b"msi-v2");
        assert_eq!(
            std::fs::read(dst.join(crate::apply::PREVIOUS_DIR).join("drivers").join("sample.msi")).unwrap(),
            b"msi-v1"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
