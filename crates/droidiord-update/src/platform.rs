//! The few OS calls the updater needs: wait for a process to exit, start one
//! that outlives us.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::time::Duration;

    type Handle = *mut c_void;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
        // SAFETY: OpenProcess has no preconditions; a null handle means the
        // process is gone (or not ours), which we treat as exited.
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            return true;
        }
        let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: `handle` is a valid process handle opened with SYNCHRONIZE
        // and closed exactly once below.
        let result = unsafe { WaitForSingleObject(handle, millis) };
        // SAFETY: see above.
        unsafe { CloseHandle(handle) };
        result == WAIT_OBJECT_0
    }
}

#[cfg(not(windows))]
mod imp {
    use std::time::{Duration, Instant};

    fn alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if !alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        !alive(pid)
    }
}

/// Wait until process `pid` has exited. `false` on timeout.
pub fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    imp::wait_for_exit(pid, timeout)
}

/// Start `program` so it keeps running after we exit, with optional working
/// directory and extra environment variables. Returns its pid.
pub fn spawn_detached_in_with_env(
    program: &Path,
    args: &[String],
    current_dir: Option<&Path>,
    env: &[(&str, &str)],
) -> io::Result<u32> {
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = current_dir {
        command.current_dir(dir);
    }
    for (k, v) in env {
        command.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    Ok(command.spawn()?.id())
}

/// Start `program` so it keeps running after we exit. Returns its pid.
pub fn spawn_detached(program: &Path, args: &[String]) -> io::Result<u32> {
    spawn_detached_in_with_env(program, args, None, &[])
}

/// The name of this platform's executable for `stem` (`droidiord.exe` on Windows).
pub fn exe_name(stem: &str) -> String {
    if cfg!(windows) { format!("{stem}.exe") } else { stem.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_process_counts_as_exited() {
        let mut child = if cfg!(windows) {
            Command::new("cmd").args(["/C", "exit 0"]).spawn().unwrap()
        } else {
            Command::new("true").spawn().unwrap()
        };
        let pid = child.id();
        child.wait().unwrap();
        assert!(wait_for_exit(pid, Duration::from_secs(5)));
    }
}
