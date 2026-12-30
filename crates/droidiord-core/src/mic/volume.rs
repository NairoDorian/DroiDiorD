//! Per-process WASAPI audio session volume and mute control (`ISimpleAudioVolume`).

#[cfg(windows)]
mod imp {
    use crate::mic::com::ComApartment;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE_ACTIVE, EDataFlow, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceCollection,
        IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{GUID, Interface};

    /// Sets master volume (`0.0..=1.0`) and mute state on every active render audio
    /// session owned by `pid`. Returns `true` if at least one session matched.
    pub fn set_process_volume(pid: u32, volume: f32, mute: bool) -> bool {
        let volume = volume.clamp(0.0, 1.0);
        let Ok(_com) = ComApartment::init_mta() else { return false };

        // SAFETY: COM apartment initialized above.
        let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
            (unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) })
        else {
            return false;
        };
        let Ok(collection): windows::core::Result<IMMDeviceCollection> =
            (unsafe { enumerator.EnumAudioEndpoints(EDataFlow(eRender.0), DEVICE_STATE_ACTIVE) })
        else {
            return false;
        };
        let Ok(count) = (unsafe { collection.GetCount() }) else { return false };
        let empty = GUID::zeroed();
        let mut found = false;

        for d in 0..count {
            let Ok(device): windows::core::Result<IMMDevice> = (unsafe { collection.Item(d) }) else {
                continue;
            };
            let Ok(session_mgr) = (unsafe { device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) }) else {
                continue;
            };
            let Ok(session_enum) = (unsafe { session_mgr.GetSessionEnumerator() }) else {
                continue;
            };
            let Ok(session_count) = (unsafe { session_enum.GetCount() }) else {
                continue;
            };
            for s in 0..session_count {
                let Ok(ctl) = (unsafe { session_enum.GetSession(s) }) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(session_pid) = (unsafe { ctl2.GetProcessId() }) else { continue };
                if session_pid != pid {
                    continue;
                }
                if let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() {
                    // SAFETY: Valid `ISimpleAudioVolume` pointer and static zero GUID event context.
                    unsafe {
                        let ok_v = vol.SetMasterVolume(volume, &empty).is_ok();
                        let ok_m = vol.SetMute(mute, &empty).is_ok();
                        if ok_v || ok_m {
                            found = true;
                        }
                    }
                }
            }
        }
        found
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn set_process_volume(_pid: u32, _volume: f32, _mute: bool) -> bool {
        false
    }
}

pub use imp::set_process_volume;
