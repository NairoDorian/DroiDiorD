//! The phone helper: a small dex jar (source in `android/helper`, built by `cargo xtask helper`) pushed
//! to `/data/local/tmp` and run with `app_process` as the adb shell user. Nothing is installed on the
//! phone; it does what plain adb commands cannot, such as drawing app icons.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::device::{adb_checked, run_shell};
use crate::error::{Error, Result};

const JAR: &[u8] = include_bytes!("../assets/helper.jar");
/// Icon edge in pixels: sharp up to the 64 px desktop tiles at 150% scaling.
const ICON_SIZE: u32 = 96;

fn remote(name: &str) -> String {
    format!("/data/local/tmp/{}-{name}", brand::SLUG)
}

/// Where a device's app icons are cached on the PC (`<data>/icons/<serial>`).
pub fn icons_dir(serial: &str) -> PathBuf {
    // Wireless serials are `ip:port`; `:` is not allowed in Windows file names.
    let safe: String =
        serial.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
    crate::paths::data_dir().join("icons").join(safe)
}

/// The icons cached for a device, by package.
pub fn cached_icons(serial: &str) -> HashMap<String, PathBuf> {
    let Ok(entries) = std::fs::read_dir(icons_dir(serial)) else { return HashMap::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter_map(|path| {
            let package = path.file_name()?.to_str()?.strip_suffix(".png")?.to_string();
            Some((package, path))
        })
        .collect()
}

/// The launcher names cached for a device, by package (written next to the icons).
pub fn cached_labels(serial: &str) -> HashMap<String, String> {
    std::fs::read_to_string(icons_dir(serial).join("labels.tsv")).map(|text| parse_labels(&text)).unwrap_or_default()
}

fn parse_labels(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let (package, label) = line.split_once('\t')?;
            let label = label.trim();
            (!package.is_empty() && !label.is_empty()).then(|| (package.to_string(), label.to_string()))
        })
        .collect()
}

/// Swaps guessed names for the phone's own, where the helper has cached them, and re-sorts with those
/// (the apps that have a launcher entry) first, ahead of the overlay and service packages.
pub fn label_apps(serial: &str, apps: &mut [crate::apps::InstalledApp]) {
    let labels = cached_labels(serial);
    for app in apps.iter_mut() {
        if let Some(label) = labels.get(&app.package_name) {
            app.label.clone_from(label);
        }
    }
    apps.sort_by_key(|a| (!labels.contains_key(&a.package_name), a.label.to_lowercase()));
}

/// Draws every launcher app's icon on the phone and copies them, with `labels.tsv`, into [`icons_dir`].
pub async fn fetch_icons(serial: &str) -> Result<HashMap<String, PathBuf>> {
    let local_jar = crate::paths::data_dir().join("helper.jar");
    if std::fs::read(&local_jar).ok().as_deref() != Some(JAR) {
        tokio::fs::write(&local_jar, JAR).await?;
    }
    let (jar, out) = (remote("helper.jar"), remote("icons"));
    adb_checked(serial, &["push", &local_jar.to_string_lossy(), &jar]).await?;
    let script = format!("rm -rf {out}; CLASSPATH={jar} app_process / deskhelper.Icons {out} {ICON_SIZE}");
    let printed = run_shell(serial, &script).await?;
    if !printed.lines().any(|l| l.starts_with("icons ")) {
        return Err(Error::other(format!("the icon helper failed: {}", printed.trim())));
    }
    let dir = icons_dir(serial);
    tokio::fs::create_dir_all(&dir).await?;
    // `<dir>/.` copies the folder's contents, not the folder.
    adb_checked(serial, &["pull", &format!("{out}/."), &dir.to_string_lossy()]).await?;
    let _ = run_shell(serial, &format!("rm -rf {out} {jar}")).await;
    Ok(cached_icons(serial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_folder_is_a_valid_file_name() {
        let dir = icons_dir("192.168.1.20:5555");
        assert_eq!(dir.file_name().unwrap(), "192.168.1.20_5555");
        assert!(JAR.starts_with(b"PK"), "assets/helper.jar is not a zip; run `cargo xtask helper`");
    }

    #[test]
    fn parses_labels_and_skips_broken_lines() {
        let labels = parse_labels("com.android.chrome\tChrome\norg.x\t  \nno tab here\n\tOrphan\ncom.a.b\tMy App \r\n");
        assert_eq!(labels.len(), 2);
        assert_eq!(labels["com.android.chrome"], "Chrome");
        assert_eq!(labels["com.a.b"], "My App");
    }
}
