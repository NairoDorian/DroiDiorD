//! Installed Android packages: list, force-stop, uninstall, clear data.

use crate::adb::{combined_output, require_adb};
use crate::error::{Error, Result};
use crate::process::tokio_command;
use serde::{Deserialize, Serialize};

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

/// Installed packages; third-party only unless `include_system`.
pub async fn list_installed(serial: &str, include_system: bool) -> Result<Vec<InstalledApp>> {
    let mut args = vec!["shell", "pm", "list", "packages", "-f"];
    if !include_system {
        args.push("-3");
    }
    let mut apps = parse_package_list(&adb_cmd(serial, &args).await?);
    crate::helper::label_apps(serial, &mut apps);
    // A phone that refuses the query just shows nothing muted.
    let muted = adb_cmd(serial, &["shell", "cmd appops query-op PLAY_AUDIO ignore"]).await.unwrap_or_default();
    let muted: std::collections::HashSet<&str> = muted.lines().map(str::trim).collect();
    for app in &mut apps {
        app.muted = muted.contains(app.package_name.as_str());
    }
    Ok(apps)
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

pub async fn force_stop(serial: &str, package: &str) -> Result<String> {
    validate_package(package)?;
    let command = format!("am force-stop {}", crate::files::sh_quote(package));
    adb_cmd(serial, &["shell", &command]).await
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

/// Launch an app on the device's main display (no mirroring).
pub async fn launch(serial: &str, package: &str) -> Result<String> {
    validate_package(package)?;
    let command = format!("monkey -p {} -c android.intent.category.LAUNCHER 1", crate::files::sh_quote(package));
    adb_cmd(serial, &["shell", &command]).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
