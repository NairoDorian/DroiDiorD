//! What the phone is playing, over adb (`dumpsys media_session`), no app on the phone
//! needed. Play/pause/next go through media key events (`device::send_keyevent`).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::error::Result;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaSession {
    pub package: String,
    pub active: bool,
    /// `PLAYING`, `PAUSED`, `STOPPED`, `NONE`, …; empty when the app set no state.
    pub state: String,
    pub title: String,
    /// The description's subtitle (usually the artist).
    pub artist: String,
    /// The cover, copied to the PC; only the companion app can read it (`companion::now_playing`).
    #[serde(skip)]
    pub art: Option<PathBuf>,
}

impl MediaSession {
    pub fn is_playing(&self) -> bool {
        self.state == "PLAYING"
    }
}

/// The session to show: the one playing, else the first active one with a title.
pub async fn now_playing(serial: &str) -> Result<Option<MediaSession>> {
    let out = crate::device::run_shell(serial, "dumpsys media_session").await?;
    Ok(pick(parse(&out)))
}

pub fn pick(sessions: Vec<MediaSession>) -> Option<MediaSession> {
    let playing = sessions.iter().position(MediaSession::is_playing);
    let titled = || sessions.iter().position(|s| s.active && !s.title.is_empty());
    let index = playing.or_else(titled)?;
    sessions.into_iter().nth(index)
}

/// Parses the "Sessions Stack" of `dumpsys media_session` (most recent first).
pub fn parse(dump: &str) -> Vec<MediaSession> {
    let mut sessions = Vec::new();
    let mut current: Option<MediaSession> = None;
    let mut stack_indent: Option<usize> = None;
    for line in dump.lines() {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with("Sessions Stack") {
            stack_indent = Some(indent);
            continue;
        }
        let Some(base_indent) = stack_indent else { continue };
        if !trimmed.is_empty() && indent <= base_indent {
            break;
        }
        // A session header: "<tag> <package>/<tag>/<id> (userId=N)".
        if trimmed.ends_with(')') && trimmed.split_once(" (userId=").is_some_and(|(head, _)| !head.contains('=')) {
            sessions.extend(current.take());
            current = Some(MediaSession::default());
            continue;
        }
        let Some(s) = current.as_mut() else { continue };
        if let Some(v) = trimmed.strip_prefix("package=") {
            s.package = v.to_string();
        } else if let Some(v) = trimmed.strip_prefix("active=") {
            s.active = v == "true";
        } else if let Some(v) = trimmed.strip_prefix("state=PlaybackState {state=") {
            let raw = v.split(['(', ',', '}']).next().unwrap_or_default().trim();
            s.state = match raw {
                "1" => "STOPPED",
                "2" => "PAUSED",
                "3" => "PLAYING",
                other => other,
            }
            .to_string();
        } else if let Some(v) = trimmed.strip_prefix("metadata:")
            && let Some((_, desc)) = v.split_once("description=")
        {
            // shortcut: fields are joined by ", " so a title with a comma splits early;
            // read `MediaMetadata` keys from the dump if that matters.
            let mut parts = desc.splitn(3, ", ");
            let clean = |p: Option<&str>| p.filter(|v| *v != "null").unwrap_or_default().to_string();
            s.title = clean(parts.next());
            s.artist = clean(parts.next());
        }
    }
    sessions.extend(current);
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from an Android 15 emulator; the music session is hand-written in the same format.
    const DUMP: &str = "MEDIA SESSION SERVICE (dumpsys media_session)
Global priority session is com.android.server.telecom/HeadsetMediaButton/1 (userId=0)
  HeadsetMediaButton com.android.server.telecom/HeadsetMediaButton/1 (userId=0)
    package=com.android.server.telecom
    active=false
User Records:
  Sessions Stack - have 2 sessions:
    AssistantMediaPlayer: AMP-auto-session-identifier com.google.android.googlequicksearchbox/AssistantMediaPlayer: AMP-auto-session-identifier/5 (userId=0)
      ownerPid=5529, ownerUid=10144, userId=0
      package=com.google.android.googlequicksearchbox
      active=true
      state=PlaybackState {state=NONE(0), position=0, buffered position=0, speed=0.0}
      metadata: size=0, description=null, null, null
    MusicService com.example.music/MusicService/9 (userId=0)
      ownerPid=7980, ownerUid=10200, userId=0
      package=com.example.music
      active=true
      state=PlaybackState {state=PLAYING(3), position=1000, speed=1.0}
      metadata: size=7, description=Blue Song, The Band, Best Of
";

    #[test]
    fn parses_the_stack_and_picks_the_playing_session() {
        let sessions = parse(DUMP);
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0].package, "com.google.android.googlequicksearchbox");
        assert_eq!(sessions[0].state, "NONE");
        assert_eq!(sessions[0].title, "");
        let now = pick(sessions).unwrap();
        assert_eq!(now.package, "com.example.music");
        assert!(now.is_playing());
        assert_eq!((now.title.as_str(), now.artist.as_str()), ("Blue Song", "The Band"));
    }

    #[test]
    fn nothing_to_show_when_idle() {
        assert_eq!(pick(parse(&DUMP.replace("PLAYING(3)", "STOPPED(1)").replace("Blue Song", "null"))), None);
    }
}
