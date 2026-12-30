//! Native OS Window Orchestrator for Simulated DeX (`scrcpy` virtual windows).
//!
//! Each Android app launched from the Simulated DeX Desktop Shell runs in its
//! own hardware-decoded `scrcpy 5.0.1` SDL3 window. This module binds each
//! `scrcpy` child process PID to its native OS window handle (`HWND` on Windows)
//! so the DeX Taskbar and Window Tiler can:
//!   * Focus / restore a specific app window when clicked in the DeX Taskbar
//!   * Minimize individual or all DeX app windows ("Show Desktop")
//!   * Snap / tile / cascade all running DeX app windows across the monitor work area
//!   * Grant foreground activation permission (`AllowSetForegroundWindow(ASFW_ANY)`)
//!     for single-instance wakeup (ported from `QtScrcpy v4.2.1`).

#[cfg(windows)]
#[allow(clippy::upper_case_acronyms)]
mod imp {
    use std::ffi::c_void;

    type HWND = isize;
    type BOOL = i32;
    type DWORD = u32;
    type UINT = u32;
    type LPARAM = isize;

    const ASFW_ANY: DWORD = 0xFFFF_FFFF;
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_MINIMIZE: i32 = 6;
    const SW_RESTORE: i32 = 9;
    const SWP_NOZORDER: UINT = 0x0004;
    const SWP_NOMOVE: UINT = 0x0002;
    const SWP_NOSIZE: UINT = 0x0001;
    const SWP_NOACTIVATE: UINT = 0x0010;
    const SWP_FRAMECHANGED: UINT = 0x0020;
    const SWP_SHOWWINDOW: UINT = 0x0040;
    const HWND_TOPMOST: HWND = -1;
    const HWND_NOTOPMOST: HWND = -2;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TRANSPARENT: isize = 0x0000_0020;
    const WS_EX_LAYERED: isize = 0x0008_0000;
    const LWA_ALPHA: DWORD = 0x0000_0002;
    const SPI_GETWORKAREA: UINT = 0x0030;

    #[repr(C)]
    #[derive(Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    type WndEnumProc = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn AllowSetForegroundWindow(dwProcessId: DWORD) -> BOOL;
        fn EnumWindows(lpEnumFunc: WndEnumProc, lParam: LPARAM) -> BOOL;
        fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
        fn IsWindowVisible(hWnd: HWND) -> BOOL;
        fn IsIconic(hWnd: HWND) -> BOOL;
        fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
        fn SetForegroundWindow(hWnd: HWND) -> BOOL;
        fn BringWindowToTop(hWnd: HWND) -> BOOL;
        fn GetForegroundWindow() -> HWND;
        fn SetWindowPos(hWnd: HWND, hWndInsertAfter: HWND, X: i32, Y: i32, cx: i32, cy: i32, uFlags: UINT) -> BOOL;
        fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
        fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
        fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        fn SetLayeredWindowAttributes(hwnd: HWND, crKey: DWORD, bAlpha: u8, dwFlags: DWORD) -> BOOL;
        fn SystemParametersInfoW(uiAction: UINT, uiParam: UINT, pvParam: *mut c_void, fWinIni: UINT) -> BOOL;
    }

    struct SearchCtx {
        target_pid: DWORD,
        found_hwnd: HWND,
    }

    unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let ctx = &mut *(lparam as *mut SearchCtx);
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut pid: DWORD = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.target_pid {
                ctx.found_hwnd = hwnd;
                return 0; // Stop enumeration
            }
            1
        }
    }

    fn find_hwnd_for_pid(pid: u32) -> Option<HWND> {
        let mut ctx = SearchCtx { target_pid: pid, found_hwnd: 0 };
        unsafe {
            EnumWindows(enum_windows_cb, &mut ctx as *mut SearchCtx as LPARAM);
        }
        if ctx.found_hwnd != 0 { Some(ctx.found_hwnd) } else { None }
    }

    pub fn allow_set_foreground_any() {
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    pub fn focus_pid(pid: u32) -> bool {
        if let Some(hwnd) = find_hwnd_for_pid(pid) {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                if IsIconic(hwnd) != 0 {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd) != 0
            }
        } else {
            false
        }
    }

    pub fn minimize_pid(pid: u32) -> bool {
        if let Some(hwnd) = find_hwnd_for_pid(pid) { unsafe { ShowWindow(hwnd, SW_MINIMIZE) != 0 } } else { false }
    }

    pub fn set_bounds_pid(pid: u32, x: i32, y: i32, w: i32, h: i32) -> bool {
        if let Some(hwnd) = find_hwnd_for_pid(pid) {
            unsafe {
                if IsIconic(hwnd) != 0 {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetWindowPos(hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_SHOWWINDOW);
                let _ = SetForegroundWindow(hwnd);
            }
            true
        } else {
            false
        }
    }

    /// Shows the window and brings it in front, or hides it (the app's own window, from the tray).
    /// Sends messages to the window's thread: never call it from inside a GPUI update (AGENTS.md 6).
    pub fn set_shown(hwnd: isize, shown: bool) {
        unsafe {
            if shown {
                let _ = ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
                let _ = SetForegroundWindow(hwnd);
            } else {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    /// Shown, not minimized, and the foreground window. Only reads state.
    pub fn in_front(hwnd: isize) -> bool {
        unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 && GetForegroundWindow() == hwnd }
    }

    /// Toggles `HWND_TOPMOST` on a standalone window. Never call from a GPUI update (AGENTS.md 6).
    pub fn set_always_on_top(hwnd: isize, on: bool) -> bool {
        let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        unsafe { SetWindowPos(hwnd, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) != 0 }
    }

    /// Sets window opacity (`0..=255`) via `WS_EX_LAYERED` + `LWA_ALPHA`.
    /// Never call from a GPUI update (AGENTS.md 6).
    pub fn set_opacity(hwnd: isize, alpha: u8) -> bool {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if alpha == u8::MAX {
                let _ = SetLayeredWindowAttributes(hwnd, 0, u8::MAX, LWA_ALPHA);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
                true
            } else {
                if ex & WS_EX_LAYERED == 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED);
                }
                SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
            }
        }
    }

    /// Toggles click-through Ghost mode (`WS_EX_LAYERED | WS_EX_TRANSPARENT` + topmost).
    /// When disabling, restores `alpha` and `restore_topmost`. Never call from a GPUI update (AGENTS.md 6).
    pub fn set_click_through(hwnd: isize, on: bool, alpha: u8, restore_topmost: bool) -> bool {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
            if on {
                let next_ex = ex | WS_EX_LAYERED | WS_EX_TRANSPARENT;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                let ok_alpha = SetLayeredWindowAttributes(hwnd, 0, alpha.clamp(60, 235), LWA_ALPHA) != 0;
                let ok_pos = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) != 0;
                ok_alpha && ok_pos
            } else {
                let mut next_ex = ex & !WS_EX_TRANSPARENT;
                if alpha == u8::MAX {
                    let _ = SetLayeredWindowAttributes(hwnd, 0, u8::MAX, LWA_ALPHA);
                    next_ex &= !WS_EX_LAYERED;
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                } else {
                    next_ex |= WS_EX_LAYERED;
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex);
                    let _ = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                }
                let after = if restore_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                SetWindowPos(hwnd, after, 0, 0, 0, 0, flags) != 0
            }
        }
    }

    pub fn get_window_rect_pid(pid: u32) -> Option<(i32, i32, i32, i32)> {
        let hwnd = find_hwnd_for_pid(pid)?;
        let mut rect = RECT::default();
        let ok = unsafe { GetWindowRect(hwnd, &mut rect) };
        (ok != 0 && rect.right > rect.left && rect.bottom > rect.top).then_some((
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
        ))
    }

    pub fn work_area() -> (i32, i32, i32, i32) {
        let mut rect = RECT::default();
        let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rect as *mut RECT as *mut c_void, 0) };
        if ok != 0 && rect.right > rect.left && rect.bottom > rect.top {
            (rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top)
        } else {
            (0, 0, 1920, 1040)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn allow_set_foreground_any() {}
    pub fn focus_pid(_pid: u32) -> bool {
        false
    }
    pub fn minimize_pid(_pid: u32) -> bool {
        false
    }
    pub fn set_bounds_pid(_pid: u32, _x: i32, _y: i32, _w: i32, _h: i32) -> bool {
        false
    }
    pub fn set_shown(_hwnd: isize, _shown: bool) {}
    pub fn in_front(_hwnd: isize) -> bool {
        true
    }
    pub fn set_always_on_top(_hwnd: isize, _on: bool) -> bool {
        false
    }
    pub fn set_opacity(_hwnd: isize, _alpha: u8) -> bool {
        false
    }
    pub fn set_click_through(_hwnd: isize, _on: bool, _alpha: u8, _restore_topmost: bool) -> bool {
        false
    }
    pub fn get_window_rect_pid(_pid: u32) -> Option<(i32, i32, i32, i32)> {
        None
    }
    pub fn work_area() -> (i32, i32, i32, i32) {
        (0, 0, 1920, 1040)
    }
}

pub use imp::{
    allow_set_foreground_any, focus_pid, get_window_rect_pid, in_front, minimize_pid, set_always_on_top,
    set_bounds_pid, set_click_through, set_opacity, set_shown, work_area,
};

/// Arrange a slice of running `scrcpy` PIDs according to `layout`:
/// - `"side-by-side"`: split screen horizontally across all windows
/// - `"grid"`: tile windows in a balanced `cols × rows` grid
/// - `"cascade"`: diagonal desktop cascade from top-left
/// - `"minimize-all"`: minimize all virtual windows (Show Desktop)
/// - `"restore-all"`: restore and focus all virtual windows
pub fn arrange_pids(pids: &[u32], layout: &str) -> usize {
    if pids.is_empty() {
        return 0;
    }

    match layout {
        "minimize-all" => pids.iter().filter(|&&pid| minimize_pid(pid)).count(),
        "restore-all" => pids.iter().filter(|&&pid| focus_pid(pid)).count(),
        "cascade" => {
            let (wx, wy, ww, wh) = work_area();
            let win_w = ((ww as f32) * 0.62) as i32;
            let win_h = ((wh as f32) * 0.68) as i32;
            let mut moved = 0;
            for (i, &pid) in pids.iter().enumerate() {
                let offset = (i as i32) * 38;
                let x = (wx + 48 + offset).min(wx + ww - win_w.max(320));
                let y = (wy + 40 + offset).min(wy + wh - win_h.max(240));
                if set_bounds_pid(pid, x, y, win_w, win_h) {
                    moved += 1;
                }
            }
            moved
        }
        "side-by-side" => {
            let (wx, wy, ww, wh) = work_area();
            let n = pids.len() as i32;
            let gap = 8;
            let tile_w = ((ww - gap * (n + 1)) / n).max(320);
            let tile_h = (wh - gap * 2).max(240);
            let mut moved = 0;
            for (i, &pid) in pids.iter().enumerate() {
                let x = wx + gap + (i as i32) * (tile_w + gap);
                let y = wy + gap;
                if set_bounds_pid(pid, x, y, tile_w, tile_h) {
                    moved += 1;
                }
            }
            moved
        }
        _ => {
            // Default: "grid" (2x2 or balanced cols x rows)
            let (wx, wy, ww, wh) = work_area();
            let count = pids.len();
            let cols = (count as f64).sqrt().ceil() as i32;
            let rows = ((count as i32) + cols - 1) / cols;
            let gap = 10;
            let tile_w = ((ww - gap * (cols + 1)) / cols).max(300);
            let tile_h = ((wh - gap * (rows + 1)) / rows).max(220);
            let mut moved = 0;
            for (i, &pid) in pids.iter().enumerate() {
                let c = (i as i32) % cols;
                let r = (i as i32) / cols;
                let x = wx + gap + c * (tile_w + gap);
                let y = wy + gap + r * (tile_h + gap);
                if set_bounds_pid(pid, x, y, tile_w, tile_h) {
                    moved += 1;
                }
            }
            moved
        }
    }
}
