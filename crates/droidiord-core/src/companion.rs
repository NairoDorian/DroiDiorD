//! The optional companion app: tier 2 of the phone integration (source in `android/companion`, built by
//! `cargo xtask companion`). Installed from the PC only when the user asks. With notification access, which
//! the PC grants over adb with no tap on the phone, it dismisses notifications, presses their buttons and
//! sends replies: things plain adb cannot do; it also hands over the cover of what plays. Calls go through `am broadcast` to a receiver that only the
//! adb shell may call (`android.permission.DUMP`), so no other app can use it. Changes are pushed back
//! over an abstract socket that only the adb shell may connect to ([`watch`]); it carries no data.

use crate::device::{adb_checked, run_shell};
use crate::error::{Error, Result};
use crate::files::sh_quote;
use crate::media::MediaSession;
use crate::notifications::PhoneNotification;
use crate::{Core, CoreEvent};
use serde::Deserialize;
use std::path::{Path, PathBuf};

const APK: &[u8] = include_bytes!("../assets/companion.apk");
/// The APK's version code. Bump it with every change to `android/companion`; older installs are replaced.
pub const VERSION: u32 = 5;
pub const PACKAGE: &str = "deskhelper.companion";
/// Where the companion's "Send to PC" leaves files (`Share.java`); the adb shell may read and delete there.
const SHARED: &str = "/sdcard/Android/data/deskhelper.companion/files/shared/";
/// The companion's abstract socket (`Listener.SOCKET`).
const SOCKET: &str = "localabstract:deskhelper.companion";
const LISTENER: &str = "deskhelper.companion/deskhelper.companion.Listener";
const NOT_INSTALLED: &str = "the companion app is not installed";

/// The installed companion's version code; `None` when it is not installed.
pub async fn installed_version(serial: &str) -> Result<Option<u32>> {
    let out = run_shell(serial, &format!("pm list packages --show-versioncode {PACKAGE}")).await?;
    Ok(parse_version(&out))
}

/// `package:deskhelper.companion versionCode:1` (the filter also matches longer names).
fn parse_version(out: &str) -> Option<u32> {
    out.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("package:")?.strip_prefix(PACKAGE)?;
        rest.trim().strip_prefix("versionCode:")?.trim().parse().ok()
    })
}

/// Installs (or updates) the companion and turns on its notification access.
pub async fn install(serial: &str) -> Result<()> {
    let local = crate::paths::data_dir().join("companion.apk");
    tokio::fs::write(&local, APK).await?;
    let path = local.to_string_lossy().into_owned();
    let out = match adb_checked(serial, &["install", "-r", &path]).await {
        // Signed on another machine, or newer: it keeps no data, so replace it.
        Err(e)
            if ["INSTALL_FAILED_UPDATE_INCOMPATIBLE", "INSTALL_FAILED_VERSION_DOWNGRADE"]
                .iter()
                .any(|code| e.to_string().contains(code)) =>
        {
            adb_checked(serial, &["uninstall", PACKAGE]).await?;
            adb_checked(serial, &["install", &path]).await?
        }
        other => other?,
    };
    if !out.contains("Success") {
        return Err(Error::other(format!("could not install the companion app: {}", out.trim())));
    }
    let granted = run_shell(serial, &format!("cmd notification allow_listener {LISTENER}")).await?;
    if !granted.trim().is_empty() {
        return Err(Error::other(format!("could not turn on notification access: {}", granted.trim())));
    }
    // The "Clipboard to PC" Quick Settings tile; the user can still remove it. Old phones lack the command.
    let _ = run_shell(serial, &format!("cmd statusbar add-tile {PACKAGE}/.ClipTile")).await;
    Ok(())
}

pub async fn uninstall(serial: &str) -> Result<()> {
    adb_checked(serial, &["uninstall", PACKAGE]).await.map(drop)
}

/// What the companion added to a read of the notifications.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Status {
    /// Not installed: the list comes from `dumpsys`, read-only.
    #[default]
    Absent,
    /// Installed with notification access: buttons, replies and dismiss work.
    Active,
    /// Installed but failing (notification access turned off, say); `dumpsys` stands in.
    Broken(String),
}

/// The current notifications, newest first, group headers left out: from the companion with their
/// buttons when it runs, else from `dumpsys` alone.
pub async fn read_notifications(serial: &str) -> (Result<Vec<PhoneNotification>>, Status) {
    let (answer, dump) = tokio::join!(call(serial, "list", ""), crate::notifications::list(serial));
    let json = match answer {
        Ok(json) => json,
        Err(e) if e.to_string() == NOT_INSTALLED => return (dump, Status::Absent),
        Err(e) => return (dump, Status::Broken(e.to_string())),
    };
    match serde_json::from_str::<Vec<PhoneNotification>>(&json) {
        Ok(mut list) => {
            if let Ok(dump) = &dump {
                fill_from_dump(&mut list, dump);
            }
            (Ok(crate::notifications::newest_first(list)), Status::Active)
        }
        Err(e) => (dump, Status::Broken(format!("its list did not parse: {e}"))),
    }
}

/// Android 15 hides "sensitive" notification text (and button titles) from listeners like the companion;
/// `dumpsys --noredact` over adb still shows it, so take text and titles from there, matched by key.
fn fill_from_dump(list: &mut [PhoneNotification], dump: &[PhoneNotification]) {
    for n in list {
        let Some(d) = dump.iter().find(|d| d.key == n.key) else { continue };
        n.title.clone_from(&d.title);
        n.text.clone_from(&d.text);
        for (action, seen) in n.actions.iter_mut().zip(&d.actions) {
            action.title.clone_from(&seen.title);
        }
    }
}

/// Updates an older companion, then emits [`CoreEvent::PhoneChanged`] for each change it pushes, until
/// the connection drops (phone unplugged, companion stopped). Returns at once when nothing listens.
pub async fn watch(core: Core, serial: String) -> Result<()> {
    use tokio::io::AsyncBufReadExt;

    if installed_version(&serial).await?.is_some_and(|v| v < VERSION) {
        install(&serial).await?;
        core.emit(CoreEvent::Log { source: "companion".into(), line: format!("updated on {serial} to {VERSION}") });
    }
    let out = adb_checked(&serial, &["forward", "tcp:0", SOCKET]).await?;
    let port: u16 =
        out.trim().parse().map_err(|_| Error::other(format!("adb forward gave no port: {}", out.trim())))?;
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    // The forward is only needed to connect; the connection outlives it.
    let _ = adb_checked(&serial, &["forward", "--remove", &format!("tcp:{port}")]).await;
    let mut lines = tokio::io::BufReader::new(stream?).lines();
    // Anything shared while no PC listened is waiting.
    core.emit(CoreEvent::PhoneShared { serial: serial.clone() });
    while let Some(line) = lines.next_line().await? {
        match line.as_str() {
            "changed" => core.emit(CoreEvent::PhoneChanged { serial: serial.clone() }),
            "shared" => core.emit(CoreEvent::PhoneShared { serial: serial.clone() }),
            _ => {}
        }
    }
    Ok(())
}

/// What "Send to PC" on the phone handed over.
#[derive(Debug, Default)]
pub struct Shared {
    /// Files now on the PC.
    pub files: Vec<PathBuf>,
    /// Shared text (a link, a note); the newest when there were several.
    pub text: Option<String>,
}

/// Moves everything "Send to PC" left on the phone (the companion's `Share` activity) into `local_dir`,
/// never overwriting, and reads shared text. Each item is deleted on the phone once the PC has it.
pub async fn take_shared(serial: &str, local_dir: &Path) -> Result<Shared> {
    let list = run_shell(serial, &format!("find {SHARED} -type f ! -name '*.part' 2>/dev/null; true")).await?;
    let mut shared = Shared::default();
    for path in shared_paths(&list) {
        if path.ends_with("/.text") {
            shared.text = Some(run_shell(serial, &format!("cat {}", sh_quote(path))).await?);
        } else {
            shared.files.push(crate::files::pull(serial, path, local_dir).await?);
        }
        run_shell(serial, &format!("rm {}", sh_quote(path))).await?;
    }
    // Emptied share folders; a fresh one may still be about to get its files.
    let _ = run_shell(serial, &format!("find {SHARED} -mindepth 1 -type d -empty -mmin +1 -delete; true")).await;
    Ok(shared)
}

/// The finished files in a `find` listing of [`SHARED`], oldest share first (folders are named by time).
fn shared_paths(list: &str) -> Vec<&str> {
    let mut paths: Vec<&str> = list
        .lines()
        .map(str::trim)
        .filter(|p| p.starts_with(SHARED) && !p.ends_with(".part") && !p.contains("/../"))
        .collect();
    paths.sort_unstable();
    paths
}

/// What the phone plays: from the companion when `try_companion` and it answers (whole titles, the cover),
/// else from `dumpsys` ([`crate::media::now_playing`]).
pub async fn now_playing(serial: &str, try_companion: bool) -> Result<Option<MediaSession>> {
    if try_companion && let Ok(playing) = media(serial).await {
        return Ok(playing);
    }
    crate::media::now_playing(serial).await
}

/// The companion's `media` answer: a [`MediaSession`] plus where its cover is on the phone (`Media.java`).
#[derive(Debug, Deserialize)]
struct Playing {
    #[serde(flatten)]
    session: MediaSession,
    #[serde(default)]
    art: String,
}

async fn media(serial: &str) -> Result<Option<MediaSession>> {
    let Some(Playing { mut session, art }) = serde_json::from_str(&call(serial, "media", "").await?)? else {
        return Ok(None);
    };
    // A cover that fails to copy is not worth an error: the app's icon stands in.
    if let Some(name) = art_name(&art) {
        session.art = fetch_art(serial, &art, name).await.ok();
    }
    Ok(Some(session))
}

/// The cover's file name: hex digits (from its pixels) and `.png`, so it is safe as a local name.
fn art_name(remote: &str) -> Option<&str> {
    let name = remote.rsplit('/').next()?;
    let hash = name.strip_suffix(".png")?;
    (!hash.is_empty() && hash.chars().all(|c| c.is_ascii_hexdigit())).then_some(name)
}

/// Copies a cover into the device's art cache unless it is there, dropping the older covers.
async fn fetch_art(serial: &str, remote: &str, name: &str) -> Result<PathBuf> {
    let dir = crate::paths::device_dir("art", serial);
    let local = dir.join(name);
    if tokio::fs::try_exists(&local).await? {
        return Ok(local);
    }
    tokio::fs::create_dir_all(&dir).await?;
    let part = dir.join(format!("{name}.part"));
    adb_checked(serial, &["pull", remote, &part.to_string_lossy()]).await?;
    let mut old = tokio::fs::read_dir(&dir).await?;
    while let Some(entry) = old.next_entry().await? {
        if entry.path().extension().is_some_and(|e| e == "png") {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
    tokio::fs::rename(&part, &local).await?;
    Ok(local)
}

pub async fn dismiss(serial: &str, key: &str) -> Result<()> {
    call(serial, "dismiss", &format!(" --es key {}", sh_quote(key))).await.map(drop)
}

/// Presses the notification's button `index`.
pub async fn press(serial: &str, key: &str, index: usize) -> Result<()> {
    call(serial, "action", &format!(" --es key {} --ei index {index}", sh_quote(key))).await.map(drop)
}

/// Sends `text` through the notification's reply button `index`.
pub async fn reply(serial: &str, key: &str, index: usize, text: &str) -> Result<()> {
    let extras = format!(" --es key {} --ei index {index} --es text {}", sh_quote(key), sh_quote(text));
    call(serial, "reply", &extras).await.map(drop)
}

/// Puts `text` on the phone's clipboard. Works with notification access off too.
pub async fn set_clipboard(serial: &str, text: &str) -> Result<()> {
    call(serial, "clip", &format!(" --es text {}", sh_quote(text))).await.map(drop)
}

async fn call(serial: &str, command: &str, extras: &str) -> Result<String> {
    // -f 32 (FLAG_INCLUDE_STOPPED_PACKAGES): reaches the app before anything has started it.
    let out = run_shell(serial, &format!("am broadcast -f 32 -n {PACKAGE}/.Commands -a {command}{extras}")).await?;
    parse_result(&out)
}

/// `am broadcast` ends with `Broadcast completed: result=N, data="…"`: 1 and the answer, or 0 and an
/// error. 0 with no data means no receiver: the app is not installed.
fn parse_result(out: &str) -> Result<String> {
    let (_, tail) = out
        .split_once("Broadcast completed: result=")
        .ok_or_else(|| Error::other(format!("no answer from the companion app: {}", out.trim())))?;
    let code: String = tail.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
    let data = tail.split_once("data=\"").map(|(_, d)| d.trim_end().strip_suffix('"').unwrap_or(d)).unwrap_or("");
    match code.as_str() {
        "1" => Ok(data.to_string()),
        "0" if data.is_empty() => Err(Error::other(NOT_INSTALLED)),
        _ => {
            Err(Error::other(if data.is_empty() { format!("the companion app answered {code}") } else { data.into() }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_an_apk() {
        assert!(APK.starts_with(b"PK"), "assets/companion.apk is not a zip; run `cargo xtask companion`");
    }

    #[test]
    fn takes_finished_shares_oldest_first() {
        let list = format!(
            "{SHARED}1766400000200/photo.jpg\r\n{SHARED}1766400000100/.text\n{SHARED}1766400000300/big.mp4.part\n\
             find: {SHARED}x: Permission denied\n/sdcard/elsewhere/a\n{SHARED}1/../../../secret\n"
        );
        let want = [format!("{SHARED}1766400000100/.text"), format!("{SHARED}1766400000200/photo.jpg")];
        assert_eq!(shared_paths(&list), want);
    }

    #[test]
    fn reads_what_the_companion_plays() {
        let json = r#"{"package":"com.music","active":true,"state":"PLAYING","title":"Hello, World",
            "artist":"The Band","art":"/storage/emulated/0/Android/data/deskhelper.companion/files/art/1a2b.png"}"#;
        let playing: Option<Playing> = serde_json::from_str(json).unwrap();
        let Playing { session, art } = playing.unwrap();
        assert_eq!((session.title.as_str(), session.state.as_str()), ("Hello, World", "PLAYING"));
        assert_eq!(art_name(&art), Some("1a2b.png"));
        assert!(serde_json::from_str::<Option<Playing>>("null").unwrap().is_none());
        for bad in ["", "/x/.png", "/x/..\\..\\evil.png", "/x/cover.jpg", "/x/1a2b.png/"] {
            assert_eq!(art_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_installed_version() {
        assert_eq!(parse_version("package:deskhelper.companion versionCode:3\r\n"), Some(3));
        assert_eq!(parse_version("package:deskhelper.companionx versionCode:9\n"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn reads_broadcast_answers() {
        let ok = "Broadcasting: Intent { act=list flg=0x400020 cmp=deskhelper.companion/.Commands }\n\
                  Broadcast completed: result=1, data=\"[{\"key\":\"a\"}]\"\n";
        assert_eq!(parse_result(ok).unwrap(), "[{\"key\":\"a\"}]");
        let off = "Broadcast completed: result=0, data=\"notification access is off\"";
        assert_eq!(parse_result(off).unwrap_err().to_string(), "notification access is off");
        let missing = "Broadcasting: Intent { act=list }\nBroadcast completed: result=0\n";
        assert_eq!(parse_result(missing).unwrap_err().to_string(), NOT_INSTALLED);
        assert!(parse_result("Error: no such thing").is_err());
    }

    #[test]
    fn parses_the_companion_list() {
        let json = r#"[{"key":"0|com.chat|5|null|10100","package":"com.chat","title":"Ana","text":"Lunch?",
            "whenMs":1766390000000,"ongoing":false,"groupSummary":false,
            "actions":[{"title":"Reply","reply":true},{"title":"Mark as read","reply":false}]},
            {"key":"g","package":"com.chat","title":"","text":"","ongoing":false,"groupSummary":true,"actions":[]}]"#;
        let list: Vec<PhoneNotification> = serde_json::from_str(json).unwrap();
        let list = crate::notifications::newest_first(list);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].when_ms, Some(1766390000000));
        assert!(list[0].actions[0].reply && !list[0].actions[1].reply);
        assert_eq!(list[0].actions[1].title, "Mark as read");
    }

    #[test]
    fn takes_hidden_text_and_titles_from_dumpsys() {
        let action = |title: &str, reply| crate::notifications::NotificationAction { title: title.into(), reply };
        let mut list = vec![PhoneNotification {
            key: "k".into(),
            text: "Sensitive notification content hidden".into(),
            actions: vec![action("", false), action("", true)],
            ..Default::default()
        }];
        let dump = [PhoneNotification {
            key: "k".into(),
            title: "555-1234".into(),
            text: "Lunch at noon?".into(),
            actions: vec![action("Mark as read", false), action("Reply", false)],
            ..Default::default()
        }];
        fill_from_dump(&mut list, &dump);
        assert_eq!((list[0].title.as_str(), list[0].text.as_str()), ("555-1234", "Lunch at noon?"));
        assert_eq!(list[0].actions[1], action("Reply", true));
    }
}
