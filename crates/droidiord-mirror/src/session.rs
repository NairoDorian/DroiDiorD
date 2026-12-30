//! One in-app mirror session: start the scrcpy server on the device, connect
//! its sockets through `adb forward`, decode video on a thread, and send
//! control messages. Mirrors upstream `app/src/server.c` (tunnel_forward mode).

use crate::decode::{Frame, H264Decoder};
use crate::proto::{self, ControlMsg, DeviceMsg, VideoUnit};
use droidiord_core::process::std_command;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

const DEVICE_NAME_LEN: usize = 64;
/// Consecutive decoder failures tolerated before the session gives up.
const MAX_DECODER_RESETS: u32 = 3;
/// With a stream announced but no frame after this long, ask the encoder to
/// restart (some encoders stall on a new or resized display; Android-Dex #103).
const STALL_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_STALL_RESETS: u32 = 3;
/// Drop the Media Foundation decoder after a window/pane stays hidden this long (control socket stays open).
const PARK_AFTER: Duration = Duration::from_secs(3);

/// Where one session's server jar lives on the device. The server's cleanup
/// process deletes its own jar as soon as it starts (`CleanUp.unlinkSelf`), so
/// a path shared by two sessions would be deleted under a window still starting.
fn device_jar(scid: u32) -> String {
    format!("/data/local/tmp/scrcpy-server-{scid:08x}.jar")
}

/// What to show. Every field maps to one scrcpy-server option.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MirrorOptions {
    pub serial: String,
    /// Longest side of the main-display stream; 0 keeps the device size.
    pub max_size: u16,
    pub video_bit_rate: Option<u32>,
    pub max_fps: Option<u16>,
    /// `WIDTHxHEIGHT/DPI` for a new virtual display (an app window).
    pub new_display: Option<String>,
    /// Package to start once connected (with `new_display`, it opens there).
    pub start_app: Option<String>,
    /// Keep the device awake while mirroring.
    pub stay_awake: bool,
    /// Forward 48 kHz stereo raw PCM audio via WASAPI (only one session per device can capture).
    pub audio: bool,
}

impl MirrorOptions {
    /// The server arguments after the version, in upstream's spelling.
    pub fn server_args(&self, scid: u32) -> Vec<String> {
        let mut args = vec![
            format!("scid={scid:08x}"),
            "log_level=info".into(),
            "tunnel_forward=true".into(),
            if self.audio { "audio=true".into() } else { "audio=false".into() },
            "video_codec=h264".into(),
            // Media Foundation needs even sizes; 8 matches scrcpy's default.
            "min_size_alignment=8".into(),
        ];
        if self.audio {
            args.push("audio_codec=raw".into());
        }
        if self.max_size > 0 {
            args.push(format!("max_size={}", self.max_size));
        }
        if let Some(rate) = self.video_bit_rate {
            args.push(format!("video_bit_rate={rate}"));
        }
        if let Some(fps) = self.max_fps {
            args.push(format!("max_fps={fps}"));
        }
        if self.stay_awake {
            args.push("stay_awake=true".into());
        }
        if let Some(display) = &self.new_display {
            args.push(format!("new_display={display}"));
            // The window can resize the display (ResizeDisplay) and the
            // display stays alive while the app is in the background.
            args.extend(["flex_display=true", "keep_active=true", "vd_destroy_content=false"].map(String::from));
            // Samsung One UI throws on `local` IME policy for virtual displays.
            args.push("display_ime_policy=fallback".into());
        }
        args
    }
}

/// Updates a session reports to the UI.
#[derive(Debug, Clone)]
pub enum MirrorEvent {
    Connected {
        device_name: String,
    },
    /// A new frame is in [`MirrorHandle::take_frame`]. Sent at most once until taken.
    Frame,
    Clipboard(String),
    Log(String),
    /// The session is over; `None` means it was stopped on purpose.
    Ended(Option<String>),
}

/// The UI's side of a running session.
pub struct MirrorHandle {
    control: mpsc::Sender<ControlMsg>,
    latest: Arc<Mutex<Option<Frame>>>,
    frame_pending: Arc<AtomicBool>,
    /// Incremented on every `VideoUnit::Session` (0 until announced).
    session_gen: Arc<AtomicU64>,
    /// Frames decoded in the current `session_gen` (the stall watchdog reads it).
    session_frames: Arc<AtomicU64>,
    /// Nobody shows the picture: frames are decoded but not converted or published.
    hidden: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    audio_enabled: bool,
    stopping: Arc<AtomicBool>,
    sockets: Vec<TcpStream>,
    server: Arc<Mutex<Option<Child>>>,
    /// Device frame size of the newest frame (for input mapping).
    size: Arc<Mutex<(u32, u32)>>,
}

impl MirrorHandle {
    pub fn send(&self, msg: ControlMsg) {
        let _ = self.control.send(msg);
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    pub fn has_audio(&self) -> bool {
        self.audio_enabled
    }

    /// The newest decoded frame, if one arrived since the last call.
    pub fn take_frame(&self) -> Option<Frame> {
        self.frame_pending.store(false, Ordering::Release);
        self.latest.lock().ok()?.take()
    }

    /// Hidden (a minimized or covered pane), the session keeps decoding to stay in step with
    /// the stream but skips the per-frame conversion. Shown again (after a stream has been
    /// announced), it asks for a key frame so a current picture arrives even on a static screen.
    pub fn set_hidden(&self, hidden: bool) {
        if self.hidden.swap(hidden, Ordering::AcqRel) && !hidden && self.session_gen.load(Ordering::Acquire) > 0 {
            self.send(ControlMsg::ResetVideo);
        }
    }

    pub fn frame_size(&self) -> (u32, u32) {
        self.size.lock().map(|s| *s).unwrap_or((0, 0))
    }

    pub fn stop(&self) {
        self.stopping.store(true, Ordering::Release);
        for socket in &self.sockets {
            let _ = socket.shutdown(Shutdown::Both);
        }
        if let Some(mut child) = self.server.lock().ok().and_then(|mut c| c.take()) {
            // The server exits once its sockets close; like upstream, allow it 1 s
            // (to restore device settings) before killing adb. Never block the caller (UI).
            std::thread::spawn(move || {
                for _ in 0..20 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

impl Drop for MirrorHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn adb(serial: &str) -> std::process::Command {
    let mut command = std_command(&droidiord_core::adb::adb_bin());
    command.args(["-s", serial]);
    command
}

fn run_adb(serial: &str, args: &[&str]) -> Result<String, String> {
    let output = adb(serial).args(args).output().map_err(|e| format!("adb: {e}"))?;
    let text = droidiord_core::adb::combined_output(&output);
    if output.status.success() { Ok(text) } else { Err(format!("adb {}: {text}", args.join(" "))) }
}

/// The scrcpy-server file shipped next to scrcpy, and its version (the server
/// refuses a client whose version differs, and this engine speaks scrcpy 4.0+/5.x).
pub fn server_file() -> Result<(std::path::PathBuf, String), String> {
    let scrcpy = droidiord_core::scrcpy::resolve_binary("scrcpy", None).ok_or("scrcpy is not installed")?;
    let server = scrcpy.with_file_name("scrcpy-server");
    if !server.exists() {
        return Err(format!("{} is missing", server.display()));
    }
    let output = std_command(&scrcpy.display().to_string())
        .arg("--version")
        .output()
        .map_err(|e| format!("scrcpy --version: {e}"))?;
    if !output.status.success() {
        return Err(format!("scrcpy --version failed: {}", droidiord_core::adb::combined_output(&output)));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let version = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or("could not read the scrcpy version")?
        .to_string();
    match droidiord_core::system::parse_version(&version) {
        Some(v) if v >= (4, 0, 0) => Ok((server, version)),
        _ => Err(format!("in-app mirroring requires scrcpy 4.0 or newer (found {version})")),
    }
}

struct ChildGuard {
    server: Arc<Mutex<Option<Child>>>,
    armed: bool,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.armed
            && let Some(mut child) = self.server.lock().ok().and_then(|mut c| c.take())
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Starts a session. Blocking (adb calls and connection retries take up to a
/// few seconds): call it from a background thread.
pub fn start(options: MirrorOptions, events: UnboundedSender<MirrorEvent>) -> Result<MirrorHandle, String> {
    start_cancellable(options, events, Arc::new(AtomicBool::new(false)))
}

/// Like [`start`], but stops promptly if `cancel` flips to `true`.
pub fn start_cancellable(
    options: MirrorOptions,
    events: UnboundedSender<MirrorEvent>,
    cancel: Arc<AtomicBool>,
) -> Result<MirrorHandle, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("cancelled".into());
    }
    let serial = options.serial.clone();
    let (server_path, version) = server_file()?;
    let scid = rand_scid();
    let jar = device_jar(scid);
    run_adb(&serial, &["push", &server_path.display().to_string(), &jar])?;
    // On failure before the server started its cleanup process, nothing deletes the jar.
    let remove_jar = |serial: &str| {
        let _ = run_adb(serial, &["shell", "rm", "-f", &jar]);
    };

    if cancel.load(Ordering::Acquire) {
        remove_jar(&serial);
        return Err("cancelled".into());
    }

    let socket_name = format!("localabstract:scrcpy_{scid:08x}");
    let port: u16 = match run_adb(&serial, &["forward", "tcp:0", &socket_name])
        .and_then(|out| out.trim().parse().map_err(|_| "adb forward did not return a port".to_string()))
    {
        Ok(port) => port,
        Err(e) => {
            remove_jar(&serial);
            return Err(e);
        }
    };
    // The forward is only needed to connect; remove it whatever happens next.
    let remove_forward = |serial: &str| {
        let _ = run_adb(serial, &["forward", "--remove", &format!("tcp:{port}")]);
    };

    let mut command = adb(&serial);
    command
        .args(["shell", &format!("CLASSPATH={jar}"), "app_process", "/", "com.genymobile.scrcpy.Server"])
        .arg(&version)
        .args(options.server_args(scid))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => {
            droidiord_core::process::tie_to_app(&child);
            child
        }
        Err(e) => {
            remove_forward(&serial);
            remove_jar(&serial);
            return Err(format!("start scrcpy-server: {e}"));
        }
    };
    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let events = events.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = events.send(MirrorEvent::Log(line));
            }
        });
    }
    let server = Arc::new(Mutex::new(Some(child)));
    let mut child_guard = ChildGuard { server: server.clone(), armed: true };

    let want_audio = options.audio;
    let connected = connect(port, &server, &cancel).and_then(|video| {
        // scrcpy tunnel_forward server accepts sockets in order: video -> (audio) -> control.
        let audio = if want_audio {
            Some(TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("audio socket: {e}"))?)
        } else {
            None
        };
        let control = TcpStream::connect(("127.0.0.1", port)).map_err(|e| format!("control socket: {e}"))?;
        // Input must not wait for Nagle's algorithm (upstream sets it on control only).
        let _ = control.set_nodelay(true);
        Ok((video, audio, control))
    });
    remove_forward(&serial);
    let (mut video, audio, control) = match connected {
        Ok(sockets) => sockets,
        Err(e) => {
            remove_jar(&serial);
            return Err(e);
        }
    };
    let _ = video.set_read_timeout(Some(Duration::from_secs(5)));
    let mut name = [0u8; DEVICE_NAME_LEN];
    if let Err(e) = video.read_exact(&mut name) {
        remove_jar(&serial);
        return Err(format!("device name: {e}"));
    }
    let _ = video.set_read_timeout(None);

    let device_name = String::from_utf8_lossy(&name).trim_end_matches('\0').to_string();
    let _ = events.send(MirrorEvent::Connected { device_name });

    let (control_tx, control_rx) = mpsc::channel::<ControlMsg>();
    let video_shutdown = video.try_clone().map_err(|e| e.to_string())?;
    let control_shutdown = control.try_clone().map_err(|e| e.to_string())?;
    let mut writer = control.try_clone().map_err(|e| e.to_string())?;
    let mut sockets = vec![
        video_shutdown.try_clone().map_err(|e| e.to_string())?,
        control_shutdown.try_clone().map_err(|e| e.to_string())?,
    ];
    let audio_enabled = audio.is_some();
    let audio_shutdown = audio.as_ref().and_then(|a| a.try_clone().ok());
    if let Some(a) = &audio {
        sockets.push(a.try_clone().map_err(|e| e.to_string())?);
    }

    let handle = MirrorHandle {
        control: control_tx,
        latest: Arc::default(),
        frame_pending: Arc::default(),
        session_gen: Arc::default(),
        session_frames: Arc::default(),
        hidden: Arc::default(),
        muted: Arc::default(),
        audio_enabled,
        stopping: Arc::default(),
        sockets,
        server,
        size: Arc::default(),
    };
    child_guard.armed = false;

    if let Some(audio_sock) = audio {
        let muted = handle.muted.clone();
        let stopping = handle.stopping.clone();
        let ev = events.clone();
        let _ = std::thread::Builder::new()
            .name(format!("mirror-audio-{serial}"))
            .spawn(move || crate::audio::run_audio_stream(audio_sock, muted, stopping, ev));
    }

    // Control writer.
    std::thread::spawn(move || {
        for msg in control_rx {
            if writer.write_all(&msg.serialize()).is_err() {
                break;
            }
        }
    });
    // Device messages (clipboard). Closing this socket unexpectedly also wakes video_loop.
    let mut reader = BufReader::new(control);
    let clip_events = events.clone();
    let reader_stopping = handle.stopping.clone();
    let reader_video = video_shutdown.try_clone().ok();
    std::thread::spawn(move || {
        while let Ok(msg) = DeviceMsg::read_from(&mut reader) {
            if let DeviceMsg::Clipboard(text) = msg {
                let _ = clip_events.send(MirrorEvent::Clipboard(text));
            }
        }
        if !reader_stopping.swap(true, Ordering::AcqRel)
            && let Some(sock) = reader_video
        {
            let _ = sock.shutdown(Shutdown::Both);
        }
    });
    // Video: demux, decode, publish the newest frame.
    let sink = Sink {
        latest: handle.latest.clone(),
        pending: handle.frame_pending.clone(),
        session_gen: handle.session_gen.clone(),
        session_frames: handle.session_frames.clone(),
        hidden: handle.hidden.clone(),
        size: handle.size.clone(),
    };
    spawn_stall_watchdog(sink.clone(), handle.stopping.clone(), handle.control.clone(), events.clone());
    let stopping = handle.stopping.clone();
    let control = handle.control.clone();
    let start_app = options.start_app.filter(|a| !a.is_empty());
    std::thread::Builder::new()
        .name(format!("mirror-video-{serial}"))
        .spawn(move || {
            let result = video_loop(BufReader::with_capacity(1 << 20, video), &sink, &control, start_app, &events);
            let was_stopping = stopping.swap(true, Ordering::AcqRel);
            let _ = video_shutdown.shutdown(Shutdown::Both);
            let _ = control_shutdown.shutdown(Shutdown::Both);
            if let Some(audio_sock) = audio_shutdown {
                let _ = audio_sock.shutdown(Shutdown::Both);
            }
            let reason = if was_stopping {
                None
            } else {
                Some(result.err().unwrap_or_else(|| "the device closed the stream".into()))
            };
            let _ = events.send(MirrorEvent::Ended(reason));
        })
        .map_err(|e| e.to_string())?;

    Ok(handle)
}

/// `connect_and_read_byte` with upstream's retry policy (100 x 100 ms): adb
/// accepts the TCP connection before the server listens, so only the dummy
/// byte proves the server is there. Stops promptly if the server exits or `cancel` is set.
fn connect(port: u16, server: &Arc<Mutex<Option<Child>>>, cancel: &AtomicBool) -> Result<TcpStream, String> {
    let mut last = String::new();
    for _ in 0..100 {
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        if let Ok(mut guard) = server.lock()
            && let Some(child) = guard.as_mut()
            && let Ok(Some(status)) = child.try_wait()
        {
            return Err(format!("scrcpy-server exited early ({status})"));
        }
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut socket) => {
                let _ = socket.set_read_timeout(Some(Duration::from_secs(2)));
                let mut byte = [0u8; 1];
                if socket.read_exact(&mut byte).is_ok() {
                    let _ = socket.set_read_timeout(None);
                    return Ok(socket);
                }
                last = "the server closed the connection".into();
            }
            Err(e) => last = e.to_string(),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("could not connect to scrcpy-server: {last}"))
}

fn video_loop(
    mut video: impl Read,
    sink: &Sink,
    control: &mpsc::Sender<ControlMsg>,
    mut start_app: Option<String>,
    events: &UnboundedSender<MirrorEvent>,
) -> Result<(), String> {
    let _com = crate::decode::init_com_thread();
    let codec = proto::read_u32(&mut video).map_err(|e| format!("codec: {e}"))?;
    match codec {
        proto::codec::H264 => {}
        proto::codec::DISABLED => return Err("the device disabled video".into()),
        proto::codec::CONFIG_ERROR => return Err("the device could not configure the encoder".into()),
        other => return Err(format!("unsupported codec 0x{other:08x}")),
    }
    let mut decoder: Option<H264Decoder> = None;
    let mut session = (0, 0);
    let mut feed = Feed::default();
    let mut resets = 0;
    let mut hidden_since: Option<std::time::Instant> = None;
    loop {
        match VideoUnit::read_from(&mut video).map_err(|e| e.to_string())? {
            VideoUnit::Session { width, height, .. } => {
                // A new size restarts the encoder: a fresh decoder avoids stale state unless hidden & parked.
                session = (width, height);
                feed = Feed::default();
                let parked = hidden_since.is_some_and(|t| t.elapsed() >= PARK_AFTER);
                decoder = if parked { None } else { Some(H264Decoder::new(width, height)?) };
                if let Ok(mut s) = sink.size.lock() {
                    *s = session;
                }
                sink.session_frames.store(0, Ordering::Release);
                sink.session_gen.fetch_add(1, Ordering::AcqRel);
                // Only now does a `new_display` exist; sent earlier the server answers
                // "No known display id to start app" (seen on Android 15).
                if let Some(app) = start_app.take() {
                    let _ = control.send(ControlMsg::StartApp(app));
                }
            }
            VideoUnit::Packet { config, key_frame, data, .. } => {
                let hidden = sink.hidden.load(Ordering::Acquire);
                if hidden {
                    let since = hidden_since.get_or_insert_with(std::time::Instant::now);
                    if decoder.is_some() && since.elapsed() >= PARK_AFTER {
                        decoder = None;
                        feed.failed();
                        let _ = events.send(MirrorEvent::Log("decoder parked while off-screen".into()));
                    }
                    if decoder.is_none() {
                        feed.observe_while_parked(config, data);
                        continue;
                    }
                } else {
                    hidden_since = None;
                }
                let Some(unit) = feed.packet(config, key_frame, data) else { continue };
                if decoder.is_none() && session.0 > 0 && session.1 > 0 {
                    decoder = Some(H264Decoder::new(session.0, session.1)?);
                }
                let Some(active) = decoder.as_mut() else { continue };
                match active.decode(&unit, !hidden) {
                    Ok(decoded) => {
                        if decoded.decoded > 0 {
                            resets = 0;
                            sink.session_frames.fetch_add(u64::from(decoded.decoded), Ordering::AcqRel);
                        }
                        if let Some(frame) = decoded.frame {
                            if let Ok(mut slot) = sink.latest.lock() {
                                *slot = Some(frame);
                            }
                            if !sink.pending.swap(true, Ordering::AcqRel) {
                                let _ = events.send(MirrorEvent::Frame);
                            }
                        }
                    }
                    Err(e) => {
                        resets += 1;
                        if resets > MAX_DECODER_RESETS {
                            return Err(e);
                        }
                        let _ = events.send(MirrorEvent::Log(format!("decoder error, restarting it: {e}")));
                        decoder = Some(H264Decoder::new(session.0, session.1)?);
                        feed.failed();
                        // A periodic key frame can be 10 s away: ask the encoder for one now.
                        let _ = control.send(ControlMsg::ResetVideo);
                    }
                }
            }
        }
    }
}

/// Where the video thread publishes its results (shared with [`MirrorHandle`]).
#[derive(Clone)]
struct Sink {
    latest: Arc<Mutex<Option<Frame>>>,
    pending: Arc<AtomicBool>,
    session_gen: Arc<AtomicU64>,
    session_frames: Arc<AtomicU64>,
    hidden: Arc<AtomicBool>,
    size: Arc<Mutex<(u32, u32)>>,
}

/// Monitors every announced stream (`session_gen`, including resizes): if no frame decodes
/// within [`STALL_TIMEOUT`], send `ResetVideo` (up to [`MAX_STALL_RESETS`] times per generation).
fn spawn_stall_watchdog(
    sink: Sink,
    stopping: Arc<AtomicBool>,
    control: mpsc::Sender<ControlMsg>,
    events: UnboundedSender<MirrorEvent>,
) {
    std::thread::spawn(move || {
        let mut last_gen = 0u64;
        let mut resets = 0u32;
        let mut announced_for = Duration::ZERO;
        let tick = Duration::from_millis(250);
        while !stopping.load(Ordering::Acquire) {
            std::thread::sleep(tick);
            let current_gen = sink.session_gen.load(Ordering::Acquire);
            if current_gen == 0 {
                continue;
            }
            if current_gen != last_gen {
                last_gen = current_gen;
                resets = 0;
                announced_for = Duration::ZERO;
            }
            if sink.hidden.load(Ordering::Acquire) {
                announced_for = Duration::ZERO;
                continue;
            }
            if sink.session_frames.load(Ordering::Acquire) > 0 || resets >= MAX_STALL_RESETS {
                announced_for = Duration::ZERO;
                continue;
            }
            announced_for += tick;
            if announced_for >= STALL_TIMEOUT {
                announced_for = Duration::ZERO;
                resets += 1;
                let _ = events.send(MirrorEvent::Log(format!("no video yet; restarting the encoder ({resets})")));
                if control.send(ControlMsg::ResetVideo).is_err() {
                    return;
                }
            }
        }
    });
}

/// Decides what reaches the decoder: the stored codec config goes in front of
/// every stream start (as upstream 5.1 does), and after a decoder failure
/// packets are dropped until something it can start from arrives.
#[derive(Default)]
struct Feed {
    config: Vec<u8>,
    /// A config arrived and the next packet starts a new stream (MediaCodec
    /// always follows config with a sync frame, flagged or not).
    fresh_config: bool,
    need_key: bool,
}

impl Feed {
    /// The access unit to decode for one packet, or `None` to skip it.
    fn packet(&mut self, config: bool, key_frame: bool, data: Vec<u8>) -> Option<Vec<u8>> {
        if config {
            self.config = data;
            self.fresh_config = true;
            return None;
        }
        let starts_stream = key_frame || std::mem::take(&mut self.fresh_config);
        if self.need_key && !starts_stream {
            return None;
        }
        self.need_key = false;
        if starts_stream && !self.config.is_empty() {
            let mut unit = self.config.clone();
            unit.extend_from_slice(&data);
            Some(unit)
        } else {
            Some(data)
        }
    }

    /// The decoder was rebuilt or parked: wait for a key frame or a new config.
    fn failed(&mut self) {
        self.need_key = true;
        self.fresh_config = false;
    }

    /// While the decoder is parked off-screen, keep the latest SPS/PPS config packet without decoding.
    /// A subsequent non-config packet clears `fresh_config` so waking never feeds a mid-GOP P-frame.
    fn observe_while_parked(&mut self, config: bool, data: Vec<u8>) {
        if config {
            self.config = data;
            self.fresh_config = true;
        } else {
            self.fresh_config = false;
        }
    }
}

/// A random 31-bit session id, as upstream uses.
fn rand_scid() -> u32 {
    use std::hash::{BuildHasher, RandomState};
    (RandomState::new().hash_one(std::time::SystemTime::now()) as u32) & 0x7fff_ffff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_window_args_enable_flex_display() {
        let options = MirrorOptions {
            serial: "x".into(),
            new_display: Some("1280x800/160".into()),
            start_app: Some("org.x".into()),
            ..Default::default()
        };
        let args = options.server_args(0xab);
        assert_eq!(args[0], "scid=000000ab");
        assert!(args.iter().any(|a| a == "new_display=1280x800/160"));
        assert!(args.iter().any(|a| a == "flex_display=true"));
        assert!(args.iter().any(|a| a == "display_ime_policy=fallback"));
        // start_app is a control message, never a server option.
        assert!(!args.iter().any(|a| a.starts_with("start_app")));
    }

    #[test]
    fn main_display_args_stay_minimal() {
        let args = MirrorOptions { serial: "x".into(), max_size: 1600, ..Default::default() }.server_args(1);
        assert!(args.iter().any(|a| a == "max_size=1600"));
        assert!(args.iter().any(|a| a == "audio=false"));
        assert!(!args.iter().any(|a| a.starts_with("new_display") || a.starts_with("flex")));

        let with_audio = MirrorOptions { serial: "x".into(), audio: true, ..Default::default() }.server_args(1);
        assert!(with_audio.iter().any(|a| a == "audio=true"));
        assert!(with_audio.iter().any(|a| a == "audio_codec=raw"));
    }

    #[test]
    fn feed_prepends_config_to_stream_starts_only() {
        let mut feed = Feed::default();
        assert_eq!(feed.packet(true, false, vec![1]), None);
        // The first packet after a config starts the stream even without the key flag.
        assert_eq!(feed.packet(false, false, vec![2]), Some(vec![1, 2]));
        assert_eq!(feed.packet(false, false, vec![3]), Some(vec![3]));
        assert_eq!(feed.packet(false, true, vec![4]), Some(vec![1, 4]));
    }

    #[test]
    fn feed_drops_until_a_stream_start_after_failure() {
        let mut feed = Feed::default();
        feed.packet(true, false, vec![1]);
        feed.packet(false, true, vec![2]);
        feed.failed();
        assert_eq!(feed.packet(false, false, vec![3]), None);
        assert_eq!(feed.packet(false, true, vec![4]), Some(vec![1, 4]));
        assert_eq!(feed.packet(false, false, vec![5]), Some(vec![5]));
        feed.failed();
        // A new config (encoder restarted by ResetVideo) also ends the wait.
        assert_eq!(feed.packet(true, false, vec![9]), None);
        assert_eq!(feed.packet(false, false, vec![6]), Some(vec![9, 6]));
    }

    #[test]
    fn feed_caches_config_while_parked_and_resumes_on_keyframe() {
        let mut feed = Feed::default();
        feed.failed();
        feed.observe_while_parked(true, vec![7, 8]);
        // Non-config packet skipped while parked invalidates `fresh_config` so wake waits for a key frame.
        feed.observe_while_parked(false, vec![9, 10]);
        assert_eq!(feed.packet(false, false, vec![11]), None);
        assert_eq!(feed.packet(false, true, vec![13]), Some(vec![7, 8, 13]));
    }

    #[test]
    fn jar_path_is_per_session() {
        assert_eq!(device_jar(0xab), "/data/local/tmp/scrcpy-server-000000ab.jar");
    }

    #[test]
    fn scid_is_31_bits() {
        assert!(rand_scid() <= 0x7fff_ffff);
    }
}
