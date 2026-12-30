//! Cross-platform process spawning helpers.

/// Build a `tokio::process::Command` that does not open a console window on
/// Windows (`CREATE_NO_WINDOW`). On other platforms it is a plain command.
pub fn tokio_command(program: &str) -> tokio::process::Command {
    tokio::process::Command::from(std_command(program))
}

/// A scrcpy command that uses the same adb as the rest of the app: scrcpy
/// reads the `ADB` variable, and two different adb versions fight over the
/// server on port 5037.
pub fn scrcpy_command(program: &str) -> tokio::process::Command {
    let mut command = tokio_command(program);
    if let Some(adb) = crate::scrcpy::resolve_binary("adb", None) {
        command.env("ADB", adb);
    }
    command
}

/// Make `child` die with the app, even when the app crashes or is killed: it
/// joins a kill-on-close Job Object whose only handle this process holds.
/// Use it for scrcpy and mirror-server children, never for the adb server
/// (it is shared with other tools and must outlive the app).
#[cfg(windows)]
pub fn tie_to_app(child: &impl std::os::windows::io::AsRawHandle) {
    if let Some(job) = app_job() {
        // SAFETY: both handles are valid; the child handle is borrowed for the call only.
        let assigned = unsafe {
            windows::Win32::System::JobObjects::AssignProcessToJobObject(
                windows::Win32::Foundation::HANDLE(job.0),
                windows::Win32::Foundation::HANDLE(child.as_raw_handle()),
            )
        };
        if let Err(e) = assigned {
            tracing::warn!("could not tie a child process to the app: {e}");
        }
    }
}

#[cfg(not(windows))]
pub fn tie_to_app<T>(_child: &T) {}

#[cfg(windows)]
struct Job(*mut std::ffi::c_void);
// SAFETY: a job handle is a process-wide kernel handle, usable from any thread.
#[cfg(windows)]
unsafe impl Send for Job {}
#[cfg(windows)]
unsafe impl Sync for Job {}

#[cfg(windows)]
fn app_job() -> Option<&'static Job> {
    use windows::Win32::System::JobObjects::{
        CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    static JOB: std::sync::OnceLock<Option<Job>> = std::sync::OnceLock::new();
    JOB.get_or_init(|| {
        // SAFETY: plain Win32 calls; `info` outlives the call that reads it. The handle
        // is never closed on purpose: the OS closes it at exit, which kills the members.
        unsafe {
            let job = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if set_ok.is_err() {
                let _ = windows::Win32::Foundation::CloseHandle(job);
                return None;
            }
            Some(Job(job.0))
        }
    })
    .as_ref()
}

/// The blocking twin of [`tokio_command`], for shutdown paths that run after
/// the async runtime has stopped.
pub fn std_command(program: &str) -> std::process::Command {
    #[allow(unused_mut)]
    let mut command = std::process::Command::new(program);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    command
}
