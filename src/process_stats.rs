//! Lightweight current-process memory telemetry (RSS) without spawning child processes.

/// Returns the current process resident set size in bytes, or `None` on unsupported platforms.
pub fn rss_bytes() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        use std::mem::{MaybeUninit, size_of};
        let mut info = MaybeUninit::<libc::proc_taskinfo>::uninit();
        let size = size_of::<libc::proc_taskinfo>() as libc::c_int;
        let pid = std::process::id() as libc::c_int;
        // SAFETY: `info` is a valid buffer of `size` bytes matching `PROC_PIDTASKINFO`.
        let ret = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTASKINFO,
                0,
                info.as_mut_ptr().cast::<libc::c_void>(),
                size,
            )
        };
        if ret == size {
            // SAFETY: kernel initialized the full `proc_taskinfo` struct.
            let info = unsafe { info.assume_init() };
            if info.pti_resident_size > 0 {
                return Some(info.pti_resident_size);
            }
        }
        None
    }

    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
        let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: `sysconf(_SC_PAGESIZE)` is thread-safe and has no preconditions.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size > 0 && resident_pages > 0 {
            resident_pages.checked_mul(page_size as u64)
        } else {
            None
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::rss_bytes;

    #[test]
    fn reads_current_process_rss_on_supported_platforms() {
        let rss = rss_bytes();
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let bytes = rss.expect("expected RSS on macOS/Linux");
            assert!(bytes > 0, "expected positive RSS, got {bytes}");
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            assert!(rss.is_none());
        }
    }
}
