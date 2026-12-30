//! The scrcpy 5.0.1 wire protocol, client side.
//!
//! Byte layouts are copied from upstream `app/src/control_msg.c`,
//! `app/src/device_msg.c` and `app/src/demuxer.c`; the tests port
//! `app/tests/test_control_msg_serialize.c` so a protocol drift fails here.

use std::io::{self, Read};

/// `SC_POINTER_ID_MOUSE`: the pointer id scrcpy uses for a mouse.
pub const POINTER_ID_MOUSE: u64 = u64::MAX;
/// `SC_POINTER_ID_GENERIC_FINGER`: a touch pointer without its own id.
pub const POINTER_ID_GENERIC_FINGER: u64 = u64::MAX - 1;

const INJECT_TEXT_MAX: usize = 300;
const SCAN_FILE_PATH_MAX: usize = 256;
const CLIPBOARD_TEXT_MAX: usize = (1 << 18) - 14;

/// Android `KeyEvent` / `MotionEvent` actions.
pub mod action {
    pub const DOWN: u8 = 0;
    pub const UP: u8 = 1;
    pub const MOVE: u8 = 2;
    pub const HOVER_MOVE: u8 = 7;
}

/// Android `MotionEvent` button state bits.
pub mod button {
    pub const PRIMARY: u32 = 1 << 0;
    pub const SECONDARY: u32 = 1 << 1;
    pub const TERTIARY: u32 = 1 << 2;
    pub const BACK: u32 = 1 << 3;
    pub const FORWARD: u32 = 1 << 4;
}

/// Android `KeyEvent` meta state bits.
pub mod meta {
    pub const SHIFT_ON: u32 = 0x01;
    pub const ALT_ON: u32 = 0x02;
    pub const CTRL_ON: u32 = 0x1000;
    pub const META_ON: u32 = 0x10000;
}

/// A point on the device frame plus the frame size it refers to: the server
/// drops events whose size no longer matches the current frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub x: i32,
    pub y: i32,
    pub width: u16,
    pub height: u16,
}

/// A message from the PC to the device (the control socket).
#[derive(Debug, Clone, PartialEq)]
pub enum ControlMsg {
    InjectKeycode {
        action: u8,
        keycode: u32,
        repeat: u32,
        metastate: u32,
    },
    InjectText(String),
    InjectTouch {
        action: u8,
        pointer_id: u64,
        position: Position,
        pressure: f32,
        action_button: u32,
        buttons: u32,
    },
    /// `hscroll` / `vscroll` in notches, clamped to [-16, 16].
    InjectScroll {
        position: Position,
        hscroll: f32,
        vscroll: f32,
        buttons: u32,
    },
    BackOrScreenOn {
        action: u8,
    },
    ExpandNotificationPanel,
    ExpandSettingsPanel,
    CollapsePanels,
    /// `copy_key`: 0 none, 1 copy, 2 cut.
    GetClipboard {
        copy_key: u8,
    },
    SetClipboard {
        sequence: u64,
        paste: bool,
        text: String,
    },
    /// 0 off, 1 on (the physical screen; mirroring continues).
    SetDisplayPower {
        on: bool,
    },
    RotateDevice,
    OpenHardKeyboardSettings,
    /// Package name, or `+name` to force-stop first, or `?label` to match a label.
    StartApp(String),
    ResetVideo,
    /// Only for a `new_display` session started with `flex_display=true`.
    ResizeDisplay {
        width: u16,
        height: u16,
    },
    /// Ask the media scanner to index a file pushed to the device (shows it in Gallery/Files).
    ScanFile(String),
}

impl ControlMsg {
    pub fn type_id(&self) -> u8 {
        match self {
            ControlMsg::InjectKeycode { .. } => 0,
            ControlMsg::InjectText(_) => 1,
            ControlMsg::InjectTouch { .. } => 2,
            ControlMsg::InjectScroll { .. } => 3,
            ControlMsg::BackOrScreenOn { .. } => 4,
            ControlMsg::ExpandNotificationPanel => 5,
            ControlMsg::ExpandSettingsPanel => 6,
            ControlMsg::CollapsePanels => 7,
            ControlMsg::GetClipboard { .. } => 8,
            ControlMsg::SetClipboard { .. } => 9,
            ControlMsg::SetDisplayPower { .. } => 10,
            ControlMsg::RotateDevice => 11,
            ControlMsg::OpenHardKeyboardSettings => 15,
            ControlMsg::StartApp(_) => 16,
            ControlMsg::ResetVideo => 17,
            ControlMsg::ResizeDisplay { .. } => 21,
            ControlMsg::ScanFile(_) => 22,
        }
    }

    pub fn serialize(&self) -> Vec<u8> {
        let mut buf = vec![self.type_id()];
        match self {
            ControlMsg::InjectKeycode { action, keycode, repeat, metastate } => {
                buf.push(*action);
                buf.extend_from_slice(&keycode.to_be_bytes());
                buf.extend_from_slice(&repeat.to_be_bytes());
                buf.extend_from_slice(&metastate.to_be_bytes());
            }
            ControlMsg::InjectText(text) => write_string(&mut buf, text, INJECT_TEXT_MAX),
            ControlMsg::InjectTouch { action, pointer_id, position, pressure, action_button, buttons } => {
                buf.push(*action);
                buf.extend_from_slice(&pointer_id.to_be_bytes());
                write_position(&mut buf, position);
                buf.extend_from_slice(&float_to_u16fp(*pressure).to_be_bytes());
                buf.extend_from_slice(&action_button.to_be_bytes());
                buf.extend_from_slice(&buttons.to_be_bytes());
            }
            ControlMsg::InjectScroll { position, hscroll, vscroll, buttons } => {
                write_position(&mut buf, position);
                buf.extend_from_slice(&float_to_i16fp((hscroll / 16.0).clamp(-1.0, 1.0)).to_be_bytes());
                buf.extend_from_slice(&float_to_i16fp((vscroll / 16.0).clamp(-1.0, 1.0)).to_be_bytes());
                buf.extend_from_slice(&buttons.to_be_bytes());
            }
            ControlMsg::BackOrScreenOn { action } => buf.push(*action),
            ControlMsg::GetClipboard { copy_key } => buf.push(*copy_key),
            ControlMsg::SetClipboard { sequence, paste, text } => {
                buf.extend_from_slice(&sequence.to_be_bytes());
                buf.push(u8::from(*paste));
                write_string(&mut buf, text, CLIPBOARD_TEXT_MAX);
            }
            ControlMsg::SetDisplayPower { on } => buf.push(u8::from(*on)),
            ControlMsg::StartApp(name) => {
                let name = truncate_utf8(name, 255);
                buf.push(name.len() as u8);
                buf.extend_from_slice(name.as_bytes());
            }
            ControlMsg::ResizeDisplay { width, height } => {
                buf.extend_from_slice(&width.to_be_bytes());
                buf.extend_from_slice(&height.to_be_bytes());
            }
            ControlMsg::ScanFile(path) => write_string(&mut buf, path, SCAN_FILE_PATH_MAX),
            ControlMsg::ExpandNotificationPanel
            | ControlMsg::ExpandSettingsPanel
            | ControlMsg::CollapsePanels
            | ControlMsg::RotateDevice
            | ControlMsg::OpenHardKeyboardSettings
            | ControlMsg::ResetVideo => {}
        }
        buf
    }
}

fn write_position(buf: &mut Vec<u8>, p: &Position) {
    buf.extend_from_slice(&p.x.to_be_bytes());
    buf.extend_from_slice(&p.y.to_be_bytes());
    buf.extend_from_slice(&p.width.to_be_bytes());
    buf.extend_from_slice(&p.height.to_be_bytes());
}

/// 4-byte big-endian length, then the UTF-8 bytes (truncated on a char boundary).
fn write_string(buf: &mut Vec<u8>, text: &str, max: usize) {
    let text = truncate_utf8(text, max);
    buf.extend_from_slice(&(text.len() as u32).to_be_bytes());
    buf.extend_from_slice(text.as_bytes());
}

fn truncate_utf8(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn float_to_u16fp(f: f32) -> u16 {
    ((f.clamp(0.0, 1.0) * 65536.0) as u32).min(0xffff) as u16
}

fn float_to_i16fp(f: f32) -> i16 {
    ((f.clamp(-1.0, 1.0) * 32768.0) as i32).clamp(-0x8000, 0x7fff) as i16
}

/// A message from the device to the PC (read on the control socket).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceMsg {
    Clipboard(String),
    AckClipboard(u64),
    UhidOutput { id: u16, data: Vec<u8> },
}

impl DeviceMsg {
    pub fn read_from(r: &mut impl Read) -> io::Result<DeviceMsg> {
        match read_u8(r)? {
            0 => {
                let len = read_u32(r)? as usize;
                if len > 1 << 18 {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "clipboard message too large"));
                }
                let mut text = vec![0; len];
                r.read_exact(&mut text)?;
                Ok(DeviceMsg::Clipboard(String::from_utf8_lossy(&text).into_owned()))
            }
            1 => Ok(DeviceMsg::AckClipboard(read_u64(r)?)),
            2 => {
                let id = read_u16(r)?;
                let mut data = vec![0; read_u16(r)? as usize];
                r.read_exact(&mut data)?;
                Ok(DeviceMsg::UhidOutput { id, data })
            }
            other => Err(io::Error::new(io::ErrorKind::InvalidData, format!("unknown device message {other}"))),
        }
    }
}

/// Codec ids sent as the first 4 bytes of a stream (`demuxer.c`).
pub mod codec {
    pub const H264: u32 = 0x6832_3634; // "h264"
    pub const H265: u32 = 0x6832_3635; // "h265"
    pub const AV1: u32 = 0x0061_7631; // "av1"
    /// The device disabled the stream on purpose.
    pub const DISABLED: u32 = 0;
    /// The device could not configure the stream.
    pub const CONFIG_ERROR: u32 = 1;
}

const FLAG_CONFIG: u64 = 1 << 62;
const FLAG_KEY_FRAME: u64 = 1 << 61;
const PTS_MASK: u64 = FLAG_KEY_FRAME - 1;

/// One unit read from the video socket after the codec id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoUnit {
    /// The frame size changed (always the first unit). `client_resized` is set
    /// when the change answers a `ResizeDisplay` request.
    Session { width: u32, height: u32, client_resized: bool },
    /// A media packet. `config` packets (SPS/PPS) must be prepended to the
    /// next media packet before decoding.
    Packet { config: bool, key_frame: bool, pts: u64, data: Vec<u8> },
}

impl VideoUnit {
    pub fn read_from(r: &mut impl Read) -> io::Result<VideoUnit> {
        let mut header = [0u8; 12];
        r.read_exact(&mut header)?;
        if header[0] & 0x80 != 0 {
            let width = u32::from_be_bytes(header[4..8].try_into().unwrap());
            let height = u32::from_be_bytes(header[8..12].try_into().unwrap());
            if width == 0 || height == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid session dimensions {width}x{height}"),
                ));
            }
            return Ok(VideoUnit::Session { width, height, client_resized: header[3] & 1 != 0 });
        }
        let pts_flags = u64::from_be_bytes(header[0..8].try_into().unwrap());
        let len = u32::from_be_bytes(header[8..12].try_into().unwrap()) as usize;
        if len == 0 || len > 64 << 20 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("bad packet length {len}")));
        }
        let mut data = vec![0; len];
        r.read_exact(&mut data)?;
        Ok(VideoUnit::Packet {
            config: pts_flags & FLAG_CONFIG != 0,
            key_frame: pts_flags & FLAG_KEY_FRAME != 0,
            pts: pts_flags & PTS_MASK,
            data,
        })
    }
}

pub fn read_u8(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

fn read_u16(r: &mut impl Read) -> io::Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)?;
    Ok(u16::from_be_bytes(b))
}

pub fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_be_bytes(b))
}

fn read_u64(r: &mut impl Read) -> io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_be_bytes(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    const POS: Position = Position { x: 100, y: 200, width: 1080, height: 1920 };

    #[test]
    fn keycode_matches_upstream() {
        let msg = ControlMsg::InjectKeycode { action: action::UP, keycode: 66, repeat: 5, metastate: 0x41 };
        assert_eq!(msg.serialize(), [0, 1, 0, 0, 0, 0x42, 0, 0, 0, 5, 0, 0, 0, 0x41]);
    }

    #[test]
    fn text_matches_upstream() {
        assert_eq!(ControlMsg::InjectText("hello, world!".into()).serialize()[..5], [1, 0, 0, 0, 13]);
        let long = "a".repeat(400);
        assert_eq!(ControlMsg::InjectText(long).serialize().len(), 1 + 4 + 300);
    }

    #[test]
    fn touch_matches_upstream() {
        let msg = ControlMsg::InjectTouch {
            action: action::DOWN,
            pointer_id: 0x1234_5678_8765_4321,
            position: POS,
            pressure: 1.0,
            action_button: button::PRIMARY,
            buttons: button::PRIMARY,
        };
        let expected = [
            2, 0, 0x12, 0x34, 0x56, 0x78, 0x87, 0x65, 0x43, 0x21, 0, 0, 0, 0x64, 0, 0, 0, 0xc8, 0x04, 0x38, 0x07, 0x80,
            0xff, 0xff, 0, 0, 0, 1, 0, 0, 0, 1,
        ];
        assert_eq!(msg.serialize(), expected);
    }

    #[test]
    fn scroll_matches_upstream() {
        let msg = ControlMsg::InjectScroll {
            position: Position { x: 260, y: 1026, width: 1080, height: 1920 },
            hscroll: 16.0,
            vscroll: -16.0,
            buttons: 1,
        };
        let expected = [3, 0, 0, 1, 4, 0, 0, 4, 2, 0x04, 0x38, 0x07, 0x80, 0x7f, 0xff, 0x80, 0x00, 0, 0, 0, 1];
        assert_eq!(msg.serialize(), expected);
    }

    #[test]
    fn small_messages_match_upstream() {
        assert_eq!(ControlMsg::BackOrScreenOn { action: action::UP }.serialize(), [4, 1]);
        assert_eq!(ControlMsg::GetClipboard { copy_key: 2 }.serialize(), [8, 2]);
        assert_eq!(ControlMsg::SetDisplayPower { on: true }.serialize(), [10, 1]);
        assert_eq!(ControlMsg::ResetVideo.serialize(), [17]);
        assert_eq!(ControlMsg::ResizeDisplay { width: 1920, height: 1080 }.serialize(), [21, 0x07, 0x80, 0x04, 0x38]);
        assert_eq!(ControlMsg::StartApp("org.x".into()).serialize(), [16, 5, b'o', b'r', b'g', b'.', b'x']);
        assert_eq!(ControlMsg::ScanFile("/a".into()).serialize(), [22, 0, 0, 0, 2, b'/', b'a']);
    }

    #[test]
    fn set_clipboard_matches_upstream() {
        let msg = ControlMsg::SetClipboard { sequence: 0x0102_0304_0506_0708, paste: true, text: "hi".into() };
        assert_eq!(msg.serialize(), [9, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 0, 0, 2, b'h', b'i']);
    }

    #[test]
    fn truncation_keeps_char_boundaries() {
        let text = format!("{}é", "a".repeat(299)); // é is 2 bytes and straddles 300
        let bytes = ControlMsg::InjectText(text).serialize();
        assert_eq!(&bytes[1..5], &299u32.to_be_bytes());
    }

    #[test]
    fn device_messages_parse() {
        let mut clip: &[u8] = &[0, 0, 0, 0, 3, b'a', b'b', b'c'];
        assert_eq!(DeviceMsg::read_from(&mut clip).unwrap(), DeviceMsg::Clipboard("abc".into()));
        let mut ack: &[u8] = &[1, 0, 0, 0, 0, 0, 0, 0, 9];
        assert_eq!(DeviceMsg::read_from(&mut ack).unwrap(), DeviceMsg::AckClipboard(9));
    }

    #[test]
    fn video_units_parse() {
        let mut bytes = vec![0x80, 0, 0, 1, 0, 0, 0x04, 0x38, 0, 0, 0x09, 0x60];
        let pts_flags: u64 = FLAG_CONFIG | 42;
        bytes.extend_from_slice(&pts_flags.to_be_bytes());
        bytes.extend_from_slice(&3u32.to_be_bytes());
        bytes.extend_from_slice(&[7, 8, 9]);
        let mut r: &[u8] = &bytes;
        assert_eq!(
            VideoUnit::read_from(&mut r).unwrap(),
            VideoUnit::Session { width: 1080, height: 2400, client_resized: true }
        );
        assert_eq!(
            VideoUnit::read_from(&mut r).unwrap(),
            VideoUnit::Packet { config: true, key_frame: false, pts: 42, data: vec![7, 8, 9] }
        );
    }

    #[test]
    fn rejects_zero_dimension_session_header() {
        let zero_w = [0x80u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x04, 0x38];
        assert!(VideoUnit::read_from(&mut zero_w.as_slice()).is_err());
        let zero_h = [0x80u8, 0, 0, 0, 0, 0, 0x04, 0x38, 0, 0, 0, 0];
        assert!(VideoUnit::read_from(&mut zero_h.as_slice()).is_err());
    }
}
