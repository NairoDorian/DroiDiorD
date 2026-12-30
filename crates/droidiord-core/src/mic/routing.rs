//! Windows audio endpoint enumeration and per-process audio routing.
//!
//! Resolves a user-facing device display name to a Windows SWD (Software Device)
//! path via `IMMDeviceEnumerator`, persists the routing override under
//! `HKCU\Software\Microsoft\Multimedia\Audio\DefaultEndpoint\scrcpy_*`, and
//! applies it immediately to the running PID through WinRT's
//! `Windows.Media.Internal.AudioPolicyConfig` (`SetPersistedDefaultAudioEndpoint`).

/// Direction of a Windows audio endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFlow {
    Render,
    Capture,
}

#[cfg(windows)]
mod imp {
    use super::AudioFlow;
    use crate::error::{Error, Result};
    use crate::mic::com::{ComApartment, to_wide};
    use std::ffi::c_void;
    use std::ptr;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, DEVICE_STATE_ACTIVE, DEVICE_STATEMASK_ALL, EDataFlow, IMMDevice, IMMDeviceCollection,
        IMMDeviceEnumerator, MMDeviceEnumerator, eCapture, eRender,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::core::GUID;

    type SetDefaultEndpointFn = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> i32;

    #[link(name = "runtimeobject")]
    unsafe extern "system" {
        fn RoGetActivationFactory(
            activatable_class_id: *mut c_void,
            iid: *const GUID,
            factory: *mut *mut c_void,
        ) -> i32;
        fn WindowsCreateString(source_string: *const u16, length: u32, hstring: *mut *mut c_void) -> i32;
        fn WindowsDeleteString(hstring: *mut c_void) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            hkey: *mut c_void,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *mut u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *mut u8,
            phk_result: *mut *mut c_void,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: *mut c_void) -> i32;
        fn RegSetValueExW(
            hkey: *mut c_void,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteTreeW(hkey: *mut c_void, lp_sub_key: *const u16) -> i32;
    }

    const HKEY_CURRENT_USER: *mut c_void = (-2_147_483_647isize) as *mut c_void;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const KEY_WRITE: u32 = 0x20006;
    const REG_SZ: u32 = 1;
    const REG_OPTION_NON_VOLATILE: u32 = 0;

    const DEVINTERFACE_AUDIO_RENDER: &str = "{e6327cad-dcec-4949-ae8a-991e976a79d2}";
    const REG_DEFAULT_ENDPOINT: &str = "Software\\Microsoft\\Multimedia\\Audio\\DefaultEndpoint";

    const PKEY_DEVICE_FMTID: GUID = GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0);
    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: PKEY_DEVICE_FMTID, pid: 14 };
    const PKEY_DEVICE_DESC: PROPERTYKEY = PROPERTYKEY { fmtid: PKEY_DEVICE_FMTID, pid: 2 };
    /// `PKEY_SynchronousAudioRouter_EndpointId` stored by the SAR driver on endpoints it creates.
    const PKEY_SAR_ENDPOINT_ID: PROPERTYKEY =
        PROPERTYKEY { fmtid: GUID::from_u128(0xf4b15b6f_8c3f_48b6_a115_42fde19ef05b), pid: 0 };

    const IID_AUDIO_POLICY_21H2: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
    const IID_AUDIO_POLICY_PRE_21H2: GUID = GUID::from_u128(0x2a59116d_6c4f_45e0_a74f_707e3fef9258);

    struct FactoryGuard(*mut c_void);

    impl Drop for FactoryGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Valid COM interface pointer returned by `RoGetActivationFactory`.
                unsafe {
                    let vtable = *(self.0 as *mut *mut *mut c_void);
                    let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtable.add(2));
                    release(self.0);
                }
            }
        }
    }

    fn make_hstring(s: &str) -> std::result::Result<*mut c_void, String> {
        let mut hstr: *mut c_void = ptr::null_mut();
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: `wide` outlives the `WindowsCreateString` call and matches `length`.
        let hr = unsafe {
            WindowsCreateString(if wide.is_empty() { ptr::null() } else { wide.as_ptr() }, wide.len() as u32, &mut hstr)
        };
        if hr != 0 { Err(format!("WindowsCreateString failed: 0x{:X}", hr)) } else { Ok(hstr) }
    }

    fn delete_hstring(hstr: *mut c_void) {
        if !hstr.is_null() {
            // SAFETY: Releases an `HSTRING` allocated by `make_hstring`.
            unsafe {
                WindowsDeleteString(hstr);
            }
        }
    }

    fn set_app_default_endpoint(pid: u32, flow: i32, role: i32, device_id: &str) -> std::result::Result<(), String> {
        let class_hstr = make_hstring("Windows.Media.Internal.AudioPolicyConfig")?;
        // SAFETY: Calls WinRT activation factory for the documented/widely-used per-app audio policy API.
        let guard = unsafe {
            let mut factory: *mut c_void = ptr::null_mut();
            let mut hr = RoGetActivationFactory(class_hstr, &IID_AUDIO_POLICY_21H2, &mut factory);
            if hr != 0 {
                hr = RoGetActivationFactory(class_hstr, &IID_AUDIO_POLICY_PRE_21H2, &mut factory);
            }
            delete_hstring(class_hstr);
            if hr != 0 {
                return Err(format!("RoGetActivationFactory failed: 0x{:X}", hr));
            }
            FactoryGuard(factory)
        };

        // SAFETY: Vtable slot 25 is `SetPersistedDefaultAudioEndpoint(pid, flow, role, deviceId)`.
        unsafe {
            let vtable = *(guard.0 as *mut *mut *mut c_void);
            let method = *vtable.add(25);
            let set_fn: SetDefaultEndpointFn = std::mem::transmute(method);
            let hstr = make_hstring(device_id)?;
            let hr = set_fn(guard.0, pid, flow, role, hstr);
            delete_hstring(hstr);
            if hr != 0 { Err(format!("SetPersistedDefaultAudioEndpoint failed: 0x{:X}", hr)) } else { Ok(()) }
        }
    }

    fn data_flow(flow: AudioFlow) -> EDataFlow {
        match flow {
            AudioFlow::Render => eRender,
            AudioFlow::Capture => eCapture,
        }
    }

    fn enumerate_endpoints(
        flow: EDataFlow,
        state_mask: DEVICE_STATE,
    ) -> std::result::Result<IMMDeviceCollection, String> {
        // SAFETY: Caller has initialized COM on this thread.
        let enumerator: IMMDeviceEnumerator = unsafe {
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| format!("MMDeviceEnumerator: {e}"))?
        };
        // SAFETY: `enumerator` is a valid MMDeviceEnumerator instance.
        unsafe { enumerator.EnumAudioEndpoints(flow, state_mask) }.map_err(|e| format!("EnumAudioEndpoints: {e}"))
    }

    fn read_string_property(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        // SAFETY: `store` is a valid read-only property store and `key` points to a static `PROPERTYKEY`.
        let mut pv = unsafe { store.GetValue(key) }.ok()?;
        let value = unsafe {
            if pv.Anonymous.Anonymous.vt == VT_LPWSTR {
                pv.Anonymous.Anonymous.Anonymous.pwszVal.to_string().ok()
            } else {
                None
            }
        };
        // SAFETY: `PropVariantClear` frees any COM string allocated inside `pv`.
        unsafe {
            let _ = PropVariantClear(&mut pv);
        }
        value.filter(|s| !s.is_empty())
    }

    fn endpoint_display_name(device: &IMMDevice) -> Option<String> {
        // SAFETY: `device` is a valid IMMDevice returned from the enumerator.
        let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
        read_string_property(&store, &PKEY_DEVICE_FRIENDLY_NAME)
            .or_else(|| read_string_property(&store, &PKEY_DEVICE_DESC))
    }

    fn endpoint_id(device: &IMMDevice) -> std::result::Result<String, String> {
        // SAFETY: `GetId` allocates a CoTaskMem string freed right after reading.
        let ep_id = unsafe { device.GetId() }.map_err(|e| format!("GetId: {e}"))?;
        let id_str = unsafe { ep_id.to_string() }.map_err(|e| format!("PWSTR: {e}"));
        unsafe {
            CoTaskMemFree(Some(ep_id.0 as *const c_void));
        }
        id_str
    }

    fn swd_path_for(id: &str) -> String {
        format!("\\\\?\\SWD#MMDEVAPI#{id}#{DEVINTERFACE_AUDIO_RENDER}")
    }

    /// Enumerates Windows render or capture device display names, deduplicated and sorted.
    pub fn list_audio_devices(flow: AudioFlow, show_all: bool) -> Vec<String> {
        let Ok(_com) = ComApartment::init() else { return Vec::new() };
        let mask = if show_all { DEVICE_STATE(DEVICE_STATEMASK_ALL) } else { DEVICE_STATE_ACTIVE };
        let Ok(collection) = enumerate_endpoints(data_flow(flow), mask) else { return Vec::new() };
        // SAFETY: Valid endpoint collection.
        let Ok(count) = (unsafe { collection.GetCount() }) else { return Vec::new() };
        let mut names = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for i in 0..count {
            // SAFETY: `i < count`.
            let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
            if let Some(name) = endpoint_display_name(&device)
                && seen.insert(name.clone())
            {
                names.push(name);
            }
        }
        names.sort_by_key(|n| n.to_lowercase());
        names
    }

    /// Resolves a render endpoint display name (exact, then prefix, then substring) to its SWD path.
    pub fn resolve_device_swd(device_name: &str) -> Option<String> {
        let needle = device_name.trim();
        if needle.is_empty() {
            return None;
        }
        let Ok(_com) = ComApartment::init() else { return None };
        for mask in [DEVICE_STATE_ACTIVE, DEVICE_STATE(DEVICE_STATEMASK_ALL)] {
            if let Some(found) = resolve_swd_in_mask(needle, mask) {
                return Some(found);
            }
        }
        None
    }

    fn resolve_swd_in_mask(needle: &str, mask: DEVICE_STATE) -> Option<String> {
        let collection = enumerate_endpoints(eRender, mask).ok()?;
        let count = unsafe { collection.GetCount() }.ok()?;
        let lower = needle.to_lowercase();
        let mut prefix_matches = Vec::new();
        let mut substring_matches = Vec::new();

        for i in 0..count {
            let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
            let Some(name) = endpoint_display_name(&device) else { continue };
            if name == needle {
                return endpoint_id(&device).ok().map(|id| swd_path_for(&id));
            }
            let name_lower = name.to_lowercase();
            if name_lower.starts_with(&lower) {
                if let Ok(id) = endpoint_id(&device) {
                    prefix_matches.push(swd_path_for(&id));
                }
            } else if name_lower.contains(&lower)
                && let Ok(id) = endpoint_id(&device)
            {
                substring_matches.push(swd_path_for(&id));
            }
        }
        if prefix_matches.len() == 1 {
            return prefix_matches.into_iter().next();
        }
        if prefix_matches.is_empty() && substring_matches.len() == 1 {
            return substring_matches.into_iter().next();
        }
        None
    }

    /// Finds the active Windows endpoint created by SAR with `endpoint_id`.
    pub fn find_sar_endpoint_name(endpoint_id: &str, flow: AudioFlow) -> Option<String> {
        let Ok(_com) = ComApartment::init() else { return None };
        let collection = enumerate_endpoints(data_flow(flow), DEVICE_STATE_ACTIVE).ok()?;
        let count = unsafe { collection.GetCount() }.ok()?;
        for i in 0..count {
            let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
            let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else { continue };
            if read_string_property(&store, &PKEY_SAR_ENDPOINT_ID).as_deref() == Some(endpoint_id) {
                return endpoint_display_name(&device);
            }
        }
        None
    }

    fn write_device_registry(proc_path: &str, swd_path: &str) -> std::result::Result<(), String> {
        for subkey in ["scrcpy_0", "scrcpy_1"] {
            let full = format!("{REG_DEFAULT_ENDPOINT}\\{subkey}");
            let fw = to_wide(&full);
            let mut key: *mut c_void = ptr::null_mut();
            // SAFETY: Valid null-terminated wide subkey under `HKEY_CURRENT_USER`.
            let err = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    fw.as_ptr(),
                    0,
                    ptr::null_mut(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    ptr::null_mut(),
                    &mut key,
                    ptr::null_mut(),
                )
            };
            if err != ERROR_SUCCESS {
                return Err(format!("RegCreateKeyExW({full}) failed: {err}"));
            }

            let write_res = (|| -> std::result::Result<(), String> {
                let pwide = to_wide(proc_path);
                let rc = unsafe {
                    RegSetValueExW(key, ptr::null(), 0, REG_SZ, pwide.as_ptr().cast(), (pwide.len() * 2) as u32)
                };
                if rc != ERROR_SUCCESS {
                    return Err(format!("RegSetValueExW(default) failed: {rc}"));
                }

                let swide = to_wide(swd_path);
                for suffix in ["000_000", "001_000", "002_000"] {
                    let sw = to_wide(suffix);
                    let rc = unsafe {
                        RegSetValueExW(key, sw.as_ptr(), 0, REG_SZ, swide.as_ptr().cast(), (swide.len() * 2) as u32)
                    };
                    if rc != ERROR_SUCCESS {
                        return Err(format!("RegSetValueExW({suffix}) failed: {rc}"));
                    }
                }

                for (name, guid) in [
                    ("000_000_p", "{9EE8D293-3CE3-4BCB-9B2E-69549257E1BA}"),
                    ("001_000_p", "{9EE8D293-3CE3-4BCB-9B2E-69549257E1BA}"),
                    ("002_000_p", "{C96A32A3-2F17-4674-894D-94CD90E0272C}"),
                ] {
                    let nw = to_wide(name);
                    let gw = to_wide(guid);
                    let rc = unsafe {
                        RegSetValueExW(key, nw.as_ptr(), 0, REG_SZ, gw.as_ptr().cast(), (gw.len() * 2) as u32)
                    };
                    if rc != ERROR_SUCCESS {
                        return Err(format!("RegSetValueExW({name}) failed: {rc}"));
                    }
                }
                Ok(())
            })();

            // SAFETY: Always closes the key opened above.
            unsafe {
                RegCloseKey(key);
            }
            write_res?;
        }
        Ok(())
    }

    /// Removes `scrcpy_0` and `scrcpy_1` overrides from `HKCU\...\DefaultEndpoint`.
    pub fn remove_scrcpy_registry_keys() {
        for subkey in ["scrcpy_0", "scrcpy_1"] {
            let full = format!("{REG_DEFAULT_ENDPOINT}\\{subkey}");
            let fw = to_wide(&full);
            // SAFETY: Valid null-terminated wide subkey under `HKEY_CURRENT_USER`.
            let rc = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, fw.as_ptr()) };
            if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
                tracing::debug!(subkey, rc, "RegDeleteTreeW returned non-zero");
            }
        }
    }

    fn apply_swd_roles(pid: u32, swd_path: &str) -> std::result::Result<(), String> {
        for role in 0..=2i32 {
            set_app_default_endpoint(pid, 0, role, swd_path)?;
        }
        Ok(())
    }

    /// Routes `pid`'s render audio to `device_name` (or resets to Windows default when empty).
    pub fn route_process_audio(pid: u32, proc_path: &str, device_name: &str) -> bool {
        let Ok(_com) = ComApartment::init() else { return false };
        let trimmed = device_name.trim();
        let is_default = trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("Default")
            || trimmed.eq_ignore_ascii_case("Windows Default Playback Device");

        if is_default {
            remove_scrcpy_registry_keys();
            return apply_swd_roles(pid, "").is_ok();
        }

        let Some(swd_path) = resolve_device_swd(trimmed) else {
            tracing::debug!(device = trimmed, "audio endpoint not found for routing");
            return false;
        };
        if let Err(e) = write_device_registry(proc_path, &swd_path) {
            tracing::warn!(%e, "failed to write audio routing registry keys");
        }
        match apply_swd_roles(pid, &swd_path) {
            Ok(()) => true,
            Err(e) => {
                tracing::debug!(pid, %e, "AudioPolicyConfig routing failed");
                false
            }
        }
    }

    /// Opens Windows per-app Volume Mixer (`ms-settings:apps-volume`).
    pub fn open_windows_volume_mixer() -> Result<()> {
        crate::process::std_command("cmd")
            .args(["/C", "start", "", "ms-settings:apps-volume"])
            .spawn()
            .map_err(|e| Error::other(format!("could not open Windows Volume Mixer: {e}")))?;
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::AudioFlow;
    use crate::error::{Error, Result};

    pub fn list_audio_devices(_flow: AudioFlow, _show_all: bool) -> Vec<String> {
        Vec::new()
    }

    pub fn resolve_device_swd(_device_name: &str) -> Option<String> {
        None
    }

    pub fn find_sar_endpoint_name(_endpoint_id: &str, _flow: AudioFlow) -> Option<String> {
        None
    }

    pub fn route_process_audio(_pid: u32, _proc_path: &str, _device_name: &str) -> bool {
        false
    }

    pub fn remove_scrcpy_registry_keys() {}

    pub fn open_windows_volume_mixer() -> Result<()> {
        Err(Error::other("Windows Volume Mixer is only available on Windows"))
    }
}

pub use imp::{
    find_sar_endpoint_name, list_audio_devices, open_windows_volume_mixer, remove_scrcpy_registry_keys,
    resolve_device_swd, route_process_audio,
};
