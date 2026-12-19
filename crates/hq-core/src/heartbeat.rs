//! Is a process alive. Harness heartbeat files used to live here too; nothing wrote them any more,
//! so they and their sweep are gone (old files under `_system/heartbeats/` are simply left).

/// Check if a process is alive by PID.
#[cfg(windows)]
pub fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return false;
    }
    // SAFETY: plain Win32 calls; the handle is closed on every path that opened it.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            // Access denied still means the process exists; anything else means it does not.
            return std::io::Error::last_os_error().raw_os_error() == Some(5);
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code) != 0;
        CloseHandle(handle);
        ok && code == STILL_ACTIVE as u32
    }
}

/// Check if a process is alive by PID.
#[cfg(not(windows))]
pub fn is_pid_alive(pid: u32) -> bool {
    // On Unix, kill(pid, 0) checks if process exists without sending a signal
    // pid 0 and values above i32::MAX would address a process group, not a process.
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid == 0 {
        return false;
    }
    // EPERM means the process exists but belongs to someone else.
    unsafe {
        libc::kill(pid, 0) == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
}

#[cfg(test)]
mod pid_tests {
    use super::is_pid_alive;

    #[test]
    fn own_pid_is_alive_and_invalid_pids_are_not() {
        assert!(is_pid_alive(std::process::id()));
        assert!(!is_pid_alive(0));
        assert!(!is_pid_alive(u32::MAX));
    }
}
