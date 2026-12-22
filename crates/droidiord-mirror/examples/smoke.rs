//! End-to-end check of the built-in mirror engine against a real device or an
//! emulator, without the GUI:
//!
//! ```text
//! cargo run -p droidiord-mirror --example smoke -- <serial> [out-dir] [--app <package>]
//! ```
//!
//! Starts a session (the main display, or `--app` on a new resizable virtual
//! display), counts decoded frames, sends a tap, a scroll and a display resize,
//! and writes the first and last frames as PPM files into `out-dir`.

use droidiord_mirror::proto::{Position, action, button};
use droidiord_mirror::{ControlMsg, Frame, MirrorEvent, MirrorOptions, session};
use std::time::{Duration, Instant};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let serial = args.first().cloned().ok_or("usage: smoke <serial> [out-dir] [--app <package>]")?;
    let out = std::path::PathBuf::from(args.get(1).filter(|a| !a.starts_with("--")).cloned().unwrap_or(".".into()));
    let app = args.iter().position(|a| a == "--app").and_then(|i| args.get(i + 1)).cloned();

    let handle_serial = serial.clone();
    let options = MirrorOptions {
        serial,
        max_size: if app.is_some() { 0 } else { 1280 },
        new_display: app.as_ref().map(|_| "1280x800/160".into()),
        start_app: app.clone(),
        stay_awake: true,
        ..Default::default()
    };
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let started = Instant::now();
    let handle = session::start(options, tx)?;
    println!("session started in {:?}", started.elapsed());

    let mut frames = 0;
    let mut first: Option<Frame> = None;
    let mut last: Option<Frame> = None;
    let mut sent_input = false;
    let mut resized = false;
    // Input and resizes wait for the first frame: before it the server has no
    // capture yet (scrcpy-server 5.0.1 throws on a resize then and ends the session).
    let mut first_at: Option<Instant> = None;
    let deadline = Instant::now() + Duration::from_secs(40);
    while Instant::now() < deadline {
        let event = match rx.try_recv() {
            Ok(event) => event,
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Err(e) => return Err(format!("event channel: {e}")),
        };
        match event {
            MirrorEvent::Connected { device_name } => println!("connected: {device_name}"),
            MirrorEvent::Frame => {
                let Some(frame) = handle.take_frame() else { continue };
                frames += 1;
                if first.is_none() {
                    println!("first frame {}x{} after {:?}", frame.width, frame.height, started.elapsed());
                    first = Some(frame.clone());
                    first_at = Some(Instant::now());
                }
                last = Some(frame);
            }
            MirrorEvent::Clipboard(text) => println!("clipboard: {text}"),
            MirrorEvent::Log(line) => println!("server: {line}"),
            MirrorEvent::Ended(reason) => {
                println!("ended: {reason:?}");
                break;
            }
        }
        let Some(elapsed) = first_at.map(|t| t.elapsed()) else { continue };
        if !sent_input && elapsed > Duration::from_secs(2) {
            sent_input = true;
            let (w, h) = handle.frame_size();
            let position = Position { x: w as i32 / 2, y: h as i32 / 2, width: w as u16, height: h as u16 };
            for act in [action::DOWN, action::UP] {
                handle.send(ControlMsg::InjectTouch {
                    action: act,
                    pointer_id: droidiord_mirror::proto::POINTER_ID_MOUSE,
                    position,
                    pressure: if act == action::UP { 0.0 } else { 1.0 },
                    action_button: button::PRIMARY,
                    buttons: if act == action::UP { 0 } else { button::PRIMARY },
                });
            }
            handle.send(ControlMsg::InjectScroll { position, hscroll: 0.0, vscroll: -2.0, buttons: 0 });
            println!("sent tap + scroll at {position:?}");
        }
        if app.is_some() && !resized && elapsed > Duration::from_secs(4) {
            resized = true;
            handle.send(ControlMsg::ResizeDisplay { width: 960, height: 1200 });
            handle.send(ControlMsg::ResetVideo);
            println!("sent resize to 960x1200");
        }
    }
    let (w, h) = handle.frame_size();
    println!("frames decoded: {frames}; final frame size {w}x{h}");
    // What runs where right now: shows whether the app is still on top of its display.
    if let Ok(adb) = droidiord_core::adb::require_adb()
        && let Ok(out) = std::process::Command::new(adb)
            .args(["-s", &handle_serial, "shell", "dumpsys", "activity", "activities"])
            .output()
    {
        for task in droidiord_core::tasks::parse(&String::from_utf8_lossy(&out.stdout)) {
            println!("task: display {} #{} {} visible={}", task.display_id, task.task_id, task.activity, task.visible);
        }
    }
    for (name, frame) in [("first", first), ("last", last)] {
        if let Some(frame) = frame {
            let path = out.join(format!("smoke-{name}.ppm"));
            write_ppm(&path, &frame).map_err(|e| e.to_string())?;
            println!("wrote {}", path.display());
        }
    }
    handle.stop();
    std::thread::sleep(Duration::from_millis(1200));
    // Server lines that arrived after the end (the reason it stopped, usually).
    while let Ok(event) = rx.try_recv() {
        if let MirrorEvent::Log(line) = event {
            println!("server: {line}");
        }
    }
    if frames == 0 { Err("no frame was decoded".into()) } else { Ok(()) }
}

fn write_ppm(path: &std::path::Path, frame: &Frame) -> std::io::Result<()> {
    let mut bytes = format!("P6\n{} {}\n255\n", frame.width, frame.height).into_bytes();
    for px in frame.bgra.as_chunks::<4>().0 {
        bytes.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    std::fs::write(path, bytes)
}
