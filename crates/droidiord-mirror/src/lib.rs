//! In-app mirroring: DroiDiorD speaks the scrcpy protocol itself and decodes
//! the video, so phone screens and app windows render inside GPUI windows
//! instead of separate scrcpy.exe windows. No UI code lives here.

pub mod audio;
pub mod decode;
pub mod keys;
pub mod proto;
pub mod session;

pub use decode::Frame;
pub use proto::ControlMsg;
pub use session::{MirrorEvent, MirrorHandle, MirrorOptions};
