//! COM apartment RAII guard and wide-string helpers for Windows audio APIs.

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::HRESULT;

    const RPC_E_CHANGED_MODE: HRESULT = HRESULT(-2147417846i32);

    /// RAII guard for COM apartment initialization on a thread.
    ///
    /// Calls `CoInitializeEx` on creation and `CoUninitialize` on drop,
    /// only when this thread took ownership of the apartment.
    pub struct ComApartment {
        owns: bool,
    }

    impl ComApartment {
        /// Initializes the current thread as STA (`COINIT_APARTMENTTHREADED`).
        pub fn init() -> Result<Self, String> {
            // SAFETY: Plain Win32 COM apartment initialization for this thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            match hr {
                h if h.is_ok() => Ok(Self { owns: true }),
                h if h == RPC_E_CHANGED_MODE => Ok(Self { owns: false }),
                h => Err(format!("CoInitializeEx failed: 0x{:X}", h.0)),
            }
        }

        /// Initializes the current thread as MTA (`COINIT_MULTITHREADED`).
        pub fn init_mta() -> Result<Self, String> {
            // SAFETY: Plain Win32 COM apartment initialization for this thread.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            match hr {
                h if h.is_ok() => Ok(Self { owns: true }),
                h if h == RPC_E_CHANGED_MODE => Ok(Self { owns: false }),
                h => Err(format!("CoInitializeEx failed: 0x{:X}", h.0)),
            }
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            if self.owns {
                // SAFETY: Matches the successful `CoInitializeEx` call above.
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    /// Encodes `s` as a null-terminated UTF-16 buffer for Win32 APIs.
    pub fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct ComApartment;

    impl ComApartment {
        pub fn init() -> Result<Self, String> {
            Ok(Self)
        }

        pub fn init_mta() -> Result<Self, String> {
            Ok(Self)
        }
    }

    pub fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

pub use imp::{ComApartment, to_wide};
