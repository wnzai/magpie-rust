use super::{Approval, Result};
use serde_json::Value;
#[cfg(any(target_os = "macos", all(unix, test)))]
use std::{
    collections::VecDeque,
    ffi::OsString,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

use std::{
    ffi::OsStr,
    fs,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::{ChildStdin, ChildStdout, Command},
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, timeout_at},
};

const IO: &str = "cannot prepare local plugin worker";

/// Owns the OS process-tree boundary for one Bun worker.  This is deliberately
/// created per child so stopping a worker can never signal an unrelated PID or
/// process group.
pub(super) struct ProcessTree {
    #[cfg(unix)]
    pgid: libc::pid_t,
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
}

impl ProcessTree {
    #[cfg(unix)]
    pub(super) fn terminate(&self) {
        // SAFETY: only signal the group created for this worker.
        unsafe {
            libc::kill(-self.pgid, libc::SIGTERM);
        }
    }

    #[cfg(unix)]
    pub(super) fn after_spawn(child: &tokio::process::Child) -> Result<Self> {
        let pid = child.id().ok_or(IO)? as libc::pid_t;
        // A successful spawn with process_group(0) already guarantees setpgid.
        // A second lookup can race with a short-lived child exiting.
        Ok(Self { pgid: pid })
    }

    #[cfg(windows)]
    pub(super) fn after_spawn(child: &tokio::process::Child) -> Result<Self> {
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
        let assigned = configured
            && child.raw_handle().is_some_and(|handle| unsafe {
                AssignProcessToJobObject(job, handle as HANDLE) == TRUE
            });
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
    pub(super) fn after_spawn(_child: &tokio::process::Child) -> Result<Self> {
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

#[cfg(target_os = "macos")]
pub(super) const NO_BUN: &str = "Bun unavailable; install Bun and put its directory on PATH, or install a user- or root-owned, non-world-writable copy at ~/.bun/bin/bun, /opt/homebrew/bin/bun, or /usr/local/bin/bun";
#[cfg(not(target_os = "macos"))]
pub(super) const NO_BUN: &str = "Bun unavailable, install Bun separately and put it on PATH";

#[cfg(any(target_os = "macos", all(unix, test)))]
const UNSAFE_BUN: &str = "Bun unavailable; skipped an unverified macOS fallback Bun binary (must be a non-world-writable executable inside ~/.bun, /opt/homebrew, or /usr/local owned by your user or root). Fix its permissions/ownership or put a trusted Bun directory on PATH";

#[cfg(target_os = "macos")]
const NO_BUN_HINT: &str = "Install Bun and put its directory on PATH, or install a standard copy at ~/.bun/bin/bun, /opt/homebrew/bin/bun, or /usr/local/bin/bun (owned by your user or root and not world-writable), then retry the probe.";
#[cfg(not(target_os = "macos"))]
const NO_BUN_HINT: &str = "Install Bun and put its directory on PATH, then retry the probe.";

#[cfg(any(target_os = "macos", all(unix, test)))]
const UNSAFE_BUN_HINT: &str = "Skipped an unverified macOS fallback Bun binary. Verify ownership (your user or root), remove world-write permissions and external symlinks under ~/.bun, /opt/homebrew, or /usr/local, or put a trusted Bun directory on PATH, then retry the probe.";

#[cfg(any(target_os = "macos", all(unix, test)))]
const MAX_SYMLINK_HOPS: usize = 16;

pub(super) fn is_executable_file(path: &std::path::Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
#[derive(Debug, PartialEq, Eq)]
enum Candidate {
    Missing,
    Unsafe,
    Safe(PathBuf),
}

#[cfg(any(target_os = "macos", all(unix, test)))]
struct FallbackConfig {
    euid: u32,
    user_home: Option<PathBuf>,
    homebrew_prefixes: Vec<PathBuf>,
    root_stop: PathBuf,
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn has_macos_system_path(path: &OsStr) -> bool {
    let mut has_usr_bin = false;
    let mut has_bin = false;
    for dir in std::env::split_paths(path) {
        if dir == Path::new("/usr/bin") {
            has_usr_bin = true;
        } else if dir == Path::new("/bin") {
            has_bin = true;
        }
    }
    has_usr_bin && has_bin
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn trusted_owner(uid: u32, euid: u32) -> bool {
    uid == 0 || uid == euid
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn valid_executable_mode(mode: u32) -> bool {
    (mode & 0o111 != 0) && (mode & 0o002 == 0) && (mode & 0o6000 == 0)
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn is_normalized_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, Component::CurDir | Component::ParentDir))
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn safe_real_dir_chain(dir: &Path, euid: u32, root_stop: &Path) -> bool {
    if !is_normalized_absolute(dir) || !dir.starts_with(root_stop) {
        return false;
    }
    let mut cur = dir;
    loop {
        let Ok(meta) = fs::symlink_metadata(cur) else {
            return false;
        };
        if !meta.is_dir() || !trusted_owner(meta.uid(), euid) || (meta.mode() & 0o002 != 0) {
            return false;
        }
        if cur == root_stop {
            return true;
        }
        let Some(parent) = cur.parent() else {
            return false;
        };
        cur = parent;
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn safe_ancestor_chain(dir: &Path, euid: u32, root_stop: &Path) -> bool {
    if !is_normalized_absolute(dir) || !dir.starts_with(root_stop) {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if !meta.is_dir() || !trusted_owner(meta.uid(), euid) || (meta.mode() & 0o002 != 0) {
        return false;
    }
    let mut cur = dir;
    while cur != root_stop {
        let Some(parent) = cur.parent() else {
            return false;
        };
        let Ok(meta) = fs::symlink_metadata(parent) else {
            return false;
        };
        if meta.is_dir() {
            if !trusted_owner(meta.uid(), euid) || (meta.mode() & 0o002 != 0) {
                return false;
            }
        } else if meta.file_type().is_symlink() {
            // Allow only root-owned OS directory symlinks above the trusted prefix
            // (for example /var -> private/var on macOS).
            if meta.uid() != 0 {
                return false;
            }
            let Ok(canonical) = fs::canonicalize(parent) else {
                return false;
            };
            if !safe_real_dir_chain(&canonical, euid, root_stop) {
                return false;
            }
        } else {
            return false;
        }
        cur = parent;
    }
    true
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn verify_fallback_candidate(
    prefix: &Path,
    required_home: Option<&Path>,
    euid: u32,
    root_stop: &Path,
) -> Candidate {
    let entry = prefix.join("bin").join("bun");
    match fs::symlink_metadata(&entry) {
        Ok(_) => (),
        Err(err) if err.kind() == ErrorKind::NotFound => return Candidate::Missing,
        Err(_) => return Candidate::Unsafe,
    }
    if let Some(home) = required_home {
        let Ok(meta) = fs::symlink_metadata(home) else {
            return Candidate::Unsafe;
        };
        if !meta.is_dir() || meta.uid() != euid || (meta.mode() & 0o002 != 0) {
            return Candidate::Unsafe;
        }
    }
    if !safe_ancestor_chain(prefix, euid, root_stop) {
        return Candidate::Unsafe;
    }
    let Ok(canonical_prefix) = fs::canonicalize(prefix) else {
        return Candidate::Unsafe;
    };
    let bin_dir = prefix.join("bin");
    let Ok(bin_meta) = fs::symlink_metadata(&bin_dir) else {
        return Candidate::Unsafe;
    };
    if !bin_meta.is_dir() || !trusted_owner(bin_meta.uid(), euid) || (bin_meta.mode() & 0o002 != 0)
    {
        return Candidate::Unsafe;
    }

    let mut cur = bin_dir;
    let mut pending: VecDeque<OsString> = VecDeque::from([OsString::from("bun")]);
    let mut hops = 0usize;

    while let Some(seg) = pending.pop_front() {
        if seg == "." {
            continue;
        }
        if seg == ".." {
            if cur == prefix {
                return Candidate::Unsafe;
            }
            if !cur.pop() || !cur.starts_with(prefix) {
                return Candidate::Unsafe;
            }
            continue;
        }
        cur.push(&seg);
        let Ok(meta) = fs::symlink_metadata(&cur) else {
            return Candidate::Unsafe;
        };
        if !trusted_owner(meta.uid(), euid) {
            return Candidate::Unsafe;
        }
        if meta.file_type().is_symlink() {
            hops += 1;
            if hops > MAX_SYMLINK_HOPS {
                return Candidate::Unsafe;
            }
            let Ok(target) = fs::read_link(&cur) else {
                return Candidate::Unsafe;
            };
            if target.as_os_str().is_empty() || !cur.pop() {
                return Candidate::Unsafe;
            }
            let mut replacement = Vec::new();
            let iter_path = if target.is_absolute() {
                let rel = target
                    .strip_prefix(prefix)
                    .or_else(|_| target.strip_prefix(&canonical_prefix));
                let Ok(rel) = rel else {
                    return Candidate::Unsafe;
                };
                cur = prefix.to_path_buf();
                rel
            } else {
                target.as_path()
            };
            for comp in iter_path.components() {
                match comp {
                    Component::CurDir => (),
                    Component::ParentDir => replacement.push(OsString::from("..")),
                    Component::Normal(part) => replacement.push(part.to_os_string()),
                    Component::RootDir | Component::Prefix(_) => return Candidate::Unsafe,
                }
            }
            if replacement.is_empty() {
                return Candidate::Unsafe;
            }
            for part in replacement.into_iter().rev() {
                pending.push_front(part);
            }
        } else if pending.is_empty() {
            if meta.is_file() && valid_executable_mode(meta.mode()) && cur.starts_with(prefix) {
                return Candidate::Safe(cur);
            }
            return Candidate::Unsafe;
        } else if !meta.is_dir() || (meta.mode() & 0o002 != 0) {
            return Candidate::Unsafe;
        }
    }
    Candidate::Unsafe
}

#[cfg(target_os = "macos")]
fn system_user_home(euid: libc::uid_t) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let mut pwd = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut size = match unsafe { libc::sysconf(libc::_SC_GETPW_R_SIZE_MAX) } {
        n if n > 0 => (n as usize).min(64 * 1024),
        _ => 4096,
    };
    let mut buf = vec![0u8; size];
    loop {
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: `pwd`, `buf`, and `result` are valid writable buffers of the passed size.
        let rc = unsafe {
            libc::getpwuid_r(
                euid,
                pwd.as_mut_ptr(),
                buf.as_mut_ptr().cast::<libc::c_char>(),
                buf.len(),
                &mut result,
            )
        };
        if rc == 0 {
            if result.is_null() {
                return None;
            }
            // SAFETY: `getpwuid_r` returned 0 with a non-null `result` pointing into `pwd`.
            let pwd = unsafe { pwd.assume_init() };
            if pwd.pw_uid != euid || pwd.pw_dir.is_null() {
                return None;
            }
            // SAFETY: `pw_dir` is a valid NUL-terminated C string inside `buf`.
            let bytes = unsafe { std::ffi::CStr::from_ptr(pwd.pw_dir) }.to_bytes();
            if bytes.is_empty() {
                return None;
            }
            let path = PathBuf::from(OsString::from_vec(bytes.to_vec()));
            return is_normalized_absolute(&path).then_some(path);
        }
        if rc == libc::ERANGE && size < 1024 * 1024 {
            size *= 2;
            buf.resize(size, 0);
            continue;
        }
        return None;
    }
}

#[cfg(target_os = "macos")]
fn macos_fallback_config() -> Option<FallbackConfig> {
    // SAFETY: POSIX credential getters have no preconditions.
    let (uid, euid, gid, egid) = unsafe {
        (
            libc::getuid(),
            libc::geteuid(),
            libc::getgid(),
            libc::getegid(),
        )
    };
    if uid != euid || gid != egid {
        return None;
    }
    Some(FallbackConfig {
        euid,
        user_home: system_user_home(euid),
        homebrew_prefixes: vec![PathBuf::from("/opt/homebrew"), PathBuf::from("/usr/local")],
        root_stop: PathBuf::from("/"),
    })
}

pub(super) fn standard_candidates(path: &OsStr) -> Vec<std::result::Result<PathBuf, String>> {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Vec::new()
    }
    #[cfg(target_os = "macos")]
    {
        if !has_macos_system_path(path) {
            return Vec::new();
        }
        let Some(cfg) = macos_fallback_config() else {
            return Vec::new();
        };
        verified_locations(&cfg)
    }
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn verified_locations(cfg: &FallbackConfig) -> Vec<std::result::Result<PathBuf, String>> {
    let user = cfg
        .user_home
        .as_deref()
        .map(|home| (home.join(".bun"), Some(home)));
    user.into_iter()
        .chain(cfg.homebrew_prefixes.iter().map(|dir| (dir.clone(), None)))
        .filter_map(|(prefix, home)| {
            match verify_fallback_candidate(&prefix, home, cfg.euid, &cfg.root_stop) {
                Candidate::Safe(file) => Some(Ok(file)),
                Candidate::Missing => None,
                Candidate::Unsafe => Some(Err(format!(
                    "{}: rejected ownership, permissions or link outside the allowed directory",
                    prefix.join("bin/bun").display()
                ))),
            }
        })
        .collect()
}

pub(super) async fn bun() -> Result<PathBuf> {
    super::bun::runtime().await
}

#[cfg(any(target_os = "macos", all(unix, test)))]
fn bun_issue_for(result: Result<PathBuf>) -> Option<&'static str> {
    match result {
        Ok(_) => None,
        Err(err) if err == UNSAFE_BUN => Some(UNSAFE_BUN_HINT),
        Err(_) => Some(NO_BUN_HINT),
    }
}

pub(super) async fn bun_issue() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        bun_issue_for(bun().await)
    }
    #[cfg(not(target_os = "macos"))]
    {
        bun().await.err().map(|_| NO_BUN_HINT)
    }
}

pub(super) struct Worker {
    cancel: Option<oneshot::Sender<()>>,
    done: JoinHandle<Result<(ExitStatus, tempfile::TempDir)>>,
}

impl Worker {
    pub async fn wait(&mut self) -> Result<(ExitStatus, tempfile::TempDir)> {
        let result = (&mut self.done).await;
        self.cancel = None;
        result.map_err(|_| "cannot wait for Bun plugin")?
    }

    pub async fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
            let _ = self.wait().await;
        }
    }
}

pub(super) async fn spawn(approval: &Approval) -> Result<(Worker, ChildStdin)> {
    let (worker, stdin, _) =
        spawn_script(approval, include_str!("worker.mjs"), None, false).await?;
    Ok((worker, stdin))
}

pub(super) async fn spawn_script(
    approval: &Approval,
    program: &str,
    input: Option<&str>,
    stream: bool,
) -> Result<(Worker, ChildStdin, Option<ChildStdout>)> {
    let bun = bun().await?;
    spawn_script_with_bun(bun, approval, program, input, stream, None, None)
}

fn spawn_script_with_bun(
    bun: PathBuf,
    approval: &Approval,
    program: &str,
    input: Option<&str>,
    stream: bool,
    profile: Option<&std::path::Path>,
    runtime: Option<&super::Runtime>,
) -> Result<(Worker, ChildStdin, Option<ChildStdout>)> {
    let Spawned {
        mut child,
        tree,
        temp,
        _lease: _,
    } = spawn_process(
        bun,
        approval,
        program,
        input,
        stream,
        profile,
        runtime.map(Execution::Once),
    )?;
    let stdin = child.stdin.take().ok_or(IO)?;
    let stdout = child.stdout.take();
    // Keep ownership of the process and snapshot even if the HTTP request
    // or its response body is dropped. Closing the sender also cancels.
    let (cancel, cancelled) = oneshot::channel();
    let done = tokio::spawn(async move {
        let status = tokio::select! {
            status = child.wait() => { drop(tree); status },
            _ = cancelled => {
                drop(tree);
                let _ = child.start_kill();
                child.wait().await
            }
        }
        .map_err(|_| "cannot wait for Bun plugin")?;
        Ok((status, temp))
    });
    Ok((
        Worker {
            cancel: Some(cancel),
            done,
        },
        stdin,
        stdout,
    ))
}

pub(super) struct Spawned {
    pub child: tokio::process::Child,
    pub tree: ProcessTree,
    // Retain the lease through child exit, close it before TempDir cleanup.
    _lease: Option<fs::File>,
    pub temp: tempfile::TempDir,
}

pub(super) enum Execution<'a> {
    Once(&'a super::Runtime),
    Supervised(&'a super::Runtime),
}

pub(super) fn spawn_process(
    bun: PathBuf,
    approval: &Approval,
    program: &str,
    input: Option<&str>,
    stream: bool,
    profile: Option<&std::path::Path>,
    execution: Option<Execution<'_>>,
) -> Result<Spawned> {
    let supervised = matches!(execution, Some(Execution::Supervised(_)));
    let (temp, lease) = if supervised {
        let (temp, lease) = super::snapshots::create()?;
        (temp, Some(lease))
    } else {
        (tempfile::tempdir().map_err(|_| IO)?, None)
    };
    let root = temp.path().canonicalize().map_err(|_| IO)?;
    let package = root.join("package");
    approval.check(Some(&package))?;
    let script = root.join("worker.mjs");
    let output = root.join("result.json");
    fs::write(&script, program).map_err(|_| IO)?;
    let mut command = Command::new(bun);
    command.env_clear();
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    // Keep the reviewed spelling for hashing, but omit ./ in the runtime path.
    let entry: std::path::PathBuf = approval
        .entry
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if supervised {
        #[cfg(unix)]
        // SAFETY: after fork only async-signal-safe dup2 calls are made.
        // Preserve the piped stdout as fd 3 and redirect fd 1 to null stderr
        // before Bun or any native dependency can write to it.
        unsafe {
            command.pre_exec(|| {
                if libc::dup2(1, 3) < 0 || libc::dup2(2, 1) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    if let Some(Execution::Supervised(runtime) | Execution::Once(runtime)) = execution {
        runtime.validate()?;
        for key in &runtime.env_allow {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        if runtime.inherit_path
            && let Some(path) = std::env::var_os("PATH")
        {
            command.env("PATH", path);
        }
    }
    let home = profile.unwrap_or(&root);
    command
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", &root)
        .env("TEMP", &root)
        .env("TMP", &root)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .current_dir(&root)
        .args(["run", "--no-install", "--no-env-file"]);
    if supervised {
        command.arg("--no-orphans");
    }
    command.arg(script).arg(package.join(entry));
    if let Some(input) = input {
        let path = root.join("request.json");
        fs::write(&path, input).map_err(|_| IO)?;
        command.arg(path);
    } else {
        fs::write(root.join("provider.mjs"), include_str!("provider.mjs")).map_err(|_| IO)?;
    }
    let mut child = command
        .arg(&output)
        .stdin(Stdio::piped())
        .stdout(if stream {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| NO_BUN)?;
    let tree = match ProcessTree::after_spawn(&child) {
        Ok(tree) => tree,
        Err(err) => {
            let _ = child.start_kill();
            return Err(err);
        }
    };
    Ok(Spawned {
        child,
        tree,
        _lease: lease,
        temp,
    })
}

pub(super) async fn invoke_script(
    approval: &Approval,
    program: &str,
    input: &str,
    timeout: u64,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let (mut worker, _, _) = spawn_script(approval, program, Some(input), false).await?;
    finish(&mut worker, deadline).await
}

pub(super) async fn start(
    approval: &Approval,
    runtime: Option<&super::Runtime>,
    request: Value,
    deadline: Instant,
) -> Result<Worker> {
    let profile = super::oauth::profile(&request)?;
    let (mut worker, mut stdin, _) = spawn_script_with_bun(
        bun().await?,
        approval,
        include_str!("worker.mjs"),
        None,
        false,
        profile.as_deref(),
        runtime,
    )?;
    send(&mut worker, &mut stdin, request, deadline).await?;
    Ok(worker)
}

pub(super) async fn send(
    worker: &mut Worker,
    stdin: &mut ChildStdin,
    request: Value,
    deadline: Instant,
) -> Result<()> {
    match timeout_at(deadline, stdin.write_all(request.to_string().as_bytes())).await {
        Ok(Ok(())) => Ok(()),
        result => {
            worker.stop().await;
            Err(if result.is_err() {
                "Bun plugin timed out"
            } else {
                IO
            })
        }
    }
}

pub(super) async fn finish(worker: &mut Worker, deadline: Instant) -> Result<Value> {
    let (status, temp) = match timeout_at(deadline, worker.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            // Reap before the next request or a timeout reply.
            worker.stop().await;
            return Err("Bun plugin timed out");
        }
    };
    if !status.success() {
        return Err("Bun plugin failed, check entry, hooks, dependencies and arguments");
    }
    super::super::metadata(&temp.path().join("result.json"))
        .ok()
        .flatten()
        .ok_or("Bun exited without a valid plugin result")
}

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn resolve_bun_with(path: Option<&OsStr>, cfg: Option<&FallbackConfig>) -> Result<PathBuf> {
        let path = path.ok_or(NO_BUN)?;
        if let Some(found) = super::super::bun::path_candidates(path)
            .flatten()
            .find(|f| is_executable_file(f))
        {
            return Ok(found);
        }
        if !has_macos_system_path(path) {
            return Err(NO_BUN);
        }
        let mut issue = NO_BUN;
        for result in verified_locations(cfg.ok_or(NO_BUN)?) {
            match result {
                Ok(path) => return Ok(path),
                Err(_) => issue = UNSAFE_BUN,
            }
        }
        Err(issue)
    }

    fn write_exec(path: &Path, mode: u32) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn test_euid() -> u32 {
        // SAFETY: POSIX geteuid has no preconditions.
        unsafe { libc::geteuid() }
    }

    fn fallback_in(root: &Path) -> FallbackConfig {
        FallbackConfig {
            euid: test_euid(),
            user_home: Some(root.join("home")),
            homebrew_prefixes: vec![root.join("opt/homebrew"), root.join("usr/local")],
            root_stop: root.to_path_buf(),
        }
    }

    #[tokio::test]
    async fn process_tree_releases_descendant_pipe_on_exit_and_cancel() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for cancel in [false, true] {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", "sleep 30 & echo R; read line"])
                .process_group(0)
                .kill_on_drop(true)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            let mut child = command.spawn().unwrap();
            let tree = ProcessTree::after_spawn(&child).unwrap();
            let mut pipe = child.stdout.take().unwrap();
            let mut input = child.stdin.take().unwrap();
            let mut marker = [0; 2];
            pipe.read_exact(&mut marker).await.unwrap();
            if cancel {
                drop(tree);
                child.wait().await.unwrap();
            } else {
                input.write_all(b"end\n").await.unwrap();
                child.wait().await.unwrap();
                drop(tree);
            }
            // EOF proves no descendant retained the pipe, even before init
            // has reaped its zombie. PID probing is racy in containers.
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(3), pipe.read(&mut marker))
                    .await
                    .unwrap()
                    .unwrap(),
                0
            );
        }
    }

    #[test]
    fn path_takes_priority_over_fallback_and_ignores_relative_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let path_bin = root.join("path-bin");
        let path_bun = path_bin.join("bun");
        let home_bun = root.join("home/.bun/bin/bun");
        write_exec(&path_bun, 0o755);
        write_exec(&home_bun, 0o755);

        let cfg = fallback_in(&root);
        let path_first =
            std::env::join_paths([path_bin.as_path(), Path::new("/usr/bin"), Path::new("/bin")])
                .unwrap();
        assert_eq!(
            resolve_bun_with(Some(path_first.as_os_str()), None),
            Ok(path_bun.clone())
        );

        let path_last =
            std::env::join_paths([Path::new("/usr/bin"), Path::new("/bin"), path_bin.as_path()])
                .unwrap();
        assert_eq!(
            resolve_bun_with(Some(path_last.as_os_str()), Some(&cfg)),
            Ok(path_bun)
        );

        // Non-executable file and directory named "bun" on PATH are skipped.
        let bad_dir = root.join("bad-dir");
        fs::create_dir_all(bad_dir.join("bun")).unwrap();
        let non_exec = root.join("non-exec");
        write_exec(&non_exec.join("bun"), 0o644);
        let rel_and_bad = std::env::join_paths([
            Path::new("."),
            Path::new("./bin"),
            bad_dir.as_path(),
            non_exec.as_path(),
            Path::new("/usr/bin"),
            Path::new("/bin"),
        ])
        .unwrap();
        assert_eq!(
            resolve_bun_with(Some(rel_and_bad.as_os_str()), Some(&cfg)),
            Ok(home_bun)
        );
    }

    #[test]
    fn missing_empty_or_isolated_path_never_triggers_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        write_exec(&root.join("home/.bun/bin/bun"), 0o755);
        write_exec(&root.join("opt/homebrew/bin/bun"), 0o755);
        let cfg = fallback_in(&root);

        assert_eq!(resolve_bun_with(None, Some(&cfg)), Err(NO_BUN));
        assert_eq!(
            resolve_bun_with(Some(OsStr::new("")), Some(&cfg)),
            Err(NO_BUN)
        );
        let isolated = root.join("isolated");
        fs::create_dir_all(&isolated).unwrap();
        assert_eq!(
            resolve_bun_with(Some(isolated.as_os_str()), Some(&cfg)),
            Err(NO_BUN)
        );
        assert_eq!(
            resolve_bun_with(Some(OsStr::new("/usr/bin")), Some(&cfg)),
            Err(NO_BUN)
        );
        assert_eq!(
            resolve_bun_with(Some(OsStr::new("/bin")), Some(&cfg)),
            Err(NO_BUN)
        );
    }

    #[test]
    fn macos_fallback_order_and_homebrew_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let gui_path = OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin");
        let cfg = fallback_in(&root);

        // Nothing installed yet.
        assert_eq!(resolve_bun_with(Some(gui_path), Some(&cfg)), Err(NO_BUN));
        assert_eq!(bun_issue_for(Err(NO_BUN)), Some(NO_BUN_HINT));

        // Intel Homebrew (/usr/local/bin/bun -> ../Cellar/bun/1.5.0/bin/bun).
        let intel_real = root.join("usr/local/Cellar/bun/1.5.0/bin/bun");
        write_exec(&intel_real, 0o755);
        fs::create_dir_all(root.join("usr/local/bin")).unwrap();
        symlink(
            "../Cellar/bun/1.5.0/bin/bun",
            root.join("usr/local/bin/bun"),
        )
        .unwrap();
        assert_eq!(
            resolve_bun_with(Some(gui_path), Some(&cfg)),
            Ok(intel_real.clone())
        );

        // Apple Silicon Homebrew (multi-hop symlink + 0775 admin-group dir) beats /usr/local.
        let arm_real = root.join("opt/homebrew/Cellar/bun/1.5.0/bin/bun");
        write_exec(&arm_real, 0o755);
        fs::create_dir_all(root.join("opt/homebrew/opt")).unwrap();
        symlink("../Cellar/bun/1.5.0", root.join("opt/homebrew/opt/bun")).unwrap();
        fs::create_dir_all(root.join("opt/homebrew/bin")).unwrap();
        fs::set_permissions(
            root.join("opt/homebrew/bin"),
            fs::Permissions::from_mode(0o775),
        )
        .unwrap();
        symlink("../opt/bun/bin/bun", root.join("opt/homebrew/bin/bun")).unwrap();
        assert_eq!(
            resolve_bun_with(Some(gui_path), Some(&cfg)),
            Ok(arm_real.clone())
        );

        // Absolute symlink staying inside prefix is also accepted.
        fs::remove_file(root.join("opt/homebrew/bin/bun")).unwrap();
        symlink(&arm_real, root.join("opt/homebrew/bin/bun")).unwrap();
        assert_eq!(resolve_bun_with(Some(gui_path), Some(&cfg)), Ok(arm_real));

        // User ~/.bun/bin/bun takes priority over Homebrew.
        let user_bun = root.join("home/.bun/bin/bun");
        write_exec(&user_bun, 0o755);
        assert_eq!(resolve_bun_with(Some(gui_path), Some(&cfg)), Ok(user_bun));
    }

    #[test]
    fn macos_fallback_rejects_unsafe_candidates_and_gives_recovery_hint() {
        let gui_path = OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin");

        // 1. World-writable binary.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("home/.bun/bin/bun"), 0o777);
            let res = resolve_bun_with(Some(gui_path), Some(&fallback_in(&root)));
            assert_eq!(res, Err(UNSAFE_BUN));
            assert_eq!(bun_issue_for(res), Some(UNSAFE_BUN_HINT));
        }

        // 2. World-writable parent directory.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("home/.bun/bin/bun"), 0o755);
            fs::set_permissions(
                root.join("home/.bun/bin"),
                fs::Permissions::from_mode(0o777),
            )
            .unwrap();
            let res = resolve_bun_with(Some(gui_path), Some(&fallback_in(&root)));
            assert_eq!(res, Err(UNSAFE_BUN));
        }

        // 3. Non-executable file.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("home/.bun/bin/bun"), 0o644);
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 4. Directory named bun.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home/.bun/bin/bun")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 5. Dangling symlink.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home/.bun/bin")).unwrap();
            symlink("missing-bun", root.join("home/.bun/bin/bun")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 6. Symlink escaping prefix (relative and absolute).
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let outside = root.join("outside/bun");
            write_exec(&outside, 0o755);
            fs::create_dir_all(root.join("home/.bun/bin")).unwrap();
            symlink("../../../outside/bun", root.join("home/.bun/bin/bun")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
            fs::remove_file(root.join("home/.bun/bin/bun")).unwrap();
            symlink(&outside, root.join("home/.bun/bin/bun")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 7. Symlink loop.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            fs::create_dir_all(root.join("home/.bun/bin")).unwrap();
            symlink("bun2", root.join("home/.bun/bin/bun")).unwrap();
            symlink("bun", root.join("home/.bun/bin/bun2")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 8. Symlink at intermediate .bun or homebrew/bin directory.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("outside/bin/bun"), 0o755);
            fs::create_dir_all(root.join("home")).unwrap();
            symlink(root.join("outside"), root.join("home/.bun")).unwrap();
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Err(UNSAFE_BUN)
            );
        }

        // 9. Wrong owner UID (simulated by passing a distinct non-root euid).
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("home/.bun/bin/bun"), 0o755);
            write_exec(&root.join("opt/homebrew/bin/bun"), 0o755);
            let mut cfg = fallback_in(&root);
            cfg.euid = cfg.euid.wrapping_add(1).max(1);
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&cfg)),
                Err(UNSAFE_BUN)
            );
        }

        // 10. Unsafe ~/.bun/bin/bun is skipped in favor of verified Homebrew.
        {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            write_exec(&root.join("home/.bun/bin/bun"), 0o777);
            let arm_bun = root.join("opt/homebrew/bin/bun");
            write_exec(&arm_bun, 0o755);
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&fallback_in(&root))),
                Ok(arm_bun)
            );
        }

        // 11. World-writable ancestor rejected when root_stop is "/".
        {
            let tmp = tempfile::tempdir().unwrap();
            let shared = tmp.path().canonicalize().unwrap().join("shared");
            fs::create_dir(&shared).unwrap();
            fs::set_permissions(&shared, fs::Permissions::from_mode(0o777)).unwrap();
            let root = shared.join("user");
            write_exec(&root.join("home/.bun/bin/bun"), 0o755);
            let mut cfg = fallback_in(&root);
            cfg.root_stop = PathBuf::from("/");
            assert_eq!(
                resolve_bun_with(Some(gui_path), Some(&cfg)),
                Err(UNSAFE_BUN)
            );
        }

        // 12. Setuid and setgid bits are refused.
        assert!(valid_executable_mode(0o755));
        assert!(valid_executable_mode(0o555));
        assert!(!valid_executable_mode(0o644));
        assert!(!valid_executable_mode(0o777));
        assert!(!valid_executable_mode(0o4755));
        assert!(!valid_executable_mode(0o2755));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_system_user_home_matches_passwd_entry() {
        let euid = test_euid();
        let home = system_user_home(euid).expect("passwd home for current user");
        assert!(is_normalized_absolute(&home));
        let meta = fs::symlink_metadata(&home).unwrap();
        assert!(meta.is_dir());
        assert_eq!(meta.uid(), euid);
    }

    #[tokio::test]
    async fn fallback_resolved_bun_executes_real_plugin_without_disclosing_home() {
        let Some(real_bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let gui_path = OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin");

        // Place a real Bun binary inside a fake Homebrew Cellar and symlink it.
        let cellar_bun = root.join("opt/homebrew/Cellar/bun/1.5.0/bin/bun");
        fs::create_dir_all(cellar_bun.parent().unwrap()).unwrap();
        fs::copy(Path::new(&real_bun), &cellar_bun).unwrap();
        fs::set_permissions(&cellar_bun, fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir_all(root.join("opt/homebrew/bin")).unwrap();
        symlink(
            "../Cellar/bun/1.5.0/bin/bun",
            root.join("opt/homebrew/bin/bun"),
        )
        .unwrap();

        let cfg = fallback_in(&root);
        let resolved = resolve_bun_with(Some(gui_path), Some(&cfg)).unwrap();
        assert_eq!(resolved, cellar_bun);

        let plugin_file = root.join("tool.mjs");
        let fake_home = root.join("home");
        fs::create_dir_all(&fake_home).unwrap();
        let body = format!(
            r#"
            export default {{
              server: async () => ({{
                tool: {{
                  check: {{
                    args: {{ type: "object", properties: {{}} }},
                    execute() {{
                      return {{
                        home_is_cwd: process.env.HOME === process.cwd(),
                        home_not_fake: process.env.HOME !== {fake},
                        has_path: Boolean(process.env.PATH),
                      }}
                    }}
                  }}
                }}
              }})
            }}
            "#,
            fake = json!(fake_home),
        );
        fs::write(&plugin_file, body).unwrap();
        let approval = super::super::source::inspect(&plugin_file, None).unwrap();

        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut worker, mut stdin, _) = spawn_script_with_bun(
            resolved,
            &approval,
            include_str!("worker.mjs"),
            None,
            false,
            None,
            None,
        )
        .unwrap();
        let request = json!({
            "name": "local",
            "timeout": 10,
            "call": {"name": "local_check", "arguments": {}}
        });
        send(&mut worker, &mut stdin, request, deadline)
            .await
            .unwrap();
        drop(stdin);
        let reply = finish(&mut worker, deadline).await.unwrap();
        let text = reply["content"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["home_is_cwd"], true);
        assert_eq!(payload["home_not_fake"], true);
        assert_eq!(payload["has_path"], false);

        // Also verify ~/.bun/bin/bun fallback takes priority over Homebrew and executes cleanly.
        let user_bun = fake_home.join(".bun/bin/bun");
        fs::create_dir_all(user_bun.parent().unwrap()).unwrap();
        fs::copy(Path::new(&real_bun), &user_bun).unwrap();
        fs::set_permissions(&user_bun, fs::Permissions::from_mode(0o755)).unwrap();
        let resolved_user = resolve_bun_with(Some(gui_path), Some(&cfg)).unwrap();
        assert_eq!(resolved_user, user_bun);

        let deadline = Instant::now() + Duration::from_secs(10);
        let (mut worker, mut stdin, _) = spawn_script_with_bun(
            resolved_user,
            &approval,
            include_str!("worker.mjs"),
            None,
            false,
            None,
            None,
        )
        .unwrap();
        let request = json!({
            "name": "local",
            "timeout": 10,
            "call": {"name": "local_check", "arguments": {}}
        });
        send(&mut worker, &mut stdin, request, deadline)
            .await
            .unwrap();
        drop(stdin);
        let reply = finish(&mut worker, deadline).await.unwrap();
        let text = reply["content"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        assert_eq!(payload["home_is_cwd"], true);
        assert_eq!(payload["home_not_fake"], true);
        assert_eq!(payload["has_path"], false);
    }
}
