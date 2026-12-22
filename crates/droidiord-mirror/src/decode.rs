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

/// NV12 (BT.601 limited range) to BGRA. `stride` and `coded_h` describe the
/// source layout; `width` x `height` is the visible top-left region kept.
pub fn nv12_to_bgra(data: &[u8], stride: usize, coded_h: usize, width: usize, height: usize) -> Option<Frame> {
    let uv_offset = stride * coded_h;
    if width == 0
        || height == 0
        || width > stride
        || height > coded_h
        || data.len() < uv_offset + stride * coded_h.div_ceil(2)
    {
        return None;
    }
    let mut bgra = vec![0u8; width * height * 4];
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    // Even row count per chunk so each chunk starts on a chroma row.
    let rows_per_chunk = (height.div_ceil(threads) + 1) & !1;
    std::thread::scope(|scope| {
        for (chunk_index, out) in bgra.chunks_mut(rows_per_chunk * width * 4).enumerate() {
            scope.spawn(move || {
                let first_row = chunk_index * rows_per_chunk;
                for (r, out_row) in out.chunks_exact_mut(width * 4).enumerate() {
                    let y = first_row + r;
                    let luma = &data[y * stride..y * stride + width];
                    let chroma = &data[uv_offset + (y / 2) * stride..];
                    for (x, px) in out_row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let c = (luma[x] as i32 - 16) * 298;
                        let d = chroma[x & !1] as i32 - 128;
                        let e = chroma[(x & !1) + 1] as i32 - 128;
                        px[0] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
                        px[1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
                        px[2] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
                        px[3] = 255;
                    }
                }
            });
        }
    });
    Some(Frame { width: width as u32, height: height as u32, bgra })
}

#[cfg(windows)]
pub use windows_mf::H264Decoder;

#[cfg(windows)]
mod windows_mf {
    use super::{Frame, nv12_to_bgra};
    use std::mem::ManuallyDrop;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::GUID;

    /// `MF_SDK_VERSION << 16 | MF_API_VERSION`.
    const MF_VERSION: u32 = 0x0002_0070;
    /// `CLSID_CMSH264DecoderMFT`, the Microsoft H.264 Video Decoder.
    const CLSID_H264_DECODER: GUID = GUID::from_u128(0x62CE7E72_4C71_4D20_B15D_452831A87D9D);

    pub struct H264Decoder {
        transform: IMFTransform,
        out_sample: Option<IMFSample>,
        coded_h: u32,
        stride: usize,
        /// Visible size announced by the scrcpy session header; strips macroblock padding.
        width: u32,
        height: u32,
        pts: i64,
    }

    // SAFETY: the decoder is created and used on one thread at a time; the MFT is
    // free-threaded (MTA) and never touches thread-local state of its creator.
    unsafe impl Send for H264Decoder {}

    impl H264Decoder {
        pub fn new(width: u32, height: u32) -> Result<Self, String> {
            let fail = |what: &str, e: windows::core::Error| format!("{what}: {e}");
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET).map_err(|e| fail("MFStartup", e))?;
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
                let mut decoder = Self { transform, out_sample: None, coded_h: 0, stride: 0, width, height, pts: 0 };
                decoder.negotiate_output()?;
                let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
                let _ = decoder.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
                Ok(decoder)
            }
        }

        /// Feed one access unit (Annex-B); returns the newest frame it produced. Without
        /// `convert` the frame is decoded (the codec needs it as a reference) but not turned
        /// into BGRA, and nothing is returned: nobody shows it.
        pub fn decode(&mut self, access_unit: &[u8], convert: bool) -> Result<Option<Frame>, String> {
            let sample = self.input_sample(access_unit).map_err(|e| format!("input sample: {e}"))?;
            let mut newest = None;
            unsafe {
                loop {
                    match self.transform.ProcessInput(0, &sample, 0) {
                        Ok(()) => break,
                        Err(e) if e.code() == MF_E_NOTACCEPTING => self.drain(&mut newest, convert)?,
                        Err(e) => return Err(format!("ProcessInput: {e}")),
                    }
                }
            }
            self.drain(&mut newest, convert)?;
            Ok(newest)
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

        fn drain(&mut self, newest: &mut Option<Frame>, convert: bool) -> Result<(), String> {
            loop {
                let mut out = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(self.out_sample.clone()),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = unsafe {
                    if let Some(buffer) = self.out_sample.as_ref().and_then(|s| s.GetBufferByIndex(0).ok()) {
                        let _ = buffer.SetCurrentLength(0);
                    }
                    let result = self.transform.ProcessOutput(0, &mut out, &mut status);
                    ManuallyDrop::drop(&mut out[0].pSample);
                    ManuallyDrop::drop(&mut out[0].pEvents);
                    result
                };
                match result {
                    Ok(()) => {
                        if convert && let Some(frame) = self.read_frame() {
                            *newest = Some(frame);
                        }
                    }
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => self.negotiate_output()?,
                    Err(e) => return Err(format!("ProcessOutput: {e}")),
                }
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
                let size = chosen.GetUINT64(&MF_MT_FRAME_SIZE).map_err(fail)?;
                let coded_w = (size >> 32) as u32;
                self.coded_h = size as u32;
                self.stride = chosen
                    .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                    .map_or(coded_w as usize, |s| (s as i32).unsigned_abs() as usize);
                let info = self.transform.GetOutputStreamInfo(0).map_err(fail)?;
                let len = info.cbSize.max((self.stride * self.coded_h as usize * 3 / 2) as u32);
                let buffer = MFCreateMemoryBuffer(len).map_err(fail)?;
                let sample = MFCreateSample().map_err(fail)?;
                sample.AddBuffer(&buffer).map_err(fail)?;
                self.out_sample = Some(sample);
                Ok(())
            }
        }

        fn read_frame(&self) -> Option<Frame> {
            let sample = self.out_sample.as_ref()?;
            unsafe {
                let buffer = sample.ConvertToContiguousBuffer().ok()?;
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                buffer.Lock(&mut ptr, None, Some(&mut len)).ok()?;
                let data = std::slice::from_raw_parts(ptr, len as usize);
                let frame = nv12_to_bgra(
                    data,
                    self.stride,
                    self.coded_h as usize,
                    (self.width as usize).min(self.stride),
                    (self.height as usize).min(self.coded_h as usize),
                );
                let _ = buffer.Unlock();
                frame
            }
        }
    }

    impl Drop for H264Decoder {
        fn drop(&mut self) {
            unsafe {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                let _ = MFShutdown();
            }
        }
    }
}

/// shortcut: only Windows has a decoder; add openh264 for Linux/macOS when those builds start.
#[cfg(not(windows))]
pub struct H264Decoder;

#[cfg(not(windows))]
impl H264Decoder {
    pub fn new(_width: u32, _height: u32) -> Result<Self, String> {
        Err("in-app mirroring needs Windows for now".into())
    }
    pub fn decode(&mut self, _access_unit: &[u8], _convert: bool) -> Result<Option<Frame>, String> {
        Ok(None)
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
    fn nv12_rejects_short_buffers() {
        assert!(nv12_to_bgra(&[0; 10], 4, 4, 4, 4).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn media_foundation_decoder_opens() {
        H264Decoder::new(1080, 2400).expect("Media Foundation H.264 decoder");
    }
}
