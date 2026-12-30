//! Installed Android packages: list, force-stop, uninstall, clear data.

use crate::adb::{combined_output, require_adb};
use crate::error::{Error, Result};
use crate::process::tokio_command;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AndroidUser {
    pub id: u32,
    pub name: String,
    pub running: bool,
    pub is_work: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    pub package_name: String,
    pub apk_path: String,
    pub is_system: bool,
    pub label: String,
    /// Everything the app plays is silenced on the phone (`set_muted`).
    #[serde(default)]
    pub muted: bool,
}

/// Parse `pm list users`: `UserInfo{0:Owner:4c13} running` or `UserInfo{10:Work profile:1030} running`.
pub fn parse_user_list(stdout: &str) -> Vec<AndroidUser> {
    let mut users = Vec::new();
    for line in stdout.lines() {
        let Some(rest) = line.trim().strip_prefix("UserInfo{") else { continue };
        let Some((inside, after)) = rest.split_once('}') else { continue };
        let mut parts = inside.splitn(3, ':');
        let (Some(id_s), Some(name), flags_s) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Ok(id) = id_s.trim().parse::<u32>() else { continue };
        let flags = flags_s.and_then(|f| u32::from_str_radix(f.trim(), 16).ok()).unwrap_or(0);
        let name = name.trim().to_string();
        let lower = name.to_ascii_lowercase();
        let is_managed = flags & 0x20 != 0;
        let is_work =
            is_managed || (id != 0 && (lower.contains("work") || lower.contains("clone") || lower.contains("private")));
        let running = after.split_whitespace().any(|t| t == "running");
        users.push(AndroidUser { id, name, running, is_work });
    }
    users.sort_by_key(|u| u.id);
    users
}

/// Android users and profiles on the device (`pm list users`). Falls back to Owner (0).
pub async fn list_users(serial: &str) -> Result<Vec<AndroidUser>> {
    let out = adb_cmd(serial, &["shell", "pm", "list", "users"]).await.unwrap_or_default();
    let users = parse_user_list(&out);
    if users.is_empty() {
        Ok(vec![AndroidUser { id: 0, name: "Owner".into(), running: true, is_work: false }])
    } else {
        Ok(users)
    }
}

async fn adb_cmd(serial: &str, args: &[&str]) -> Result<String> {
    let adb = require_adb()?;
    let mut cmd = tokio_command(&adb);
    if !serial.is_empty() {
        cmd.args(["-s", serial]);
    }
    let output = cmd.args(args).output().await?;
    if !output.status.success() {
        return Err(Error::Other(format!("adb error: {}", combined_output(&output))));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// A readable label from a package name: `com.google.android.youtube` → `Youtube`.
pub fn humanize_package_label(package: &str) -> String {
    let tail = package.split('.').next_back().unwrap_or(package).replace(['_', '-'], " ");
    tail.split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                None => String::new(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Parse `pm list packages -f`: `package:/data/app/…/base.apk=com.example.app`.
pub fn parse_package_list(stdout: &str) -> Vec<InstalledApp> {
    let mut apps: Vec<InstalledApp> = stdout
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("package:")?;
            let (path, package) = rest.rsplit_once('=')?;
            let package_name = package.trim().to_string();
            if package_name.is_empty() {
                return None;
            }
            let apk_path = path.trim().to_string();
            let is_system = ["/system", "/vendor", "/product", "/system_ext", "/apex"]
                .iter()
                .any(|prefix| apk_path.starts_with(prefix));
            let label = humanize_package_label(&package_name);
            Some(InstalledApp { package_name, apk_path, is_system, label, muted: false })
        })
        .collect();
    apps.sort_by_key(|a| a.label.to_lowercase());
    apps
}

/// Installed packages for `user_id` (`None` uses the default active user); third-party only unless `include_system`.
pub async fn list_installed_for_user(
    serial: &str,
    user_id: Option<u32>,
    include_system: bool,
) -> Result<Vec<InstalledApp>> {
    let mut args = vec!["shell", "pm", "list", "packages", "-f"];
    let user_str = user_id.map(|id| id.to_string());
    if let Some(uid) = user_str.as_deref() {
        args.push("--user");
        args.push(uid);
    }
    if !include_system {
        args.push("-3");
    }
    let mut apps = parse_package_list(&adb_cmd(serial, &args).await?);
    crate::helper::label_apps(serial, &mut apps);
    // A phone that refuses the query just shows nothing muted.
    let appops_cmd = match user_id {
        Some(uid) => format!("cmd appops query-op --user {uid} PLAY_AUDIO ignore"),
        None => "cmd appops query-op PLAY_AUDIO ignore".to_string(),
    };
    let muted = adb_cmd(serial, &["shell", &appops_cmd]).await.unwrap_or_default();
    let muted: std::collections::HashSet<&str> = muted.lines().map(str::trim).collect();
    for app in &mut apps {
        app.muted = muted.contains(app.package_name.as_str());
    }
    Ok(apps)
}

/// Installed packages; third-party only unless `include_system`.
pub async fn list_installed(serial: &str, include_system: bool) -> Result<Vec<InstalledApp>> {
    list_installed_for_user(serial, None, include_system).await
}

/// Rejects anything that is not a safe Android package name before passing it to `adb shell`.
pub(crate) fn validate_package(package: &str) -> Result<()> {
    if package.is_empty()
        || package.starts_with('-')
        || package.split('.').any(str::is_empty)
        || !package.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
    {
        return Err(Error::Other(format!("invalid package name: {package}")));
    }
    Ok(())
}

/// Silences everything `package` plays on the phone, at once and until unmuted, through the
/// PLAY_AUDIO app op. Unmuting sets `allow`: on Android 15, `default` left playing audio muted.
pub async fn set_muted(serial: &str, package: &str, muted: bool) -> Result<()> {
    validate_package(package)?;
    let mode = if muted { "ignore" } else { "allow" };
    let command = format!("cmd appops set {} PLAY_AUDIO {mode}", crate::files::sh_quote(package));
    // `cmd appops` prints nothing on success and an error line (exit 0 or not) otherwise.
    match adb_cmd(serial, &["shell", &command]).await?.trim() {
        "" => Ok(()),
        out => Err(Error::Other(out.to_string())),
    }
}

pub async fn force_stop_for_user(serial: &str, user_id: Option<u32>, package: &str) -> Result<String> {
    validate_package(package)?;
    let command = match user_id {
        Some(uid) => format!("am force-stop --user {uid} {}", crate::files::sh_quote(package)),
        None => format!("am force-stop {}", crate::files::sh_quote(package)),
    };
    adb_cmd(serial, &["shell", &command]).await
}

pub async fn force_stop(serial: &str, package: &str) -> Result<String> {
    force_stop_for_user(serial, None, package).await
}

pub async fn uninstall(serial: &str, package: &str) -> Result<String> {
    validate_package(package)?;
    adb_cmd(serial, &["uninstall", package]).await
}

pub async fn clear_data(serial: &str, package: &str) -> Result<String> {
    validate_package(package)?;
    let command = format!("pm clear {}", crate::files::sh_quote(package));
    adb_cmd(serial, &["shell", &command]).await
}

/// Launch an app on the device's main display for `user_id` (`None`/`Some(0)` uses `monkey`).
pub async fn launch_for_user(serial: &str, user_id: Option<u32>, package: &str) -> Result<String> {
    validate_package(package)?;
    let quoted = crate::files::sh_quote(package);
    if let Some(uid) = user_id.filter(|&u| u != 0) {
        let resolve = format!("cmd package resolve-activity --brief --user {uid} {quoted}");
        if let Ok(out) = adb_cmd(serial, &["shell", &resolve]).await
            && let Some(component) = out.lines().map(str::trim).rfind(|l| l.contains('/') && !l.contains(' '))
        {
            let start = format!("am start --user {uid} -n {}", crate::files::sh_quote(component));
            if let Ok(res) = adb_cmd(serial, &["shell", &start]).await {
                return Ok(res);
            }
        }
        let fallback = format!(
            "am start --user {uid} -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -p {quoted}"
        );
        return adb_cmd(serial, &["shell", &fallback]).await;
    }
    let command = format!("monkey -p {quoted} -c android.intent.category.LAUNCHER 1");
    adb_cmd(serial, &["shell", &command]).await
}

/// Launch an app on the device's main display (no mirroring).
pub async fn launch(serial: &str, package: &str) -> Result<String> {
    launch_for_user(serial, None, package).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_list_and_flags_work_profiles() {
        let out = "\
Users:
\tUserInfo{0:Owner:4c13} running
\tUserInfo{10:Work profile:1030} running
\tUserInfo{11:Cloned Apps:1010}
\tUserInfo{12:Private space:1010} running
\tUserInfo{13:Guest:404}
garbage
";
        let users = parse_user_list(out);
        assert_eq!(users.len(), 5);
        assert_eq!(users[0], AndroidUser { id: 0, name: "Owner".into(), running: true, is_work: false });
        assert_eq!(users[1], AndroidUser { id: 10, name: "Work profile".into(), running: true, is_work: true });
        assert!(users[2].is_work && !users[2].running);
        assert!(users[3].is_work && users[3].running);
        assert!(!users[4].is_work && !users[4].running);
    }

    #[test]
    fn humanizes_package_names() {
        assert_eq!(humanize_package_label("com.google.android.youtube"), "Youtube");
        assert_eq!(humanize_package_label("org.mozilla.fenix_nightly"), "Fenix Nightly");
        assert_eq!(humanize_package_label("single"), "Single");
    }

    #[test]
    fn parses_pm_list_output_and_flags_system_apps() {
        let out = "package:/data/app/~~x/org.mozilla.firefox-1/base.apk=org.mozilla.firefox\n\
                   package:/system/priv-app/Settings/Settings.apk=com.android.settings\n\
                   garbage line\n";
        let apps = parse_package_list(out);
        assert_eq!(apps.len(), 2);
        let firefox = apps.iter().find(|a| a.package_name == "org.mozilla.firefox").unwrap();
        assert!(!firefox.is_system);
        let settings = apps.iter().find(|a| a.package_name == "com.android.settings").unwrap();
        assert!(settings.is_system);
    }

    #[test]
    fn validates_package_names() {
        assert!(validate_package("com.google.android.youtube").is_ok());
        assert!(validate_package("org.example_1.app").is_ok());
        assert!(validate_package("android").is_ok());
        for bad in ["", "-com.bad", ".com.bad", "com.bad.", "com.bad;rm -rf /", "com.bad app", "com..bad", "com.bad/x"]
        {
            assert!(validate_package(bad).is_err(), "{bad:?}");
        }
    }
}
