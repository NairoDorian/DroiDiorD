//! PC key names (GPUI's `Keystroke::key`) to Android keycodes. Like scrcpy's
//! default "mixed" mode: plain printable characters go as text, everything
//! else (navigation, editing, shortcuts with Ctrl/Alt) goes as key events.

use crate::proto::meta;

/// Android keycodes used by the desktop shell.
pub mod keycode {
    pub const HOME: u32 = 3;
    pub const BACK: u32 = 4;
    pub const APP_SWITCH: u32 = 187;
    pub const POWER: u32 = 26;
    pub const VOLUME_UP: u32 = 24;
    pub const VOLUME_DOWN: u32 = 25;
}

/// The Android keycode for a GPUI key name, if it has one.
pub fn android_keycode(key: &str) -> Option<u32> {
    let code = match key {
        "enter" => 66,
        "backspace" => 67,
        "delete" => 112,
        "tab" => 61,
        "escape" => 111,
        "space" => 62,
        "up" => 19,
        "down" => 20,
        "left" => 21,
        "right" => 22,
        "home" => 122,
        "end" => 123,
        "pageup" => 92,
        "pagedown" => 93,
        "insert" => 124,
        "-" => 69,
        "=" => 70,
        "[" => 71,
        "]" => 72,
        "\\" => 73,
        ";" => 74,
        "'" => 75,
        "/" => 76,
        "," => 55,
        "." => 56,
        "`" => 68,
        _ => {
            let mut chars = key.chars();
            match (chars.next(), chars.next()) {
                (Some(c @ 'a'..='z'), None) => 29 + (c as u32 - 'a' as u32),
                (Some(c @ '0'..='9'), None) => 7 + (c as u32 - '0' as u32),
                _ => {
                    let n: u32 = key.strip_prefix('f')?.parse().ok()?;
                    if (1..=12).contains(&n) { 130 + n } else { return None }
                }
            }
        }
    };
    Some(code)
}

/// The Android keycode and implied shift state for a GPUI key name (handles
/// shifted US punctuation produced by GPUI on Windows when Shift is held).
pub fn android_keycode_shifted(key: &str) -> Option<(u32, bool)> {
    let shifted = match key {
        "!" => 8,   // 1
        "@" => 9,   // 2
        "#" => 10,  // 3
        "$" => 11,  // 4
        "%" => 12,  // 5
        "^" => 13,  // 6
        "&" => 14,  // 7
        "*" => 15,  // 8
        "(" => 16,  // 9
        ")" => 7,   // 0
        "_" => 69,  // -
        "+" => 70,  // =
        "{" => 71,  // [
        "}" => 72,  // ]
        "|" => 73,  // \
        ":" => 74,  // ;
        "\"" => 75, // '
        "?" => 76,  // /
        "<" => 55,  // ,
        ">" => 56,  // .
        "~" => 68,  // `
        _ => return android_keycode(key).map(|code| (code, false)),
    };
    Some((shifted, true))
}

/// Whether a key press should be sent as text instead of a key event.
pub fn sends_as_text(key: &str, ctrl: bool, alt: bool, platform: bool) -> bool {
    !ctrl && !alt && !platform && (key.chars().count() == 1 || key == "space")
}

pub fn metastate(shift: bool, ctrl: bool, alt: bool, platform: bool) -> u32 {
    let mut state = 0;
    if shift {
        state |= meta::SHIFT_ON;
    }
    if ctrl {
        state |= meta::CTRL_ON;
    }
    if alt {
        state |= meta::ALT_ON;
    }
    if platform {
        state |= meta::META_ON;
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters_digits_and_navigation() {
        assert_eq!(android_keycode("a"), Some(29));
        assert_eq!(android_keycode("z"), Some(54));
        assert_eq!(android_keycode("0"), Some(7));
        assert_eq!(android_keycode("enter"), Some(66));
        assert_eq!(android_keycode("f12"), Some(142));
        assert_eq!(android_keycode("f13"), None);
        assert_eq!(android_keycode("capslock"), None);
        assert_eq!(android_keycode_shifted("+"), Some((70, true)));
        assert_eq!(android_keycode_shifted("?"), Some((76, true)));
        assert_eq!(android_keycode_shifted("a"), Some((29, false)));
    }

    #[test]
    fn text_only_without_shortcut_modifiers() {
        assert!(sends_as_text("a", false, false, false));
        assert!(!sends_as_text("a", true, false, false));
        assert!(!sends_as_text("a", false, false, true));
        assert!(!sends_as_text("enter", false, false, false));
    }
}
