//! Built-in 48 kHz stereo raw PCM audio playback over Windows WASAPI.
//!
//! Uses a bounded jitter queue (60 ms target prebuffer, 250 ms max backlog
//! dropping oldest whole frames) learned from `Zfinix/another` and
//! `zenvyzenshiro/zenlink` so ADB burstiness never accumulates unbounded lag.

use crate::session::MirrorEvent;
use std::collections::VecDeque;
use std::io::{self, Read};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

/// scrcpy 4.x/5.x audio codec header id for raw signed 16-bit LE PCM (`"raw"`).
pub const AUDIO_CODEC_RAW: u32 = 0x0072_6177;
pub const AUDIO_DISABLED: u32 = 0;
pub const AUDIO_CONFIG_ERROR: u32 = 1;
const FLAG_CONFIG: u64 = 1 << 62;
const MAX_PACKET_LEN: usize = 1 << 20;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const BITS_PER_SAMPLE: u16 = 16;
pub const BYTES_PER_FRAME: usize = (CHANNELS as usize) * (BITS_PER_SAMPLE as usize / 8);

/// 60 ms prebuffer target before playback begins (48 kHz * 4 B/frame * 0.060 s).
pub const TARGET_BUFFER_BYTES: usize = 11_520;
/// 250 ms ceiling; older whole frames are dropped to keep latency bounded.
pub const MAX_BUFFER_BYTES: usize = 48_000;
/// Proportional clock-drift rate cap (±0.5%) to smooth sample-clock mismatch.
const MAX_SKEW: f64 = 0.005;
/// Relative fill-error deadband around `target_bytes` where rate stays exactly `1.0`.
const DEADBAND_RATIO: f64 = 0.15;
/// Minimum target buffer size (64 stereo frames, ~1.3 ms) before drift resampling activates.
const MIN_RESAMPLE_TARGET_BYTES: usize = 64 * BYTES_PER_FRAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioCodecStatus {
    Raw,
    Disabled,
    ConfigError,
    Unsupported(u32),
}

pub fn parse_audio_codec(id: u32) -> AudioCodecStatus {
    match id {
        AUDIO_CODEC_RAW => AudioCodecStatus::Raw,
        AUDIO_DISABLED => AudioCodecStatus::Disabled,
        AUDIO_CONFIG_ERROR => AudioCodecStatus::ConfigError,
        other => AudioCodecStatus::Unsupported(other),
    }
}

/// Bounded PCM stereo-frame queue with smooth ±0.5% proportional clock-drift resampling.
#[derive(Debug)]
pub struct AudioJitterQueue {
    buf: VecDeque<[i16; 2]>,
    primed: bool,
    target_bytes: usize,
    max_bytes: usize,
    frac_pos: f64,
}

impl Default for AudioJitterQueue {
    fn default() -> Self {
        Self::new(TARGET_BUFFER_BYTES, MAX_BUFFER_BYTES)
    }
}

impl AudioJitterQueue {
    pub fn new(target_bytes: usize, max_bytes: usize) -> Self {
        let aligned_max = max_bytes.max(BYTES_PER_FRAME) - (max_bytes.max(BYTES_PER_FRAME) % BYTES_PER_FRAME);
        let aligned_target = (target_bytes - (target_bytes % BYTES_PER_FRAME)).min(aligned_max);
        Self {
            buf: VecDeque::with_capacity(aligned_max / BYTES_PER_FRAME),
            primed: false,
            target_bytes: aligned_target,
            max_bytes: aligned_max,
            frac_pos: 0.0,
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len() * BYTES_PER_FRAME
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Current proportional read rate (`1.0` inside deadband, clamped to `1.0 ± MAX_SKEW`).
    pub fn current_rate(&self) -> f64 {
        if self.target_bytes < MIN_RESAMPLE_TARGET_BYTES {
            return 1.0;
        }
        let target = self.target_bytes.max(BYTES_PER_FRAME) as f64;
        let err = (self.len() as f64 - target) / target;
        if err.abs() <= DEADBAND_RATIO {
            return 1.0;
        }
        (1.0 + err * MAX_SKEW).clamp(1.0 - MAX_SKEW, 1.0 + MAX_SKEW)
    }

    pub fn push(&mut self, data: &[u8]) {
        let usable = data.len() - (data.len() % BYTES_PER_FRAME);
        if usable == 0 {
            return;
        }
        for chunk in data[..usable].as_chunks::<4>().0 {
            let l = i16::from_le_bytes([chunk[0], chunk[1]]);
            let r = i16::from_le_bytes([chunk[2], chunk[3]]);
            self.buf.push_back([l, r]);
        }
        let max_frames = self.max_bytes / BYTES_PER_FRAME;
        if self.buf.len() > max_frames {
            let drop = self.buf.len() - max_frames;
            self.buf.drain(..drop);
            self.frac_pos = 0.0;
        }
        if !self.primed && self.len() >= self.target_bytes {
            self.primed = true;
        }
    }

    /// Reads up to `out.len()` bytes (aligned to whole frames), returning bytes written.
    /// Applies smooth linear interpolation when queue fill drifts outside the target deadband.
    /// Zero-fills nothing itself; callers decide how to handle underruns.
    pub fn pop_into(&mut self, out: &mut [u8]) -> usize {
        if !self.primed {
            return 0;
        }
        let out_frames = out.len() / BYTES_PER_FRAME;
        if out_frames == 0 {
            return 0;
        }
        if self.buf.is_empty() {
            self.primed = false;
            self.frac_pos = 0.0;
            return 0;
        }
        let rate = self.current_rate();
        if (rate - 1.0).abs() < f64::EPSILON && self.frac_pos == 0.0 {
            let take = out_frames.min(self.buf.len());
            for i in 0..take {
                if let Some(frame) = self.buf.pop_front() {
                    let off = i * BYTES_PER_FRAME;
                    out[off..off + 2].copy_from_slice(&frame[0].to_le_bytes());
                    out[off + 2..off + 4].copy_from_slice(&frame[1].to_le_bytes());
                }
            }
            return take * BYTES_PER_FRAME;
        }

        let mut written = 0usize;
        for i in 0..out_frames {
            let Some(&f0) = self.buf.front() else {
                self.primed = false;
                self.frac_pos = 0.0;
                break;
            };
            let f1 = self.buf.get(1).copied().unwrap_or(f0);
            let frac = self.frac_pos;
            let l = (f0[0] as f64 + (f1[0] as f64 - f0[0] as f64) * frac)
                .round()
                .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            let r = (f0[1] as f64 + (f1[1] as f64 - f0[1] as f64) * frac)
                .round()
                .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            let off = i * BYTES_PER_FRAME;
            out[off..off + 2].copy_from_slice(&l.to_le_bytes());
            out[off + 2..off + 4].copy_from_slice(&r.to_le_bytes());
            written += 1;

            self.frac_pos += rate;
            while self.frac_pos >= 1.0 && !self.buf.is_empty() {
                let _ = self.buf.pop_front();
                self.frac_pos -= 1.0;
            }
            if self.buf.is_empty() {
                self.frac_pos = 0.0;
                self.primed = false;
            }
        }
        written * BYTES_PER_FRAME
    }

    pub fn clear(&mut self) {
        self.buf.clear();
        self.primed = false;
        self.frac_pos = 0.0;
    }
}

fn read_header(r: &mut impl Read) -> io::Result<(bool, usize)> {
    let mut header = [0u8; 12];
    r.read_exact(&mut header)?;
    let pts_flags = u64::from_be_bytes(header[..8].try_into().expect("8 bytes"));
    let len = u32::from_be_bytes(header[8..12].try_into().expect("4 bytes")) as usize;
    if len > MAX_PACKET_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidData, format!("oversized audio packet: {len} bytes")));
    }
    Ok((pts_flags & FLAG_CONFIG != 0, len))
}

/// Reads the scrcpy audio socket and plays raw 48 kHz stereo PCM via WASAPI on Windows.
///
/// Errors or `DISABLED`/`CONFIG_ERROR` end **only** the audio thread so video and
/// control stay alive on devices without audio capture support.
pub fn run_audio_stream(
    mut socket: TcpStream,
    muted: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    events: UnboundedSender<MirrorEvent>,
) {
    let mut codec_buf = [0u8; 4];
    if let Err(e) = socket.read_exact(&mut codec_buf) {
        if !stopping.load(Ordering::Acquire) {
            let _ = events.send(MirrorEvent::Log(format!("audio stream closed early: {e}")));
        }
        return;
    }
    match parse_audio_codec(u32::from_be_bytes(codec_buf)) {
        AudioCodecStatus::Raw => {}
        AudioCodecStatus::Disabled => {
            let _ = events.send(MirrorEvent::Log("audio disabled by device".into()));
            return;
        }
        AudioCodecStatus::ConfigError => {
            let _ = events.send(MirrorEvent::Log("device audio capture config error".into()));
            return;
        }
        AudioCodecStatus::Unsupported(id) => {
            let _ = events.send(MirrorEvent::Log(format!("unsupported built-in audio codec: 0x{id:08x}")));
            return;
        }
    }

    let queue = Arc::new(Mutex::new(AudioJitterQueue::default()));
    let audio_done = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    let player = {
        let q = queue.clone();
        let m = muted.clone();
        let s = stopping.clone();
        let d = audio_done.clone();
        let ev = events.clone();
        std::thread::Builder::new()
            .name("mirror-wasapi".into())
            .spawn(move || {
                if let Err(e) = wasapi_playback_loop(q, m, s, d) {
                    let _ = ev.send(MirrorEvent::Log(format!("WASAPI audio stopped: {e}")));
                }
            })
            .ok()
    };

    let mut payload = Vec::new();
    while !stopping.load(Ordering::Acquire) {
        let Ok((is_config, len)) = read_header(&mut socket) else { break };
        payload.resize(len, 0);
        if socket.read_exact(&mut payload).is_err() {
            break;
        }
        if is_config || len == 0 {
            continue;
        }
        if muted.load(Ordering::Acquire) {
            if let Ok(mut q) = queue.lock() {
                q.clear();
            }
            continue;
        }
        if let Ok(mut q) = queue.lock() {
            q.push(&payload);
        }
    }
    audio_done.store(true, Ordering::Release);
    #[cfg(windows)]
    if let Some(handle) = player {
        let _ = handle.join();
    }
    let _ = (&queue, &muted);
}

#[cfg(windows)]
fn wasapi_playback_loop(
    queue: Arc<Mutex<AudioJitterQueue>>,
    muted: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    audio_done: Arc<AtomicBool>,
) -> Result<(), String> {
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eConsole, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};

    // Declared before every COM interface so they release before CoUninitialize().
    let _com = crate::decode::init_com_thread();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| format!("MMDeviceEnumerator: {e}"))?;
        let device =
            enumerator.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| format!("audio endpoint: {e}"))?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| format!("IAudioClient: {e}"))?;

        let wfx = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * BYTES_PER_FRAME as u32,
            nBlockAlign: BYTES_PER_FRAME as u16,
            wBitsPerSample: BITS_PER_SAMPLE,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // 40 ms shared-mode buffer (in 100-ns units).
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 400_000, 0, &wfx, None)
            .map_err(|e| format!("IAudioClient::Initialize: {e}"))?;
        let buffer_frames = client.GetBufferSize().map_err(|e| format!("GetBufferSize: {e}"))?;
        let render: IAudioRenderClient = client.GetService().map_err(|e| format!("IAudioRenderClient: {e}"))?;
        client.Start().map_err(|e| format!("IAudioClient::Start: {e}"))?;

        let mut scratch = vec![0u8; buffer_frames as usize * BYTES_PER_FRAME];
        while !stopping.load(Ordering::Acquire) && !audio_done.load(Ordering::Acquire) {
            let Ok(padding) = client.GetCurrentPadding() else { break };
            let avail = buffer_frames.saturating_sub(padding);
            if avail == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let want_bytes = (avail as usize) * BYTES_PER_FRAME;
            if want_bytes > scratch.len() {
                scratch.resize(want_bytes, 0);
            }
            let filled = if muted.load(Ordering::Acquire) {
                0
            } else {
                queue.lock().ok().map(|mut q| q.pop_into(&mut scratch[..want_bytes])).unwrap_or(0)
            };
            if filled == 0 {
                // Feed silent frames during mute/underrun so the shared-mode engine never stalls.
                if render.GetBuffer(avail).is_ok() {
                    let _ = render.ReleaseBuffer(avail, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
                } else {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let frames = (filled / BYTES_PER_FRAME) as u32;
            if frames == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            if let Ok(ptr) = render.GetBuffer(frames) {
                std::ptr::copy_nonoverlapping(scratch.as_ptr(), ptr, filled);
                let _ = render.ReleaseBuffer(frames, 0);
            } else {
                break;
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_audio_codec_ids() {
        assert_eq!(parse_audio_codec(AUDIO_CODEC_RAW), AudioCodecStatus::Raw);
        assert_eq!(parse_audio_codec(AUDIO_DISABLED), AudioCodecStatus::Disabled);
        assert_eq!(parse_audio_codec(AUDIO_CONFIG_ERROR), AudioCodecStatus::ConfigError);
        assert_eq!(parse_audio_codec(0x6f70_7573), AudioCodecStatus::Unsupported(0x6f70_7573));
    }

    #[test]
    fn jitter_queue_prebuffers_and_drops_oldest_aligned() {
        let mut q = AudioJitterQueue::new(16, 32);
        // Below target: returns 0 until primed.
        q.push(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut out = [0u8; 8];
        assert_eq!(q.pop_into(&mut out), 0);
        // Reach target -> primed and playable.
        q.push(&[9, 10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(q.pop_into(&mut out), 8);
        assert_eq!(out, [1, 2, 3, 4, 5, 6, 7, 8]);
        // Overflow past max_bytes (32): oldest frames dropped, alignment kept.
        let big: Vec<u8> = (0..40u8).collect();
        q.push(&big);
        assert_eq!(q.len(), 32);
        assert_eq!(q.len() % BYTES_PER_FRAME, 0);
        // Oldest remaining bytes should be the last 32 of `big` (8..40).
        let mut drained = [0u8; 32];
        assert_eq!(q.pop_into(&mut drained), 32);
        assert_eq!(drained, big[8..40]);
    }

    #[test]
    fn smooth_resampling_drifts_backlog_toward_target() {
        // Target = 256 stereo frames (1024 bytes), max = 1024 frames (4096 bytes).
        let mut q = AudioJitterQueue::new(1024, 4096);
        let mut input = Vec::with_capacity(512 * BYTES_PER_FRAME);
        for i in 0..512i16 {
            let sample = i.saturating_mul(20);
            input.extend_from_slice(&sample.to_le_bytes());
            input.extend_from_slice(&sample.to_le_bytes());
        }
        // Push 2× target so proportional rate rises to +0.5% (1.005).
        q.push(&input);
        assert!((q.current_rate() - 1.005).abs() < 1e-9);
        let mut out = vec![0u8; 250 * BYTES_PER_FRAME];
        let before = q.len() / BYTES_PER_FRAME;
        let written = q.pop_into(&mut out);
        assert_eq!(written, 250 * BYTES_PER_FRAME);
        let consumed = before - (q.len() / BYTES_PER_FRAME);
        // 250 output frames at ~1.005 consume ~251 input frames smoothly.
        assert!(consumed > 250, "expected >250 frames consumed, got {consumed}");
        assert!(consumed <= 252, "expected bounded drift, got {consumed}");
        // Verify sample monotonicity (no discontinuities or dropped chunks).
        let samples: Vec<i16> = out.as_chunks::<4>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        for pair in samples.windows(2) {
            assert!(pair[1] >= pair[0], "non-monotonic sample: {} -> {}", pair[0], pair[1]);
        }
        // Push only slightly above target inside deadband: rate stays exactly 1.0.
        q.clear();
        let exact = vec![0u8; 1024];
        q.push(&exact);
        assert_eq!(q.current_rate(), 1.0);
    }

    #[test]
    fn jitter_queue_clamps_target_to_max_and_primes() {
        let mut q = AudioJitterQueue::new(10_000, 1_000);
        assert!(q.target_bytes <= q.max_bytes);
        let fill = vec![42u8; q.max_bytes];
        q.push(&fill);
        let mut out = vec![0u8; 16];
        assert_eq!(q.pop_into(&mut out), 16);
    }
}
