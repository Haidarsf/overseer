//! Processes, and opening files with their usual programs.

use crate::ActionResult;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

/// Keeps a console program from flashing a window.
pub fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 {
        return false;
    }
    // SAFETY: plain calls with a handle that is checked and closed here
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED; // running, but someone else's
        }
        let mut code = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE as u32
    }
}

#[cfg(unix)]
pub fn process_alive(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 only asks whether the process exists
    pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(windows)]
fn taskkill(pid: u32, flags: &[&str]) {
    let _ = hidden(Command::new("taskkill").args(["/PID", &pid.to_string()]).args(flags)).output();
}

#[cfg(unix)]
fn signal(pid: u32, sig: i32) {
    if let Ok(pid) = i32::try_from(pid) {
        // SAFETY: sends a signal; a process that is gone is an error we don't need
        unsafe { libc::kill(pid, sig) };
    }
}

/// Force-closes a process and the ones it started.
pub fn kill_tree(pid: u32) {
    #[cfg(windows)]
    taskkill(pid, &["/T", "/F"]);
    #[cfg(unix)]
    signal(pid, libc::SIGKILL);
}

/// Stops a session: asks politely first (Ctrl+C, then a request to end; on Windows a close request), and only
/// force-closes it if it's still running after `grace`.
pub fn stop_gracefully(pid: u32, grace: Duration) -> ActionResult {
    if !process_alive(pid) {
        return ActionResult::good("That session isn't running any more.");
    }
    let gone_within = |wait: Duration| {
        let start = Instant::now();
        while start.elapsed() < wait {
            if !process_alive(pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        !process_alive(pid)
    };
    #[cfg(windows)]
    {
        taskkill(pid, &[]);
        if gone_within(grace) {
            return ActionResult::good("Session stopped.");
        }
    }
    #[cfg(unix)]
    for (sig, message) in [(libc::SIGINT, "Session stopped (interrupted)."), (libc::SIGTERM, "Session stopped.")] {
        signal(pid, sig);
        if gone_within(grace / 2) {
            return ActionResult::good(message);
        }
    }
    kill_tree(pid);
    if gone_within(Duration::from_secs(3)) {
        ActionResult::good("The session didn't stop on request, so it was force-closed.")
    } else {
        ActionResult::bad("Couldn't stop the session.")
    }
}

/// Opens a file, folder or web page with its usual program.
pub fn open(what: impl AsRef<std::ffi::OsStr>) {
    let what = what.as_ref();
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let wide: Vec<u16> = what.encode_wide().chain([0]).collect();
        // SAFETY: `wide` ends with a zero and lives until the call returns
        unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(what).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = Command::new("xdg-open").arg(what).spawn();
}

/// Shows a file in its folder.
pub fn reveal(file: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // explorer needs exactly this form, with the quotes after the comma
        let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", file.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(file).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(dir) = file.parent() {
        open(dir);
    }
}
