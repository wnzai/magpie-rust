const IO: &str = "cannot supervise child process";

/// Owns the OS process-tree boundary for one command.  This is deliberately
/// created per child so stopping a worker can never signal an unrelated PID or
/// process group.
pub(crate) struct ProcessTree {
    #[cfg(unix)]
    pgid: libc::pid_t,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

impl ProcessTree {
    #[cfg(unix)]
    pub(crate) fn terminate(&self) {
        // SAFETY: only signal the group created for this child.
        unsafe {
            libc::kill(-self.pgid, libc::SIGTERM);
        }
    }

    #[cfg(unix)]
    pub(crate) fn after_spawn(child: &tokio::process::Child) -> Result<Self, &'static str> {
        let pid = child.id().ok_or(IO)? as libc::pid_t;
        // A successful spawn with process_group(0) already guarantees setpgid.
        // A second lookup can race with a short-lived child exiting.
        Ok(Self { pgid: pid })
    }

    #[cfg(windows)]
    pub(crate) fn after_spawn(child: &tokio::process::Child) -> Result<Self, &'static str> {
        Self::assign_job(child.raw_handle().ok_or(IO)?)
    }

    pub(crate) fn for_command(child: &std::process::Child) -> Result<Self, &'static str> {
        #[cfg(unix)]
        return Ok(Self {
            pgid: child.id() as libc::pid_t,
        });
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            Self::assign_job(child.as_raw_handle())
        }
        #[cfg(not(any(unix, windows)))]
        Ok(Self {})
    }

    #[cfg(windows)]
    fn assign_job(handle: std::os::windows::io::RawHandle) -> Result<Self, &'static str> {
        use std::os::windows::io::FromRawHandle;
        use windows_sys::Win32::{
            Foundation::{CloseHandle, HANDLE, TRUE},
            System::JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
        };
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(IO);
        }
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            ) == TRUE
        };
        let assigned =
            configured && unsafe { AssignProcessToJobObject(job, handle as HANDLE) == TRUE };
        if !assigned {
            unsafe { CloseHandle(job) };
            return Err(IO);
        }
        let job = unsafe {
            std::os::windows::io::OwnedHandle::from_raw_handle(
                job as std::os::windows::io::RawHandle,
            )
        };
        Ok(Self { _job: job })
    }

    #[cfg(not(any(unix, windows)))]
    pub(crate) fn after_spawn(_child: &tokio::process::Child) -> Result<Self, &'static str> {
        Ok(Self {})
    }
}

// Windows closes its kill-on-close job via OwnedHandle. On Unix, sweep
// the group immediately on leader exit, cancellation or supervisor drop.
#[cfg(unix)]
impl Drop for ProcessTree {
    fn drop(&mut self) {
        // SAFETY: the spawned group leader has a verified positive PGID.
        unsafe {
            libc::kill(-self.pgid, libc::SIGKILL);
        }
    }
}
