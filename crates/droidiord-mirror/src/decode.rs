//! H.264 decoding to BGRA frames (the pixel order GPUI's `RenderImage` expects).
//!
//! Windows uses the built-in Media Foundation "Microsoft H264 Video Decoder"
//! MFT, so no codec library ships with the app. The call sequence follows
//! `repos/quest-scrcpy/src/decoder/mf.rs`.

/// One decoded picture, 4 bytes per pixel in B, G, R, A order.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

/// Result of feeding one H.264 access unit to the decoder.
#[derive(Debug, Default)]
pub struct DecodeResult {
    /// How many video frames the decoder produced (even when `convert` was `false`).
    pub decoded: u32,
    /// Converted BGRA frame for the newest decoded picture, when `convert` was `true`.
    pub frame: Option<Frame>,
}

/// NV12 (BT.601 limited range) to BGRA. `stride` and `coded_h` describe the
/// source layout; `width` x `height` is the visible top-left region kept.
pub fn nv12_to_bgra(data: &[u8], stride: usize, coded_h: usize, width: usize, height: usize) -> Option<Frame> {
    if width == 0 || height == 0 || width > stride || height > coded_h {
        return None;
    }
    let uv_stride_needed = width.next_multiple_of(2);
    if stride < uv_stride_needed {
        return None;
    }
    let uv_offset = stride.checked_mul(coded_h)?;
    let last_uv_row = (height.div_ceil(2) - 1).checked_mul(stride)?;
    let needed = uv_offset.checked_add(last_uv_row)?.checked_add(uv_stride_needed)?;
    if data.len() < needed {
        return None;
    }
    let out_len = width.checked_mul(height)?.checked_mul(4)?;
    let mut bgra = vec![0u8; out_len];
    let row_bytes = width * 4;
    // Process rows in pairs sharing each chroma line (no per-frame OS thread spawning).
    let mut y = 0usize;
    while y < height {
        let chroma = &data[uv_offset + (y / 2) * stride..];
        let luma0 = &data[y * stride..y * stride + width];
        if y + 1 < height {
            let luma1 = &data[(y + 1) * stride..(y + 1) * stride + width];
            let pair = &mut bgra[y * row_bytes..(y + 2) * row_bytes];
            let (out0, out1) = pair.split_at_mut(row_bytes);
            for x in 0..width {
                let ci = x & !1;
                let d = chroma[ci] as i32 - 128;
                let e = chroma[ci + 1] as i32 - 128;
                let db = 516 * d + 128;
                let dg = -100 * d - 208 * e + 128;
                let dr = 409 * e + 128;

                let c0 = (luma0[x] as i32 - 16) * 298;
                let p0 = x * 4;
                out0[p0] = ((c0 + db) >> 8).clamp(0, 255) as u8;
                out0[p0 + 1] = ((c0 + dg) >> 8).clamp(0, 255) as u8;
                out0[p0 + 2] = ((c0 + dr) >> 8).clamp(0, 255) as u8;
                out0[p0 + 3] = 255;

                let c1 = (luma1[x] as i32 - 16) * 298;
                out1[p0] = ((c1 + db) >> 8).clamp(0, 255) as u8;
                out1[p0 + 1] = ((c1 + dg) >> 8).clamp(0, 255) as u8;
                out1[p0 + 2] = ((c1 + dr) >> 8).clamp(0, 255) as u8;
                out1[p0 + 3] = 255;
            }
        } else {
            let out0 = &mut bgra[y * row_bytes..(y + 1) * row_bytes];
            for (x, px) in out0.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let ci = x & !1;
                let c = (luma0[x] as i32 - 16) * 298;
                let d = chroma[ci] as i32 - 128;
                let e = chroma[ci + 1] as i32 - 128;
                px[0] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
                px[1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
                px[2] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
                px[3] = 255;
            }
        }
        y += 2;
    }
    Some(Frame { width: width as u32, height: height as u32, bgra })
}

#[cfg(windows)]
pub use windows_mf::{ComGuard, H264Decoder, init_com_thread};

#[cfg(windows)]
mod windows_mf {
    use super::{DecodeResult, Frame, nv12_to_bgra};
    use std::marker::PhantomData;
    use std::mem::ManuallyDrop;
    use windows::Win32::Foundation::{S_FALSE, S_OK};
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::core::GUID;

    /// `MF_SDK_VERSION << 16 | MF_API_VERSION`.
    const MF_VERSION: u32 = 0x0002_0070;
    /// `CLSID_CMSH264DecoderMFT`, the Microsoft H.264 Video Decoder.
    const CLSID_H264_DECODER: GUID = GUID::from_u128(0x62CE7E72_4C71_4D20_B15D_452831A87D9D);
    /// Cap consecutive `MF_E_NOTACCEPTING` retries that make no progress.
    const MAX_NOT_ACCEPTING: u32 = 8;

    /// Thread-scoped COM initialization guard (`!Send` so `CoUninitialize` runs on the same thread).
    pub struct ComGuard {
        should_uninit: bool,
        _not_send: PhantomData<*mut ()>,
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Initializes COM (MTA) once for the current worker thread and returns a guard that uninitializes it.
    pub fn init_com_thread() -> ComGuard {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        ComGuard { should_uninit: hr == S_OK || hr == S_FALSE, _not_send: PhantomData }
    }

    /// RAII wrapper for `MFStartup`/`MFShutdown`. Stored LAST in `H264Decoder` so all COM/MF objects
    /// drop BEFORE `MFShutdown()` runs, and early errors in `new()` never leak the startup refcount.
    struct MfGuard;

    impl MfGuard {
        fn startup() -> Result<Self, String> {
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| format!("MFStartup: {e}"))? };
            Ok(Self)
        }
    }

    impl Drop for MfGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
            }
        }
    }

    struct BufferLock<'a> {
        buffer: &'a IMFMediaBuffer,
    }

    impl Drop for BufferLock<'_> {
        fn drop(&mut self) {
            unsafe {
                let _ = self.buffer.Unlock();
            }
        }
    }

    pub struct H264Decoder {
        transform: IMFTransform,
        /// Ping-pong output samples so probing the next frame never overwrites the last valid frame.
        out_samples: [Option<IMFSample>; 2],
        next_out: usize,
        last_valid: Option<usize>,
        coded_w: u32,
        coded_h: u32,
        stride: usize,
        /// Visible size announced by the scrcpy session header; strips macroblock padding.
        width: u32,
        height: u32,
        pts: i64,
        /// Must stay declared AFTER all Media Foundation COM objects so it drops last.
        _mf: MfGuard,
    }

    // SAFETY: the decoder is created and used on one thread at a time; the MFT is
    // free-threaded (MTA) and never touches thread-local state of its creator.
    unsafe impl Send for H264Decoder {}

    impl H264Decoder {
        pub fn new(width: u32, height: u32) -> Result<Self, String> {
            let fail = |what: &str, e: windows::core::Error| format!("{what}: {e}");
            let mf = MfGuard::startup()?;
            unsafe {
                let transform: IMFTransform = CoCreateInstance(&CLSID_H264_DECODER, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| fail("create H.264 decoder", e))?;
                // scrcpy sends no B-frames: ask for each frame back without reordering delay.
                if let Ok(attrs) = transform.GetAttributes() {
                    let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
                }
                let input = MFCreateMediaType().map_err(|e| fail("MFCreateMediaType", e))?;
                input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| fail("input type", e))?;
                input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(|e| fail("input type", e))?;
                input
                    .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                    .map_err(|e| fail("input type", e))?;
                input
                    .SetUINT64(&MF_MT_FRAME_SIZE, ((width as u64) << 32) | height as u64)
                    .map_err(|e| fail("input type", e))?;
                transform.SetInputType(0, &input, 0).map_err(|e| fail("SetInputType", e))?;
                let mut decoder = Self {
                    transform,
                    out_samples: [None, None],
                    next_out: 0,
                    last_valid: None,
                    coded_w: width,
                    coded_h: 0,
                    stride: 0,
                    width,
                    height,
                    pts: 0,
                    _mf: mf,
                };
                decoder.negotiate_output()?;
                let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
                Ok(decoder)
            }
        }

        /// Feed one access unit (Annex-B); returns how many frames decoded and (when `convert`
        /// is true) the newest picture converted to BGRA.
        pub fn decode(&mut self, access_unit: &[u8], convert: bool) -> Result<DecodeResult, String> {
            let sample = self.input_sample(access_unit).map_err(|e| format!("input sample: {e}"))?;
            let mut decoded = 0u32;
            let mut not_accepting = 0u32;
            unsafe {
                loop {
                    match self.transform.ProcessInput(0, &sample, 0) {
                        Ok(()) => break,
                        Err(e) if e.code() == MF_E_NOTACCEPTING => {
                            let (got, changed) = self.drain()?;
                            decoded += got;
                            if got == 0 && !changed {
                                not_accepting += 1;
                                if not_accepting >= MAX_NOT_ACCEPTING {
                                    return Err("decoder stalled (MF_E_NOTACCEPTING)".into());
                                }
                            } else {
                                not_accepting = 0;
                            }
                        }
                        Err(e) => return Err(format!("ProcessInput: {e}")),
                    }
                }
            }
            let (got, _) = self.drain()?;
            decoded += got;
            let frame = if convert && decoded > 0 { self.convert_last() } else { None };
            Ok(DecodeResult { decoded, frame })
        }

        /// Converts the most recently decoded NV12 sample (if any) to BGRA.
        pub fn convert_last(&self) -> Option<Frame> {
            let idx = self.last_valid?;
            self.read_frame(idx)
        }

        fn input_sample(&mut self, data: &[u8]) -> windows::core::Result<IMFSample> {
            unsafe {
                let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                buffer.Lock(&mut ptr, None, None)?;
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(data.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(self.pts)?;
                self.pts += 166_667; // 60 fps hint in 100 ns units; not authoritative
                Ok(sample)
            }
        }

        /// Returns `(frames_drained, stream_changed)`.
        fn drain(&mut self) -> Result<(u32, bool), String> {
            let mut decoded = 0u32;
            let mut changed = false;
            loop {
                let slot = self.next_out;
                let mut out = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(self.out_samples[slot].clone()),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = unsafe {
                    if let Some(buffer) = self.out_samples[slot].as_ref().and_then(|s| s.GetBufferByIndex(0).ok()) {
                        let _ = buffer.SetCurrentLength(0);
                    }
                    let result = self.transform.ProcessOutput(0, &mut out, &mut status);
                    ManuallyDrop::drop(&mut out[0].pSample);
                    ManuallyDrop::drop(&mut out[0].pEvents);
                    result
                };
                match result {
                    Ok(()) => {
                        self.last_valid = Some(slot);
                        self.next_out = 1 - slot;
                        decoded += 1;
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok((decoded, changed)),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        changed = true;
                        self.negotiate_output()?;
                    }
                    Err(e) => return Err(format!("ProcessOutput: {e}")),
                }
            }
        }

        fn make_sample(len: u32) -> Result<IMFSample, String> {
            let fail = |e: windows::core::Error| format!("output sample: {e}");
            unsafe {
                let buffer = MFCreateMemoryBuffer(len).map_err(fail)?;
                let sample = MFCreateSample().map_err(fail)?;
                sample.AddBuffer(&buffer).map_err(fail)?;
                Ok(sample)
            }
        }

        fn negotiate_output(&mut self) -> Result<(), String> {
            let fail = |e: windows::core::Error| format!("output type: {e}");
            unsafe {
                let mut index = 0;
                let chosen = loop {
                    let t = self
                        .transform
                        .GetOutputAvailableType(0, index)
                        .map_err(|_| "the decoder offers no NV12 output".to_string())?;
                    if t.GetGUID(&MF_MT_SUBTYPE).map_err(fail)? == MFVideoFormat_NV12 {
                        break t;
                    }
                    index += 1;
                };
                self.transform.SetOutputType(0, &chosen, 0).map_err(fail)?;
                let current = self.transform.GetOutputCurrentType(0).unwrap_or(chosen);
                let size = current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(fail)?;
                self.coded_w = (size >> 32) as u32;
                self.coded_h = size as u32;
                self.stride = current
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .map_or(self.coded_w as usize, |s| (s as i32).unsigned_abs() as usize);
                let info = self.transform.GetOutputStreamInfo(0).map_err(fail)?;
                let coded_h = self.coded_h as usize;
                let min_nv12 = self.stride.saturating_mul(coded_h.saturating_add(coded_h.div_ceil(2)));
                let len = info.cbSize.max(u32::try_from(min_nv12).unwrap_or(u32::MAX));
                self.out_samples = [Some(Self::make_sample(len)?), Some(Self::make_sample(len)?)];
                self.next_out = 0;
                self.last_valid = None;
                Ok(())
            }
        }

        fn read_frame(&self, slot: usize) -> Option<Frame> {
            let sample = self.out_samples[slot].as_ref()?;
            unsafe {
                let buffer = sample.ConvertToContiguousBuffer().ok()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;
                let _unlock = BufferLock { buffer: &buffer };
                if ptr.is_null() || len == 0 {
                    return None;
                }
                let data = std::slice::from_raw_parts(ptr, len as usize);
                nv12_to_bgra(
                    data,
                    self.stride,
                    self.coded_h as usize,
                    (self.width as usize).min(self.coded_w as usize),
                    (self.height as usize).min(self.coded_h as usize),
                )
            }
        }
    }

    impl Drop for H264Decoder {
        fn drop(&mut self) {
            unsafe {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            }
            // `_mf` drops AFTER `transform` and `out_samples`, so MFShutdown runs after COM Release.
        }
    }
}

/// shortcut: only Windows has a decoder; add openh264 for Linux/macOS when those builds start.
#[cfg(not(windows))]
pub struct ComGuard;

#[cfg(not(windows))]
pub fn init_com_thread() -> ComGuard {
    ComGuard
}

#[cfg(not(windows))]
pub struct H264Decoder;

#[cfg(not(windows))]
impl H264Decoder {
    pub fn new(_width: u32, _height: u32) -> Result<Self, String> {
        Err("in-app mirroring needs Windows for now".into())
    }
    pub fn decode(&mut self, _access_unit: &[u8], _convert: bool) -> Result<DecodeResult, String> {
        Ok(DecodeResult::default())
    }
    pub fn convert_last(&self) -> Option<Frame> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_converts_grey_and_crops_padding() {
        // 4x2 visible inside a 6-wide, 4-high coded buffer; Y=126 and U=V=128 is mid grey.
        let (stride, coded_h) = (6, 4);
        let mut data = vec![126u8; stride * coded_h];
        data.extend(vec![128u8; stride * coded_h / 2]);
        let frame = nv12_to_bgra(&data, stride, coded_h, 4, 2).unwrap();
        assert_eq!((frame.width, frame.height, frame.bgra.len()), (4, 2, 32));
        assert!(frame.bgra.chunks(4).all(|p| p == [128, 128, 128, 255]));
    }

    #[test]
    fn nv12_rejects_short_and_odd_stride_buffers() {
        assert!(nv12_to_bgra(&[0; 10], 4, 4, 4, 4).is_none());
        // Odd width == stride must return None rather than panicking out of bounds.
        assert!(nv12_to_bgra(&[0; 9], 3, 2, 3, 2).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn media_foundation_decoder_opens() {
        let _com = init_com_thread();
        H264Decoder::new(1080, 2400).expect("Media Foundation H.264 decoder");
    }
}
