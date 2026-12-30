//! Pure-Rust user-mode bridge for Synchronous Audio Router (`SynchronousAudioRouter.sys`).
//!
//! Talks strictly through the public Windows IOCTL control-device interface
//! (`GUID_DEVINTERFACE_SYNCHRONOUSAUDIOROUTER`) to a user-installed SAR kernel
//! driver — zero GPL user-mode code is vendored (the v0.14.0+ kernel driver is MIT Rust).
//!
//! Creates a virtual loopback playback endpoint (`<brand> Loopback`) and a
//! custom-named virtual recording/microphone endpoint, then clocks 48 kHz or 44.1 kHz
//! 32-bit integer PCM between their shared-memory ring buffers every 10 ms.

use serde::{Deserialize, Serialize};

/// Maximum UTF-16 code units supported by SAR for an endpoint friendly name.
pub const MAX_VIRTUAL_MIC_NAME_LEN: usize = 63;

/// Endpoint ID registered for the internal loopback render endpoint.
pub fn loopback_endpoint_id() -> String {
    format!("{}_loopback", brand::SLUG)
}

/// Endpoint ID registered for the virtual microphone capture endpoint.
pub fn mic_endpoint_id() -> String {
    format!("{}_virtual_mic", brand::SLUG)
}

/// Display name of the internal loopback render endpoint.
pub fn loopback_display_name() -> String {
    format!("{} Loopback", brand::NAME)
}

/// Default friendly name shown in Windows Recording Devices.
pub fn default_virtual_mic_name() -> String {
    format!("{} Virtual Mic", brand::NAME)
}

/// Runtime status of the SAR virtual microphone bridge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualMicStatus {
    pub active: bool,
    pub mic_name: Option<String>,
    pub playback_name: Option<String>,
    #[serde(default)]
    pub sample_rate: u32,
    #[serde(default)]
    pub channels: u32,
}

/// Audio format negotiated with the SAR kernel driver for the virtual microphone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarFormat {
    /// `48_000` (default) or `44_100`.
    pub sample_rate: u32,
    /// `1` (mono) or `2` (stereo) for the recording endpoint.
    pub channels: u32,
}

impl Default for SarFormat {
    fn default() -> Self {
        Self { sample_rate: 48_000, channels: 2 }
    }
}

impl SarFormat {
    pub fn normalized(self) -> Self {
        let sample_rate = if self.sample_rate == 44_100 { 44_100 } else { 48_000 };
        let channels = self.channels.clamp(1, 2);
        Self { sample_rate, channels }
    }
}

/// Lock-free DSP settings applied inside the 10 ms SAR transport loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarDspSettings {
    /// Mic gain in percent (`0..=200`, default `100`). Smooth soft-limiting above 0.90 FS.
    pub gain_pct: u32,
    /// Noise gate strength (`0..=100`, default `0` = disabled).
    pub gate_pct: u32,
    pub muted: bool,
}

impl Default for SarDspSettings {
    fn default() -> Self {
        Self { gain_pct: 100, gate_pct: 0, muted: false }
    }
}

/// Live atomic telemetry read from the running SAR transport loop (zero locks, zero Win32 calls).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SarTelemetry {
    pub active: bool,
    pub playback_active: bool,
    pub recording_active: bool,
    /// Post-DSP peak level scaled logarithmically `-60..0 dB` into `0..=1000`.
    pub peak_permille: u16,
    /// Post-DSP RMS level scaled logarithmically `-60..0 dB` into `0..=1000`.
    pub rms_permille: u16,
    pub sample_rate: u32,
    pub channels: u32,
    pub ticks: u64,
}

/// Maps linear amplitude (`0.0..=1.0`) to a perceptual `0..=1000` VU meter reading (`-60..0 dB`).
pub fn linear_to_permille(amp: f64) -> u16 {
    if !amp.is_finite() || amp <= 0.001 {
        return 0;
    }
    let db = 20.0 * amp.min(1.0).log10();
    (((db + 60.0) / 60.0) * 1000.0).round().clamp(0.0, 1000.0) as u16
}

/// In-place 32-bit signed integer PCM DSP: mute, gain with smooth `tanh` soft-limiting,
/// noise gate with 8-tick (80 ms) hold, and live peak/RMS meter readings.
pub fn process_pcm32_chunk(
    buf: &mut [u8],
    gain_pct: u32,
    gate_pct: u32,
    gate_hold: &mut u8,
    muted: bool,
) -> (u16, u16) {
    let gain_pct = gain_pct.min(200);
    let gate_pct = gate_pct.min(100);
    if muted || gain_pct == 0 || buf.len() < 4 {
        buf.fill(0);
        *gate_hold = 0;
        return (0, 0);
    }

    let gain = f64::from(gain_pct) / 100.0;
    let inv_full = 1.0 / (i32::MAX as f64);
    let full = i32::MAX as f64;
    let mut peak = 0.0_f64;
    let mut sum_sq = 0.0_f64;
    let mut samples = 0usize;

    for chunk in buf.as_chunks_mut::<4>().0 {
        let raw = i32::from_le_bytes(*chunk);
        let x = f64::from(raw) * inv_full * gain;
        let shaped = if x.abs() > 0.90 {
            let sign = x.signum();
            sign * (0.90 + 0.10 * ((x.abs() - 0.90) / 0.10).tanh())
        } else {
            x
        };
        let clamped = shaped.clamp(-1.0, 1.0);
        let abs_s = clamped.abs();
        if abs_s > peak {
            peak = abs_s;
        }
        sum_sq += clamped * clamped;
        samples += 1;
        let out_i32 = (clamped * full).round().clamp(i32::MIN as f64, i32::MAX as f64) as i32;
        *chunk = out_i32.to_le_bytes();
    }

    if gate_pct > 0 {
        let threshold = 0.0005 * 100.0_f64.powf(f64::from(gate_pct) / 100.0);
        if peak >= threshold {
            *gate_hold = 8;
        } else if *gate_hold > 0 {
            *gate_hold -= 1;
        } else {
            buf.fill(0);
            return (0, 0);
        }
    } else {
        *gate_hold = 0;
    }

    let rms = if samples > 0 { (sum_sq / samples as f64).sqrt() } else { 0.0 };
    (linear_to_permille(peak), linear_to_permille(rms))
}

/// Truncates `name` to at most [`MAX_VIRTUAL_MIC_NAME_LEN`] UTF-16 code units.
pub fn sanitize_endpoint_name(name: &str) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in name.trim().chars() {
        let need = ch.len_utf16();
        if units + need > MAX_VIRTUAL_MIC_NAME_LEN {
            break;
        }
        out.push(ch);
        units += need;
    }
    out
}

#[cfg(windows)]
mod imp {
    use super::{
        MAX_VIRTUAL_MIC_NAME_LEN, SarDspSettings, SarFormat, SarTelemetry, VirtualMicStatus, loopback_display_name,
        loopback_endpoint_id, mic_endpoint_id, process_pcm32_chunk, sanitize_endpoint_name,
    };
    use crate::error::{Error, Result};
    use crate::mic::com::to_wide;
    use crate::mic::routing::{AudioFlow, find_sar_endpoint_name};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::core::{GUID, PCWSTR};

    const FILE_DEVICE_UNKNOWN: u32 = 0x0000_0022;
    const METHOD_NEITHER: u32 = 3;
    const METHOD_BUFFERED: u32 = 0;
    const FILE_READ_DATA: u32 = 0x0000_0001;
    const FILE_WRITE_DATA: u32 = 0x0000_0002;

    const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
        (device_type << 16) | (access << 14) | (function << 12) | method
    }

    const SAR_SET_BUFFER_LAYOUT: u32 =
        ctl_code(FILE_DEVICE_UNKNOWN, 1, METHOD_NEITHER, FILE_READ_DATA | FILE_WRITE_DATA);
    const SAR_CREATE_ENDPOINT: u32 = ctl_code(FILE_DEVICE_UNKNOWN, 2, METHOD_NEITHER, FILE_READ_DATA | FILE_WRITE_DATA);
    const SAR_WAIT_HANDLE_QUEUE: u32 =
        ctl_code(FILE_DEVICE_UNKNOWN, 3, METHOD_BUFFERED, FILE_READ_DATA | FILE_WRITE_DATA);

    /// `{C16E8D6C-C4CC-4C76-B11C-79B8414EA968}`
    pub const GUID_DEVINTERFACE_SYNCHRONOUSAUDIOROUTER: GUID = GUID::from_u128(0xc16e8d6c_c4cc_4c76_b11c_79b8414ea968);

    const SAR_MAX_BUFFER_SIZE: usize = 128 * 1024 * 1024;
    const SAR_MAX_CHANNEL_COUNT: u32 = 32;
    const SAR_BUFFER_CELL_SIZE: usize = 65_536;
    const SAR_MAX_ENDPOINT_COUNT: usize = SAR_BUFFER_CELL_SIZE / std::mem::size_of::<SarEndpointRegisters>();

    const SAR_MIN_SAMPLE_SIZE: u32 = 1;
    const SAR_MAX_SAMPLE_SIZE: u32 = 4;
    const SAR_MIN_SAMPLE_RATE: u32 = 8_000;
    const SAR_MAX_SAMPLE_RATE: u32 = 192_000;

    pub const SAR_ENDPOINT_TYPE_RECORDING: u32 = 1;
    pub const SAR_ENDPOINT_TYPE_PLAYBACK: u32 = 2;

    const fn generation_is_active(generation: u32) -> bool {
        (generation & 1) != 0
    }

    const fn generation_number(generation: u32) -> u32 {
        generation >> 1
    }

    type Handle = *mut c_void;

    const INVALID_HANDLE_VALUE: Handle = (-1isize) as *mut c_void;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_INVALID_HANDLE: u32 = 6;
    const ERROR_SHARING_VIOLATION: u32 = 32;
    const ERROR_OPERATION_ABORTED: u32 = 995;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 258;
    const OPEN_EXISTING: u32 = 3;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const DIGCF_DEVICE_INTERFACE: u32 = 0x0000_0010;
    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    impl Overlapped {
        fn with_event(event: Handle) -> Self {
            Self { internal: 0, internal_high: 0, offset: 0, offset_high: 0, h_event: event }
        }
    }

    #[repr(C)]
    struct SpDeviceInterfaceData {
        cb_size: u32,
        interface_class_guid: GUID,
        flags: u32,
        reserved: usize,
    }

    const DETAIL_DATA_CB_SIZE: u32 = if cfg!(target_pointer_width = "64") { 8 } else { 6 };
    const DETAIL_DATA_PATH_OFFSET: usize = 4;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_filename: PCWSTR,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn DeviceIoControl(
            h_device: Handle,
            dw_io_control_code: u32,
            lp_in_buffer: *mut c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn GetOverlappedResult(
            h_file: Handle,
            lp_overlapped: *mut Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(h_handle: Handle, dw_milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn SetEvent(h_event: Handle) -> i32;
        fn CancelIoEx(h_file: Handle, lp_overlapped: *mut Overlapped) -> i32;
    }

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn timeBeginPeriod(u_period: u32) -> u32;
        fn timeEndPeriod(u_period: u32) -> u32;
    }

    #[link(name = "setupapi")]
    unsafe extern "system" {
        fn SetupDiGetClassDevsW(
            class_guid: *const GUID,
            enumerator: PCWSTR,
            hwnd_parent: *mut c_void,
            flags: u32,
        ) -> Handle;
        fn SetupDiEnumDeviceInterfaces(
            device_info_set: Handle,
            device_info_data: *mut c_void,
            interface_class_guid: *const GUID,
            member_index: u32,
            interface_data: *mut SpDeviceInterfaceData,
        ) -> i32;
        fn SetupDiGetDeviceInterfaceDetailW(
            device_info_set: Handle,
            interface_data: *mut SpDeviceInterfaceData,
            device_interface_detail_data: *mut c_void,
            device_interface_detail_data_size: u32,
            required_size: *mut u32,
            device_info_data: *mut c_void,
        ) -> i32;
        fn SetupDiDestroyDeviceInfoList(device_info_set: Handle) -> i32;
    }

    fn describe_error(code: u32) -> String {
        format!("Windows error {code} (0x{code:08X})")
    }

    struct Event(Handle);

    impl Event {
        fn new() -> std::result::Result<Self, u32> {
            // SAFETY: Creates an anonymous manual-reset non-signalled Win32 event.
            let h = unsafe { CreateEventW(ptr::null_mut(), 1, 0, ptr::null()) };
            if h.is_null() { Err(unsafe { GetLastError() }) } else { Ok(Self(h)) }
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: Owns this event handle.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    struct MultimediaTimerGuard {
        period: u32,
    }

    impl MultimediaTimerGuard {
        fn new(period: u32) -> Self {
            // SAFETY: Paired with `timeEndPeriod` on drop.
            unsafe {
                timeBeginPeriod(period);
            }
            Self { period }
        }
    }

    impl Drop for MultimediaTimerGuard {
        fn drop(&mut self) {
            // SAFETY: Ends the timer resolution requested in `new`.
            unsafe {
                timeEndPeriod(self.period);
            }
        }
    }

    fn find_sar_device_path() -> std::result::Result<String, String> {
        find_device_interface_path(&GUID_DEVINTERFACE_SYNCHRONOUSAUDIOROUTER)
            .map_err(|e| e.unwrap_or_else(|| "The SAR (Synchronous Audio Router) driver is not installed.".into()))
    }

    fn find_device_interface_path(class: &GUID) -> std::result::Result<String, Option<String>> {
        struct DevInfo(Handle);
        impl Drop for DevInfo {
            fn drop(&mut self) {
                // SAFETY: Valid SetupAPI device info set handle.
                unsafe {
                    SetupDiDestroyDeviceInfoList(self.0);
                }
            }
        }

        // SAFETY: Standard SetupAPI interface enumeration for `class`.
        let devinfo = unsafe {
            SetupDiGetClassDevsW(class, PCWSTR::null(), ptr::null_mut(), DIGCF_DEVICE_INTERFACE | DIGCF_PRESENT)
        };
        if devinfo.is_null() || devinfo == INVALID_HANDLE_VALUE {
            return Err(Some(format!("SetupDiGetClassDevsW failed: {}", describe_error(unsafe { GetLastError() }))));
        }
        let devinfo = DevInfo(devinfo);

        let mut iface = SpDeviceInterfaceData {
            cb_size: std::mem::size_of::<SpDeviceInterfaceData>() as u32,
            interface_class_guid: GUID::zeroed(),
            flags: 0,
            reserved: 0,
        };
        // SAFETY: `iface.cb_size` equals `sizeof(SP_DEVICE_INTERFACE_DATA)`.
        let found = unsafe { SetupDiEnumDeviceInterfaces(devinfo.0, ptr::null_mut(), class, 0, &mut iface) };
        if found == 0 {
            return Err(None);
        }

        let mut required_size = 0u32;
        // SAFETY: Size query with null output buffer.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                devinfo.0,
                &mut iface,
                ptr::null_mut(),
                0,
                &mut required_size,
                ptr::null_mut(),
            );
        }
        if (required_size as usize) <= DETAIL_DATA_PATH_OFFSET {
            return Err(Some(format!(
                "SetupDiGetDeviceInterfaceDetailW (size query) failed: {}",
                describe_error(unsafe { GetLastError() })
            )));
        }

        let mut buf = vec![0u32; (required_size as usize).div_ceil(4)];
        buf[0] = DETAIL_DATA_CB_SIZE;
        // SAFETY: DWORD-aligned buffer with exact `required_size` bytes and initialized `cbSize`.
        let ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(
                devinfo.0,
                &mut iface,
                buf.as_mut_ptr().cast(),
                required_size,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(Some(format!(
                "SetupDiGetDeviceInterfaceDetailW failed: {}",
                describe_error(unsafe { GetLastError() })
            )));
        }

        let path_units = (required_size as usize - DETAIL_DATA_PATH_OFFSET) / 2;
        // SAFETY: `buf` holds `required_size` valid bytes and `DETAIL_DATA_PATH_OFFSET` is aligned to 2 bytes.
        let path = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(DETAIL_DATA_PATH_OFFSET).cast::<u16>(), path_units)
        };
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        Ok(String::from_utf16_lossy(&path[..len]))
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SarCreateEndpointRequest {
        endpoint_type: u32,
        index: u32,
        channel_count: u32,
        id: [u16; MAX_VIRTUAL_MIC_NAME_LEN + 1],
        name: [u16; MAX_VIRTUAL_MIC_NAME_LEN + 1],
    }

    impl SarCreateEndpointRequest {
        fn new(endpoint_type: u32, index: u32, channel_count: u32, id: &str, name: &str) -> Self {
            let mut req = Self {
                endpoint_type,
                index,
                channel_count,
                id: [0; MAX_VIRTUAL_MIC_NAME_LEN + 1],
                name: [0; MAX_VIRTUAL_MIC_NAME_LEN + 1],
            };
            for (i, c) in id.encode_utf16().take(MAX_VIRTUAL_MIC_NAME_LEN).enumerate() {
                req.id[i] = c;
            }
            for (i, c) in name.encode_utf16().take(MAX_VIRTUAL_MIC_NAME_LEN).enumerate() {
                req.name[i] = c;
            }
            req
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SarSetBufferLayoutRequest {
        buffer_size: u32,
        period_size_bytes: u32,
        sample_rate: u32,
        sample_size: u32,
        minimum_frame_count: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SarSetBufferLayoutResponse {
        virtual_address: u64,
        actual_size: u32,
        register_base: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct SarEndpointRegisters {
        generation: u32,
        position_register: u32,
        _reserved: u32,
        buffer_offset: u32,
        buffer_size: u32,
        notification_count: u32,
        active_channel_count: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SarHandleQueueResponse {
        handle: u64,
        associated_data: u64,
    }

    fn ring_read(ring: &[u8], pos: usize, out: &mut [u8]) {
        let first = out.len().min(ring.len() - pos);
        out[..first].copy_from_slice(&ring[pos..pos + first]);
        let rest = out.len() - first;
        out[first..].copy_from_slice(&ring[..rest]);
    }

    fn ring_write(ring: &mut [u8], pos: usize, data: &[u8]) {
        let first = data.len().min(ring.len() - pos);
        ring[pos..pos + first].copy_from_slice(&data[..first]);
        let rest = data.len() - first;
        ring[..rest].copy_from_slice(&data[first..]);
    }

    fn map_channels(src: &[u8], src_channels: usize, dst: &mut [u8], dst_channels: usize, sample_size: usize) {
        if src_channels == dst_channels {
            dst.copy_from_slice(src);
            return;
        }
        let frames = dst.len() / (dst_channels * sample_size);
        if dst_channels == 1 && src_channels > 1 && sample_size == 4 {
            // Downmix multi-channel 32-bit PCM to mono by averaging all channels instead of dropping right.
            for f in 0..frames {
                let mut sum = 0i64;
                for c in 0..src_channels {
                    let s = (f * src_channels + c) * 4;
                    let sample = i32::from_le_bytes([src[s], src[s + 1], src[s + 2], src[s + 3]]);
                    sum += i64::from(sample);
                }
                let avg = (sum / src_channels as i64) as i32;
                let d = f * 4;
                dst[d..d + 4].copy_from_slice(&avg.to_le_bytes());
            }
            return;
        }
        for f in 0..frames {
            for c in 0..dst_channels {
                let sc = c.min(src_channels - 1);
                let s = (f * src_channels + sc) * sample_size;
                let d = (f * dst_channels + c) * sample_size;
                dst[d..d + sample_size].copy_from_slice(&src[s..s + sample_size]);
            }
        }
    }

    fn crossed_notification_boundary(
        notification_count: u32,
        old_pos: usize,
        new_pos: usize,
        buffer_size: usize,
    ) -> bool {
        if buffer_size == 0 || notification_count == 0 {
            return false;
        }
        let half = buffer_size / 2;
        let crossed_end = old_pos >= half && new_pos < half;
        let crossed_mid = old_pos < half && new_pos >= half;
        crossed_end || (notification_count >= 2 && crossed_mid)
    }

    #[derive(Clone, Copy)]
    struct NotificationEntry {
        handle: Handle,
        generation: u32,
    }

    // SAFETY: Kernel event handle owned exclusively by this bridge and guarded by a Mutex.
    unsafe impl Send for NotificationEntry {}

    struct SarClient {
        device_handle: Handle,
        shared_buffer: *mut u8,
        shared_buffer_size: usize,
        registers: *mut SarEndpointRegisters,
        endpoint_count: usize,
        next_index: u32,
        sample_rate: u32,
        sample_size: u32,
        period_frames: u32,
        recording_channels: u32,
        notification_handles: Mutex<Vec<Option<NotificationEntry>>>,
        dsp_gain_pct: AtomicU32,
        dsp_gate_pct: AtomicU32,
        dsp_muted: AtomicBool,
        playback_active: AtomicBool,
        recording_active: AtomicBool,
        peak_permille: AtomicU32,
        rms_permille: AtomicU32,
        ticks: AtomicU64,
    }

    // SAFETY: Accesses are coordinated via volatile register ops and mutex-protected notification handles.
    unsafe impl Send for SarClient {}
    unsafe impl Sync for SarClient {}

    impl SarClient {
        fn connect(sample_rate: u32, sample_size: u32, period_frames: u32, buffer_size_mb: u32) -> Result<Self> {
            let device_path = find_sar_device_path().map_err(Error::other)?;
            let wide_path = to_wide(&device_path);
            // SAFETY: Exclusive overlapped open of the SAR control device.
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    GENERIC_ALL,
                    0,
                    ptr::null_mut(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                    ptr::null_mut(),
                )
            };
            if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                let err = unsafe { GetLastError() };
                let msg = match err {
                    ERROR_ACCESS_DENIED => format!(
                        "Access to the SAR driver was denied. Run {} as administrator or reinstall SAR without requiring admin privileges.",
                        brand::NAME
                    ),
                    ERROR_SHARING_VIOLATION => {
                        "The SAR driver is already in use by another application (such as a DAW using SAR ASIO). Close it and try again."
                            .to_string()
                    }
                    _ => format!("Opening the SAR control device failed: {}", describe_error(err)),
                };
                return Err(Error::other(msg));
            }
            let mut client = Self {
                device_handle: handle,
                shared_buffer: ptr::null_mut(),
                shared_buffer_size: 0,
                registers: ptr::null_mut(),
                endpoint_count: 0,
                next_index: 0,
                sample_rate,
                sample_size,
                period_frames,
                recording_channels: 2,
                notification_handles: Mutex::new(Vec::new()),
                dsp_gain_pct: AtomicU32::new(100),
                dsp_gate_pct: AtomicU32::new(0),
                dsp_muted: AtomicBool::new(false),
                playback_active: AtomicBool::new(false),
                recording_active: AtomicBool::new(false),
                peak_permille: AtomicU32::new(0),
                rms_permille: AtomicU32::new(0),
                ticks: AtomicU64::new(0),
            };
            client.set_buffer_layout(buffer_size_mb)?;
            Ok(client)
        }

        fn ioctl(
            &self,
            code: u32,
            input: *mut c_void,
            in_len: u32,
            output: *mut c_void,
            out_len: u32,
        ) -> std::result::Result<u32, u32> {
            let event = Event::new()?;
            let mut ov = Overlapped::with_event(event.0);
            let mut bytes = 0u32;
            // SAFETY: Overlapped structure and buffers remain alive until `GetOverlappedResult` completes.
            let ok = unsafe {
                DeviceIoControl(self.device_handle, code, input, in_len, output, out_len, &mut bytes, &mut ov)
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_IO_PENDING {
                    return Err(err);
                }
            }
            if unsafe { GetOverlappedResult(self.device_handle, &mut ov, &mut bytes, 1) } == 0 {
                return Err(unsafe { GetLastError() });
            }
            Ok(bytes)
        }

        fn set_buffer_layout(&mut self, buffer_size_mb: u32) -> Result<()> {
            let buffer_size = (buffer_size_mb.min(128)) as usize * 1024 * 1024;
            if buffer_size == 0
                || buffer_size > SAR_MAX_BUFFER_SIZE
                || self.sample_size < SAR_MIN_SAMPLE_SIZE
                || self.sample_size > SAR_MAX_SAMPLE_SIZE
                || self.period_frames == 0
                || self.sample_rate < SAR_MIN_SAMPLE_RATE
                || self.sample_rate > SAR_MAX_SAMPLE_RATE
            {
                return Err(Error::other(format!(
                    "Invalid SAR buffer config: rate={}, sample_size={}, period={} frames",
                    self.sample_rate, self.sample_size, self.period_frames
                )));
            }
            let mut request = SarSetBufferLayoutRequest {
                buffer_size: buffer_size as u32,
                period_size_bytes: self.period_frames * self.sample_size,
                sample_rate: self.sample_rate,
                sample_size: self.sample_size,
                minimum_frame_count: 0,
            };
            let mut response = SarSetBufferLayoutResponse { virtual_address: 0, actual_size: 0, register_base: 0 };
            self.ioctl(
                SAR_SET_BUFFER_LAYOUT,
                (&mut request as *mut SarSetBufferLayoutRequest).cast(),
                std::mem::size_of::<SarSetBufferLayoutRequest>() as u32,
                (&mut response as *mut SarSetBufferLayoutResponse).cast(),
                std::mem::size_of::<SarSetBufferLayoutResponse>() as u32,
            )
            .map_err(|e| Error::other(format!("SAR_SET_BUFFER_LAYOUT failed: {}", describe_error(e))))?;
            if response.virtual_address == 0 || response.actual_size == 0 {
                return Err(Error::other("SAR driver returned an empty shared buffer"));
            }
            let reg_base = response.register_base as usize;
            let actual_size = response.actual_size as usize;
            let reg_bytes = SAR_MAX_ENDPOINT_COUNT.checked_mul(std::mem::size_of::<SarEndpointRegisters>());
            if !reg_base.is_multiple_of(std::mem::align_of::<SarEndpointRegisters>())
                || reg_bytes.and_then(|n| reg_base.checked_add(n)).is_none_or(|end| end > actual_size)
            {
                return Err(Error::other("SAR driver returned an invalid or unaligned register file"));
            }
            self.shared_buffer = response.virtual_address as *mut u8;
            self.shared_buffer_size = actual_size;
            // SAFETY: Alignment and full register-table bounds checked above against `actual_size`.
            self.registers = unsafe { self.shared_buffer.add(reg_base).cast() };
            Ok(())
        }

        fn create_endpoint(&mut self, name: &str, id: &str, is_recording: bool, channel_count: u32) -> Result<usize> {
            if self.endpoint_count >= SAR_MAX_ENDPOINT_COUNT {
                return Err(Error::other("SAR endpoint table is full"));
            }
            let endpoint_type = if is_recording { SAR_ENDPOINT_TYPE_RECORDING } else { SAR_ENDPOINT_TYPE_PLAYBACK };
            let index = self.next_index;
            let mut request = SarCreateEndpointRequest::new(endpoint_type, index, channel_count.clamp(1, 2), id, name);
            self.ioctl(
                SAR_CREATE_ENDPOINT,
                (&mut request as *mut SarCreateEndpointRequest).cast(),
                std::mem::size_of::<SarCreateEndpointRequest>() as u32,
                ptr::null_mut(),
                0,
            )
            .map_err(|e| Error::other(format!("SAR_CREATE_ENDPOINT('{name}') failed: {}", describe_error(e))))?;
            self.endpoint_count += 1;
            self.next_index += 1;
            Ok(index as usize)
        }

        fn set_notification_handle(&self, endpoint_index: usize, handle: Handle, generation: u32) {
            let Ok(mut handles) = self.notification_handles.lock() else { return };
            if endpoint_index >= SAR_MAX_ENDPOINT_COUNT {
                // SAFETY: Valid duplicated handle from kernel; discard invalid slot index safely.
                unsafe {
                    CloseHandle(handle);
                }
                return;
            }
            if endpoint_index >= handles.len() {
                handles.resize(endpoint_index + 1, None);
            }
            if let Some(old) = handles[endpoint_index].take()
                && !old.handle.is_null()
                && old.handle != INVALID_HANDLE_VALUE
            {
                // SAFETY: Closes superseded notification handle.
                unsafe {
                    CloseHandle(old.handle);
                }
            }
            handles[endpoint_index] = Some(NotificationEntry { handle, generation });
        }

        fn cancel_io(&self) {
            if !self.device_handle.is_null() && self.device_handle != INVALID_HANDLE_VALUE {
                // SAFETY: Cancels pending overlapped requests on our handle.
                unsafe {
                    CancelIoEx(self.device_handle, ptr::null_mut());
                }
            }
        }

        fn start_notification_worker(client: Arc<Self>, stop: Arc<AtomicBool>) -> std::thread::JoinHandle<()> {
            std::thread::spawn(move || {
                let Ok(event) = Event::new() else { return };
                let handle = client.device_handle;
                let mut responses = [SarHandleQueueResponse { handle: 0, associated_data: 0 }; 16];
                while !stop.load(Ordering::SeqCst) {
                    let mut ov = Overlapped::with_event(event.0);
                    let mut bytes = 0u32;
                    // SAFETY: `ov` and `responses` remain alive until `GetOverlappedResult` completes below.
                    let ok = unsafe {
                        DeviceIoControl(
                            handle,
                            SAR_WAIT_HANDLE_QUEUE,
                            ptr::null_mut(),
                            0,
                            responses.as_mut_ptr().cast(),
                            std::mem::size_of_val(&responses) as u32,
                            &mut bytes,
                            &mut ov,
                        )
                    };
                    if ok == 0 {
                        let err = unsafe { GetLastError() };
                        if err != ERROR_IO_PENDING {
                            if err == ERROR_OPERATION_ABORTED || err == ERROR_INVALID_HANDLE {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                        loop {
                            match unsafe { WaitForSingleObject(event.0, 100) } {
                                WAIT_OBJECT_0 => break,
                                WAIT_TIMEOUT => {
                                    if stop.load(Ordering::SeqCst) {
                                        unsafe {
                                            CancelIoEx(handle, &mut ov);
                                        }
                                    }
                                }
                                _ => {
                                    unsafe {
                                        CancelIoEx(handle, &mut ov);
                                    }
                                    break;
                                }
                            }
                        }
                        if unsafe { GetOverlappedResult(handle, &mut ov, &mut bytes, 1) } == 0 {
                            let err = unsafe { GetLastError() };
                            if err == ERROR_OPERATION_ABORTED || err == ERROR_INVALID_HANDLE {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                    }
                    let count = ((bytes as usize) / std::mem::size_of::<SarHandleQueueResponse>()).min(responses.len());
                    for resp in &responses[..count] {
                        let ep_idx = (resp.associated_data >> 32) as usize;
                        let generation = (resp.associated_data & 0xFFFF_FFFF) as u32;
                        client.set_notification_handle(ep_idx, resp.handle as Handle, generation);
                    }
                }
            })
        }

        fn run_transport(&self, playback_index: usize, recording_index: usize, stop: &AtomicBool) -> Result<()> {
            if playback_index >= self.endpoint_count || recording_index >= self.endpoint_count {
                return Err(Error::other("Invalid SAR endpoint index"));
            }
            if self.registers.is_null() || self.shared_buffer.is_null() {
                return Err(Error::other("SAR shared memory is not mapped"));
            }
            let _timer_guard = MultimediaTimerGuard::new(1);
            let period_duration = Duration::from_secs_f64(self.period_frames as f64 / self.sample_rate as f64);
            let mut playback_chunk = Vec::new();
            let mut recording_chunk = Vec::new();
            let mut gate_hold = 0u8;
            let mut next_tick = Instant::now();

            while !stop.load(Ordering::SeqCst) {
                next_tick += period_duration;

                let pb_regs = self.read_registers(playback_index);
                let pb_usable = self.endpoint_usable(&pb_regs);
                self.playback_active.store(pb_usable, Ordering::Relaxed);
                let pb_channels =
                    if pb_usable { self.consume_playback(playback_index, &pb_regs, &mut playback_chunk) } else { None };

                let gain_pct = self.dsp_gain_pct.load(Ordering::Relaxed);
                let gate_pct = self.dsp_gate_pct.load(Ordering::Relaxed);
                let muted = self.dsp_muted.load(Ordering::Relaxed);
                let (peak, rms) = if pb_channels.is_some() {
                    process_pcm32_chunk(&mut playback_chunk, gain_pct, gate_pct, &mut gate_hold, muted)
                } else {
                    gate_hold = 0;
                    (0, 0)
                };
                self.peak_permille.store(u32::from(peak), Ordering::Relaxed);
                self.rms_permille.store(u32::from(rms), Ordering::Relaxed);

                let rec_regs = self.read_registers(recording_index);
                let rec_usable = self.endpoint_usable(&rec_regs);
                self.recording_active.store(rec_usable, Ordering::Relaxed);
                if rec_usable {
                    self.produce_recording(
                        recording_index,
                        &rec_regs,
                        pb_channels.map(|ch| (playback_chunk.as_slice(), ch)),
                        &mut recording_chunk,
                    );
                }
                self.ticks.fetch_add(1, Ordering::Relaxed);

                let now = Instant::now();
                if now < next_tick {
                    std::thread::sleep(next_tick - now);
                } else if now > next_tick + Duration::from_millis(50) {
                    next_tick = now;
                }
            }
            self.playback_active.store(false, Ordering::Relaxed);
            self.recording_active.store(false, Ordering::Relaxed);
            self.peak_permille.store(0, Ordering::Relaxed);
            self.rms_permille.store(0, Ordering::Relaxed);
            Ok(())
        }

        fn endpoint_usable(&self, regs: &SarEndpointRegisters) -> bool {
            generation_is_active(regs.generation)
                && regs.buffer_size > 0
                && regs.position_register <= regs.buffer_size
                && (1..=SAR_MAX_CHANNEL_COUNT).contains(&regs.active_channel_count)
                && (regs.buffer_offset as usize).saturating_add(regs.buffer_size as usize) <= self.shared_buffer_size
        }

        fn chunk_bytes(&self, regs: &SarEndpointRegisters) -> Option<usize> {
            let bytes = self.period_frames as usize * self.sample_size as usize * regs.active_channel_count as usize;
            (bytes > 0 && bytes <= regs.buffer_size as usize).then_some(bytes)
        }

        fn ring_ptr(&self, regs: &SarEndpointRegisters) -> *mut u8 {
            // SAFETY: Callers verify `buffer_offset + buffer_size <= shared_buffer_size`.
            unsafe { self.shared_buffer.add(regs.buffer_offset as usize) }
        }

        fn consume_playback(&self, index: usize, regs: &SarEndpointRegisters, out: &mut Vec<u8>) -> Option<usize> {
            let chunk = self.chunk_bytes(regs)?;
            let pos = regs.position_register as usize;
            out.resize(chunk, 0);
            // SAFETY: `endpoint_usable` guarantees offset + size fits inside the shared section.
            let ring = unsafe { std::slice::from_raw_parts(self.ring_ptr(regs), regs.buffer_size as usize) };
            ring_read(ring, pos % regs.buffer_size as usize, out);
            if !self.generation_unchanged(index, regs) {
                return None;
            }
            self.advance(index, regs, pos, chunk);
            Some(regs.active_channel_count as usize)
        }

        fn produce_recording(
            &self,
            index: usize,
            regs: &SarEndpointRegisters,
            source: Option<(&[u8], usize)>,
            scratch: &mut Vec<u8>,
        ) {
            let Some(chunk) = self.chunk_bytes(regs) else { return };
            let channels = regs.active_channel_count as usize;
            scratch.resize(chunk, 0);
            match source {
                Some((data, src_channels)) => {
                    map_channels(data, src_channels, scratch, channels, self.sample_size as usize);
                }
                None => scratch.fill(0),
            }
            let pos = regs.position_register as usize;
            // SAFETY: `endpoint_usable` guarantees offset + size fits inside the shared section.
            let ring = unsafe { std::slice::from_raw_parts_mut(self.ring_ptr(regs), regs.buffer_size as usize) };
            ring_write(ring, pos % regs.buffer_size as usize, scratch);
            if self.generation_unchanged(index, regs) {
                self.advance(index, regs, pos, chunk);
            }
        }

        fn generation_unchanged(&self, index: usize, regs: &SarEndpointRegisters) -> bool {
            let late = self.read_registers(index).generation;
            generation_is_active(late) && generation_number(late) == generation_number(regs.generation)
        }

        fn advance(&self, index: usize, regs: &SarEndpointRegisters, old_pos: usize, chunk: usize) {
            let size = regs.buffer_size as usize;
            let old_pos = old_pos % size;
            let new_pos = (old_pos + chunk) % size;
            if !crossed_notification_boundary(regs.notification_count, old_pos, new_pos, size) {
                self.write_position_register(index, new_pos as u32);
                return;
            }
            let Ok(handles) = self.notification_handles.lock() else { return };
            if let Some(Some(entry)) = handles.get(index)
                && generation_number(entry.generation) == generation_number(regs.generation)
                && !entry.handle.is_null()
                && entry.handle != INVALID_HANDLE_VALUE
            {
                self.write_position_register(index, new_pos as u32);
                // SAFETY: Handle lock prevents concurrent close while signalling.
                unsafe {
                    SetEvent(entry.handle);
                }
            }
        }

        fn read_registers(&self, index: usize) -> SarEndpointRegisters {
            if self.registers.is_null() {
                return SarEndpointRegisters::default();
            }
            // SAFETY: `index < endpoint_count` and within the register file region.
            unsafe { self.registers.add(index).read_volatile() }
        }

        fn write_position_register(&self, index: usize, position: u32) {
            if self.registers.is_null() {
                return;
            }
            // SAFETY: Writes only `position_register` so kernel-owned fields stay intact.
            unsafe {
                let reg_ptr = self.registers.add(index);
                ptr::write_volatile(ptr::addr_of_mut!((*reg_ptr).position_register), position);
            }
        }
    }

    impl Drop for SarClient {
        fn drop(&mut self) {
            if !self.device_handle.is_null() && self.device_handle != INVALID_HANDLE_VALUE {
                // SAFETY: Closing the control handle tells the SAR driver to remove our endpoints.
                unsafe {
                    CancelIoEx(self.device_handle, ptr::null_mut());
                    CloseHandle(self.device_handle);
                }
                self.device_handle = INVALID_HANDLE_VALUE;
            }
            if let Ok(mut handles) = self.notification_handles.lock() {
                for entry in handles.iter_mut().filter_map(Option::take) {
                    if !entry.handle.is_null() && entry.handle != INVALID_HANDLE_VALUE {
                        // SAFETY: Releases duplicated event handles owned by this client.
                        unsafe {
                            CloseHandle(entry.handle);
                        }
                    }
                }
            }
        }
    }

    fn wait_for_endpoint_names(requested_mic_name: &str, loopback_name: &str) -> (String, String) {
        let mic_id = mic_endpoint_id();
        let pb_id = loopback_endpoint_id();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let rec = find_sar_endpoint_name(&mic_id, AudioFlow::Capture);
            let pb = find_sar_endpoint_name(&pb_id, AudioFlow::Render);
            if let (Some(rec), Some(pb)) = (&rec, &pb) {
                return (rec.clone(), pb.clone());
            }
            if Instant::now() >= deadline {
                return (
                    rec.unwrap_or_else(|| requested_mic_name.to_string()),
                    pb.unwrap_or_else(|| loopback_name.to_string()),
                );
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Checks via SetupAPI whether the SAR driver is installed without opening the exclusive handle.
    pub fn sar_available() -> bool {
        find_sar_device_path().is_ok()
    }

    /// Active SAR virtual microphone bridge; dropping tears down both Windows endpoints cleanly.
    pub struct SarBridge {
        client: Arc<SarClient>,
        stop_flag: Arc<AtomicBool>,
        transport_thread: Option<std::thread::JoinHandle<()>>,
        notification_thread: Option<std::thread::JoinHandle<()>>,
        mic_name: String,
        playback_name: String,
        format: SarFormat,
    }

    impl SarBridge {
        /// Creates a loopback playback endpoint (stereo) and a custom-named virtual microphone
        /// endpoint with the requested format and initial lock-free DSP settings.
        pub fn start_with_format(mic_name: &str, format: SarFormat, dsp: SarDspSettings) -> Result<Self> {
            let clean_name = sanitize_endpoint_name(mic_name);
            if clean_name.is_empty() {
                return Err(Error::other("Virtual microphone name cannot be empty."));
            }
            let fmt = format.normalized();
            let sample_size = 4; // 32-bit integer PCM (SAR's required subformat)
            let period_frames = fmt.sample_rate / 100; // 10 ms tick
            let loopback_name = loopback_display_name();

            let mut client = SarClient::connect(fmt.sample_rate, sample_size, period_frames, 16)?;
            client.recording_channels = fmt.channels;
            client.dsp_gain_pct.store(dsp.gain_pct.min(200), Ordering::Relaxed);
            client.dsp_gate_pct.store(dsp.gate_pct.min(100), Ordering::Relaxed);
            client.dsp_muted.store(dsp.muted, Ordering::Relaxed);
            let pb_idx = client.create_endpoint(&loopback_name, &loopback_endpoint_id(), false, 2)?;
            let rec_idx = client.create_endpoint(&clean_name, &mic_endpoint_id(), true, fmt.channels)?;

            let (rec_name, pb_name) = wait_for_endpoint_names(&clean_name, &loopback_name);
            let client = Arc::new(client);
            let stop_flag = Arc::new(AtomicBool::new(false));

            let transport_thread = {
                let client = Arc::clone(&client);
                let stop = Arc::clone(&stop_flag);
                std::thread::spawn(move || {
                    if let Err(e) = client.run_transport(pb_idx, rec_idx, &stop) {
                        tracing::warn!(%e, "SAR transport stopped");
                    }
                })
            };
            let notification_thread = SarClient::start_notification_worker(Arc::clone(&client), Arc::clone(&stop_flag));

            Ok(Self {
                client,
                stop_flag,
                transport_thread: Some(transport_thread),
                notification_thread: Some(notification_thread),
                mic_name: rec_name,
                playback_name: pb_name,
                format: fmt,
            })
        }

        pub fn format(&self) -> SarFormat {
            self.format
        }

        /// Updates DSP gain, noise gate, and mute atomically on the live 10 ms transport thread.
        pub fn set_dsp(&self, dsp: SarDspSettings) {
            self.client.dsp_gain_pct.store(dsp.gain_pct.min(200), Ordering::Relaxed);
            self.client.dsp_gate_pct.store(dsp.gate_pct.min(100), Ordering::Relaxed);
            self.client.dsp_muted.store(dsp.muted, Ordering::Relaxed);
        }

        /// Mirrors the mute flag atomically into the running transport without altering gain/gate.
        pub fn set_muted(&self, muted: bool) {
            self.client.dsp_muted.store(muted, Ordering::Relaxed);
        }

        /// Returns a lock-free snapshot of live signal levels and client activity.
        pub fn telemetry(&self) -> SarTelemetry {
            SarTelemetry {
                active: true,
                playback_active: self.client.playback_active.load(Ordering::Relaxed),
                recording_active: self.client.recording_active.load(Ordering::Relaxed),
                peak_permille: self.client.peak_permille.load(Ordering::Relaxed) as u16,
                rms_permille: self.client.rms_permille.load(Ordering::Relaxed) as u16,
                sample_rate: self.client.sample_rate,
                channels: self.client.recording_channels,
                ticks: self.client.ticks.load(Ordering::Relaxed),
            }
        }

        pub fn stop(&mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            self.client.cancel_io();
            if let Some(thread) = self.transport_thread.take() {
                let _ = thread.join();
            }
            if let Some(thread) = self.notification_thread.take() {
                let _ = thread.join();
            }
        }

        pub fn mic_name(&self) -> &str {
            &self.mic_name
        }

        pub fn playback_name(&self) -> &str {
            &self.playback_name
        }

        pub fn status(&self) -> VirtualMicStatus {
            VirtualMicStatus {
                active: true,
                mic_name: Some(self.mic_name.clone()),
                playback_name: Some(self.playback_name.clone()),
                sample_rate: self.client.sample_rate,
                channels: self.client.recording_channels,
            }
        }
    }

    impl Drop for SarBridge {
        fn drop(&mut self) {
            self.stop();
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn sar_struct_sizes_match_driver_abi() {
            assert_eq!(std::mem::size_of::<SarCreateEndpointRequest>(), 268);
            assert_eq!(std::mem::size_of::<SarSetBufferLayoutRequest>(), 20);
            assert_eq!(std::mem::size_of::<SarSetBufferLayoutResponse>(), 16);
            assert_eq!(std::mem::size_of::<SarEndpointRegisters>(), 28);
            assert_eq!(std::mem::size_of::<SarHandleQueueResponse>(), 16);
        }

        #[test]
        #[cfg(target_pointer_width = "64")]
        fn win32_struct_sizes_match_x64_abi() {
            assert_eq!(std::mem::size_of::<SpDeviceInterfaceData>(), 32);
            assert_eq!(std::mem::size_of::<Overlapped>(), 32);
            assert_eq!(DETAIL_DATA_CB_SIZE, 8);
        }

        #[test]
        fn endpoint_request_truncates_names_and_keeps_nul() {
            let long = "x".repeat(100);
            let req = SarCreateEndpointRequest::new(SAR_ENDPOINT_TYPE_RECORDING, 1, 2, &long, "Phone Mic");
            assert_eq!(req.id[MAX_VIRTUAL_MIC_NAME_LEN - 1], u16::from(b'x'));
            assert_eq!(req.id[MAX_VIRTUAL_MIC_NAME_LEN], 0);
            assert_eq!(String::from_utf16_lossy(&req.name[..9]), "Phone Mic");
            assert_eq!(req.name[9], 0);
        }

        #[test]
        fn generation_bit_helpers() {
            assert!(!generation_is_active(0));
            assert!(generation_is_active(1));
            assert!(!generation_is_active(2));
            assert!(generation_is_active(3));
            assert_eq!(generation_number(0), 0);
            assert_eq!(generation_number(1), 0);
            assert_eq!(generation_number(2), 1);
            assert_eq!(generation_number(3), 1);
            assert_eq!(generation_number(10), 5);
            assert_eq!(generation_number(11), 5);
        }

        #[test]
        fn notification_boundary_crossings() {
            let size = 48_000;
            assert!(!crossed_notification_boundary(0, 47_000, 1_000, size));
            assert!(!crossed_notification_boundary(2, 47_000, 1_000, 0));
            assert!(!crossed_notification_boundary(1, 20_000, 25_000, size));
            assert!(crossed_notification_boundary(1, 47_000, 1_000, size));
            assert!(crossed_notification_boundary(2, 20_000, 25_000, size));
            assert!(crossed_notification_boundary(2, 47_000, 1_000, size));
            assert!(!crossed_notification_boundary(2, 1_000, 2_000, size));
            assert!(!crossed_notification_boundary(2, 30_000, 31_000, size));
        }

        #[test]
        fn ring_buffer_wraps_correctly() {
            let mut ring = [0u8; 8];
            ring_write(&mut ring, 6, &[1, 2, 3, 4]);
            assert_eq!(ring, [3, 4, 0, 0, 0, 0, 1, 2]);
            let mut out = [0u8; 4];
            ring_read(&ring, 6, &mut out);
            assert_eq!(out, [1, 2, 3, 4]);
            let mut tail = [0u8; 2];
            ring_read(&ring, 8, &mut tail);
            assert_eq!(tail, [3, 4]);
        }

        #[test]
        fn channel_mapping_mono_and_stereo() {
            let stereo = [1u8, 2, 3, 4];
            let mut mono = [0u8; 2];
            map_channels(&stereo, 2, &mut mono, 1, 1);
            assert_eq!(mono, [1, 3]);

            let mut stereo_out = [0u8; 4];
            map_channels(&[7u8, 9], 1, &mut stereo_out, 2, 1);
            assert_eq!(stereo_out, [7, 7, 9, 9]);

            let mut same = [0u8; 4];
            map_channels(&stereo, 2, &mut same, 2, 1);
            assert_eq!(same, stereo);

            let mut src = Vec::with_capacity(16);
            for s in [100i32, 300, -400, 200] {
                src.extend_from_slice(&s.to_le_bytes());
            }
            let mut dst = [0u8; 8];
            map_channels(&src, 2, &mut dst, 1, 4);
            let out =
                [i32::from_le_bytes(dst[0..4].try_into().unwrap()), i32::from_le_bytes(dst[4..8].try_into().unwrap())];
            assert_eq!(out, [200, -100]);
        }

        #[test]
        fn device_interface_lookup_against_real_setupapi() {
            let kscategory_audio = GUID::from_u128(0x6994ad04_93ef_11d0_a3cc_00a0c9223196);
            match find_device_interface_path(&kscategory_audio) {
                Ok(path) => assert!(path.starts_with("\\\\?\\"), "unexpected device path: {path}"),
                Err(None) => {}
                Err(Some(e)) => panic!("SetupAPI lookup failed: {e}"),
            }
            let bogus = GUID::from_u128(0x0badc0de_0000_4000_8000_000000000001);
            assert!(matches!(find_device_interface_path(&bogus), Err(None)));
        }

        #[test]
        fn sar_available_without_driver_is_graceful() {
            let _ = sar_available();
            let _ = find_sar_device_path();
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{SarDspSettings, SarFormat, SarTelemetry, VirtualMicStatus};
    use crate::error::{Error, Result};

    pub fn sar_available() -> bool {
        false
    }

    pub struct SarBridge;

    impl SarBridge {
        pub fn start_with_format(_mic_name: &str, _format: SarFormat, _dsp: SarDspSettings) -> Result<Self> {
            Err(Error::other("Synchronous Audio Router virtual microphones are Windows-only"))
        }

        pub fn format(&self) -> SarFormat {
            SarFormat::default()
        }

        pub fn set_dsp(&self, _dsp: SarDspSettings) {}

        pub fn set_muted(&self, _muted: bool) {}

        pub fn telemetry(&self) -> SarTelemetry {
            SarTelemetry::default()
        }

        pub fn stop(&mut self) {}

        pub fn mic_name(&self) -> &str {
            ""
        }

        pub fn playback_name(&self) -> &str {
            ""
        }

        pub fn status(&self) -> VirtualMicStatus {
            VirtualMicStatus::default()
        }
    }
}

pub use imp::{SarBridge, sar_available};

#[cfg(test)]
mod common_tests {
    use super::*;

    fn pack_i32_samples(samples: &[i32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn unpack_i32_samples(bytes: &[u8]) -> Vec<i32> {
        bytes.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)).collect()
    }

    #[test]
    fn sanitize_truncates_on_utf16_boundary() {
        assert_eq!(sanitize_endpoint_name("  Studio Mic  "), "Studio Mic");
        let long = "a".repeat(80);
        assert_eq!(sanitize_endpoint_name(&long).encode_utf16().count(), MAX_VIRTUAL_MIC_NAME_LEN);
        assert!(default_virtual_mic_name().contains(brand::NAME));
        assert!(loopback_endpoint_id().starts_with(brand::SLUG));
    }

    #[test]
    fn format_normalizes_sample_rate_and_channels() {
        assert_eq!(
            SarFormat { sample_rate: 96_000, channels: 5 }.normalized(),
            SarFormat { sample_rate: 48_000, channels: 2 }
        );
        assert_eq!(
            SarFormat { sample_rate: 44_100, channels: 0 }.normalized(),
            SarFormat { sample_rate: 44_100, channels: 1 }
        );
    }

    #[test]
    fn dsp_unity_boost_soft_limit_mute_and_gate() {
        let half = i32::MAX / 2;
        let mut unity = pack_i32_samples(&[half, -half]);
        let mut hold = 0u8;
        let (peak, rms) = process_pcm32_chunk(&mut unity, 100, 0, &mut hold, false);
        assert_eq!(unpack_i32_samples(&unity), vec![half, -half]);
        assert!(peak > 850 && rms > 850);

        let mut boosted = pack_i32_samples(&[(i32::MAX as f64 * 0.85) as i32, -(i32::MAX as f64 * 0.85) as i32]);
        let (bpeak, _) = process_pcm32_chunk(&mut boosted, 200, 0, &mut hold, false);
        let bs = unpack_i32_samples(&boosted);
        assert!(bs[0] > (i32::MAX as f64 * 0.95) as i32);
        assert!(bs[1] < -(i32::MAX as f64 * 0.95) as i32);
        assert!(bpeak >= 990);

        let mut muted = pack_i32_samples(&[half, -half]);
        assert_eq!(process_pcm32_chunk(&mut muted, 100, 0, &mut hold, true), (0, 0));
        assert!(muted.iter().all(|&b| b == 0));

        // Noise gate opens on loud signal, holds briefly, then closes on quiet floor.
        let mut quiet = pack_i32_samples(&[1_000, -1_000]);
        assert_eq!(process_pcm32_chunk(&mut quiet, 100, 50, &mut hold, false), (0, 0));
        assert!(quiet.iter().all(|&b| b == 0));

        let mut loud = pack_i32_samples(&[half, -half]);
        let (lp, _) = process_pcm32_chunk(&mut loud, 100, 50, &mut hold, false);
        assert!(lp > 800 && hold == 8);
        let mut tail = pack_i32_samples(&[1_000, -1_000]);
        let _ = process_pcm32_chunk(&mut tail, 100, 50, &mut hold, false);
        assert_eq!(hold, 7);
    }

    #[test]
    fn db_permille_scales_log_range() {
        assert_eq!(linear_to_permille(0.0), 0);
        assert_eq!(linear_to_permille(0.0005), 0);
        assert_eq!(linear_to_permille(1.0), 1000);
        let mid = linear_to_permille(0.1); // -20 dB => ~667
        assert!((660..=675).contains(&mid), "mid={mid}");
    }
}
