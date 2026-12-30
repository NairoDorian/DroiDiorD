//! The phone's current notifications over adb (`dumpsys notification --noredact`),
//! no app on the phone needed. Read-only: adb cannot act on another app's notification (the optional
//! companion app can, see [`crate::companion`]).

use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneNotification {
    /// Unique per notification (`user|pkg|id|tag|uid`).
    pub key: String,
    pub package: String,
    pub title: String,
    pub text: String,
    /// Post time in ms since the Unix epoch; `None` when the app set none.
    pub when_ms: Option<u64>,
    /// Ongoing (music, downloads, foreground services): the user cannot swipe it away.
    pub ongoing: bool,
    /// A group header that only bundles other notifications.
    pub group_summary: bool,
    /// The buttons; only the companion app can read (and press) them, so empty over plain adb.
    #[serde(default)]
    pub actions: Vec<NotificationAction>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationAction {
    pub title: String,
    /// Takes typed text (a reply field).
    pub reply: bool,
}

/// Current notifications, newest first. Group headers are left out.
pub async fn list(serial: &str) -> Result<Vec<PhoneNotification>> {
    let out = crate::device::run_shell(serial, "dumpsys notification --noredact").await?;
    Ok(newest_first(parse(&out)))
}

/// Leaves out group headers and sorts newest first.
pub(crate) fn newest_first(list: Vec<PhoneNotification>) -> Vec<PhoneNotification> {
    let mut list: Vec<_> = list.into_iter().filter(|n| !n.group_summary).collect();
    list.sort_by_key(|n| std::cmp::Reverse(n.when_ms));
    list
}

#[derive(Clone, Copy)]
enum TextField {
    Title,
    Text,
    BigText,
}

/// Parses the "Notification List" section of `dumpsys notification`.
pub fn parse(dump: &str) -> Vec<PhoneNotification> {
    let mut list = Vec::new();
    let mut current: Option<PhoneNotification> = None;
    let mut in_list = false;
    let mut in_extras = false;
    let mut open_parens: usize = 0;
    let mut active_field: Option<TextField> = None;
    let mut big_text = String::new();
    let flush = |list: &mut Vec<PhoneNotification>, current: &mut Option<PhoneNotification>, big: &mut String| {
        if let Some(mut n) = current.take() {
            if n.text.is_empty() && !big.is_empty() {
                n.text = std::mem::take(big);
            } else {
                big.clear();
            }
            list.push(n);
        }
    };
    for line in dump.lines() {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if trimmed == "Notification List:" {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        if let Some(field_kind) = active_field {
            if open_parens > 0 {
                let mut text_part = line;
                if let Some((before, _)) = line.rsplit_once(')') {
                    let closes = line.matches(')').count();
                    let opens = line.matches('(').count();
                    if closes >= open_parens + opens {
                        text_part = before;
                        open_parens = 0;
                        active_field = None;
                    } else {
                        open_parens = open_parens + opens - closes;
                    }
                }
                if let Some(n) = current.as_mut() {
                    let dest = match field_kind {
                        TextField::Title => &mut n.title,
                        TextField::Text => &mut n.text,
                        TextField::BigText => &mut big_text,
                    };
                    dest.push('\n');
                    dest.push_str(text_part);
                }
                continue;
            }
            active_field = None;
        }
        if in_extras && trimmed == "}" {
            in_extras = false;
            continue;
        }
        if !in_extras && indent <= 2 && !trimmed.is_empty() {
            break; // the next section
        }
        if let Some(header) = trimmed.strip_prefix("NotificationRecord(") {
            flush(&mut list, &mut current, &mut big_text);
            in_extras = false;
            current = Some(PhoneNotification {
                package: field(header, "pkg=").unwrap_or_default().to_string(),
                key: field(header, "key=").map(|k| k.trim_end_matches(':').to_string()).unwrap_or_default(),
                ..Default::default()
            });
            continue;
        }
        let Some(n) = current.as_mut() else { continue };
        if trimmed == "extras={" {
            in_extras = true;
        } else if let Some(flags) = trimmed.strip_prefix("flags=") {
            if let Some(hex) = flags.strip_prefix("0x").and_then(|h| u32::from_str_radix(h.trim(), 16).ok()) {
                n.ongoing = (hex & 0x2) != 0;
                n.group_summary = (hex & 0x200) != 0;
            } else {
                n.ongoing = flags.split('|').any(|f| f == "ONGOING_EVENT");
                n.group_summary = flags.split('|').any(|f| f == "GROUP_SUMMARY");
            }
        } else if let Some(when) = trimmed.strip_prefix("when=") {
            n.when_ms = when.split('/').next().and_then(|v| v.parse().ok()).filter(|v| *v > 0);
        } else if let Some(v) = trimmed.strip_prefix("android.title=") {
            let (val, unclosed) = parse_extra_start(v);
            n.title = val;
            if unclosed > 0 {
                open_parens = unclosed;
                active_field = Some(TextField::Title);
            }
        } else if let Some(v) = trimmed.strip_prefix("android.text=") {
            let (val, unclosed) = parse_extra_start(v);
            n.text = val;
            if unclosed > 0 {
                open_parens = unclosed;
                active_field = Some(TextField::Text);
            }
        } else if let Some(v) = trimmed.strip_prefix("android.bigText=") {
            let (val, unclosed) = parse_extra_start(v);
            big_text = val;
            if unclosed > 0 {
                open_parens = unclosed;
                active_field = Some(TextField::BigText);
            }
        } else if let Some(title) = action_title(trimmed) {
            n.actions.push(NotificationAction { title, reply: false });
        }
    }
    flush(&mut list, &mut current, &mut big_text);
    list
}

/// A button line of the `actions={` block: `[0] "Mark as read" -> PendingIntent{…}`.
fn action_title(line: &str) -> Option<String> {
    let (_, rest) = line.strip_prefix('[')?.split_once("] \"")?;
    Some(rest.split_once("\" -> ")?.0.to_string())
}

/// `name=value` inside a header line; the value ends at the next space.
fn field<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    let start = header.find(&format!(" {name}")).map(|i| i + 1).or_else(|| header.starts_with(name).then_some(0))?;
    let value = &header[start + name.len()..];
    Some(value.split(' ').next().unwrap_or(value))
}

/// `String (text)` / `SpannableString (text)` to `(text, unclosed_parens)`; `null` to empty.
fn parse_extra_start(v: &str) -> (String, usize) {
    let Some((_, rest)) = v.split_once(" (") else {
        return (if v == "null" { String::new() } else { v.to_string() }, 0);
    };
    let opens = rest.matches('(').count();
    let closes = rest.matches(')').count();
    if closes > opens
        && let Some(inner) = rest.strip_suffix(')')
    {
        return (inner.to_string(), 0);
    }
    if closes == 0 && opens == 0 {
        return (rest.to_string(), 1);
    }
    let unclosed = (1 + opens).saturating_sub(closes);
    if unclosed == 0 { (rest.strip_suffix(')').unwrap_or(rest).to_string(), 0) } else { (rest.to_string(), unclosed) }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from an Android 15 emulator.
    const DUMP: &str = "Current Notification Manager state:
  Notification List:
    NotificationRecord(0x02048d04: pkg=android user=UserHandle{-1} id=2147483647 tag=ranker_group importance=2 key=-1|android|2147483647|ranker_group|1000|ranker_group: Notification(channel=DEVELOPER))
      opPkg=android
      flags=ONGOING_EVENT|LOCAL_ONLY|GROUP_SUMMARY|AUTOGROUP_SUMMARY
      notification=
            when=1797900166276/1797900166276
            extras={
                android.reduced.images=Boolean (true)
            }
    NotificationRecord(0x09165522: pkg=android user=UserHandle{-1} id=19 tag=null importance=2 key=-1|android|19|null|1000: Notification(channel=PHYSICAL_KEYBOARD))
      flags=0
      notification=
            when=1797900437362/1797900437362
            extras={
                android.title=String (AT Translated Set 2 keyboard configured)
                android.reduced.images=Boolean (true)
                android.text=String (Keyboard layout set to English (US). Tap to change.)
            }
    NotificationRecord(0x0bed50e9: pkg=com.example.chat user=UserHandle{0} id=55 tag=null importance=4 key=0|com.example.chat|55|null|10123: Notification(channel=msg))
      flags=ONGOING_EVENT
      notification=
            when=0/0
            actions={
                [0] \"Mark as read\" -> PendingIntent{7bf0b30: PendingIntentRecord{d3bb0f3 com.example.chat broadcastIntent}}
                [1] \"Reply\" -> PendingIntent{8e093a9: PendingIntentRecord{ca66544 com.example.chat broadcastIntent}}
            }
            extras={
                android.title=SpannableString (Sam)
                android.text=null
                android.bigText=String (See you at 6)
                extra_im_notification_message_ids=ArrayList ([2])
            }
  mMaxPackageEnqueueRate=5.0
    NotificationRecord(0xdead: pkg=not.in.the.list key=x: Notification())
";

    #[test]
    fn parses_records_of_the_list_only() {
        let list = parse(DUMP);
        assert_eq!(list.len(), 3);
        assert!(list[0].group_summary && list[0].ongoing);
        assert_eq!(list[1].key, "-1|android|19|null|1000");
        assert_eq!(list[1].package, "android");
        assert_eq!(list[1].title, "AT Translated Set 2 keyboard configured");
        assert_eq!(list[1].text, "Keyboard layout set to English (US). Tap to change.");
        assert_eq!(list[1].when_ms, Some(1_797_900_437_362));
        assert!(!list[1].ongoing);
        assert_eq!(list[2].package, "com.example.chat");
        assert_eq!(list[2].title, "Sam");
        assert_eq!(list[2].text, "See you at 6");
        assert_eq!(list[2].when_ms, None);
        let titles: Vec<_> = list[2].actions.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(titles, ["Mark as read", "Reply"]);
        assert!(list[1].actions.is_empty());
    }

    #[test]
    fn parses_multiline_extras_and_hex_flags() {
        let dump = "Current Notification Manager state:
  Notification List:
    NotificationRecord(0x1: pkg=com.chat user=UserHandle{0} id=1 tag=null importance=4 key=k1: Notification(channel=c))
      flags=0x202
      notification=
            when=1000/1000
            extras={
                android.title=String (Alice)
                android.text=String (Line 1
Line 2)
                android.reduced.images=Boolean (true)
            }
    NotificationRecord(0x2: pkg=com.mail user=UserHandle{0} id=2 tag=null importance=3 key=k2: Notification(channel=m))
      flags=0x0
      notification=
            when=2000/2000
            extras={
                android.title=String (Bob)
                android.text=String (Hello)
            }
";
        let list = parse(dump);
        assert_eq!(list.len(), 2);
        let first = list.iter().find(|n| n.key == "k1").unwrap();
        assert!(first.ongoing);
        assert!(first.group_summary);
        assert_eq!(first.text, "Line 1\nLine 2");
        let second = list.iter().find(|n| n.key == "k2").unwrap();
        assert!(!second.ongoing && !second.group_summary);
        assert_eq!(second.title, "Bob");
        assert_eq!(second.text, "Hello");
    }
}
