//! The child watches its own lease. Never signal an OS process by a saved PID.
use crate::{Command, clients, setup};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv6Addr, SocketAddr},
    path::{Component, Path, PathBuf},
    process::{Child, Command as Process, ExitStatus, Stdio},
    time::Duration,
};

fn extract_startup_error(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('{'))
        .filter(|line| !line.eq_ignore_ascii_case("For more information, try '--help'."))
        .collect();
    if lines.is_empty() {
        return None;
    }
    if let Some(pos) = lines.iter().rposition(|line| line.starts_with("error:")) {
        let mut parts = vec![lines[pos]];
        for next in &lines[pos + 1..] {
            if next.starts_with("Usage:") {
                break;
            }
            parts.push(next);
            if parts.len() >= 3 {
                break;
            }
        }
        return Some(parts.join(" "));
    }
    lines.last().map(|line| {
        line.strip_prefix("magpie-rust: ")
            .unwrap_or(line)
            .to_owned()
    })
}

fn read_startup_error(log_path: &std::path::Path, start_offset: u64) -> Option<String> {
    let mut file = fs::File::open(log_path).ok()?;
    file.seek(SeekFrom::Start(start_offset)).ok()?;
    let mut buf = Vec::new();
    file.take(16 * 1024).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    extract_startup_error(&text)
}

const LEASE: &str = "MAGPIE_RUST_BACKGROUND_LEASE";
const MAX_TRANSIENT_LEASE_READ_ERRORS: u8 = 4;
const RESERVED_LEASE_EXTENSIONS: &[&str] = &["pid", "running", "listen", "version", "lock", "log"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct LeasePaths {
    pid: PathBuf,
    running: PathBuf,
    listen: PathBuf,
    version: PathBuf,
    lock: PathBuf,
    log: PathBuf,
}

struct StartingGateway<'a> {
    child: Child,
    lease: &'a LeasePaths,
    ready: bool,
}

impl Drop for StartingGateway<'_> {
    fn drop(&mut self) {
        if self.ready {
            return;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        for path in [&self.lease.pid, &self.lease.listen, &self.lease.version] {
            let _ = fs::remove_file(path);
        }
    }
}

fn reject_relative_or_traversal(path: &Path, label: &str) -> io::Result<()> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} must be an absolute path"),
        ));
    }
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{label} must not contain relative path components"),
        ));
    }
    Ok(())
}

fn reject_symlink_or_non_file(path: &Path, label: &str) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing symlink for {label}: {}", path.display()),
        )),
        Ok(meta) if !meta.is_file() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing non-file for {label}: {}", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    dev: u64,
    ino: u64,
    nlink: u64,
}

#[cfg(windows)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume_serial: u32,
    index_high: u32,
    index_low: u32,
    nlink: u32,
}

impl FileIdentity {
    fn same_file(self, other: Self) -> bool {
        #[cfg(unix)]
        {
            self.dev == other.dev && self.ino == other.ino
        }
        #[cfg(windows)]
        {
            self.volume_serial == other.volume_serial
                && self.index_high == other.index_high
                && self.index_low == other.index_low
        }
    }

    fn is_hardlinked(self) -> bool {
        self.nlink > 1
    }
}

#[cfg(unix)]
fn file_identity_from_meta(meta: &fs::Metadata) -> FileIdentity {
    use std::os::unix::fs::MetadataExt;
    FileIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
        nlink: meta.nlink(),
    }
}

#[cfg(windows)]
fn file_identity_from_file(file: &fs::File) -> io::Result<FileIdentity> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `file` owns a valid Windows file handle for the duration of this call.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(FileIdentity {
        volume_serial: info.dwVolumeSerialNumber,
        index_high: info.nFileIndexHigh,
        index_low: info.nFileIndexLow,
        nlink: info.nNumberOfLinks,
    })
}

fn file_identity_of_path(path: &Path) -> io::Result<Option<FileIdentity>> {
    #[cfg(unix)]
    {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Ok(Some(file_identity_from_meta(&meta))),
            Ok(_) => Ok(None),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }
    #[cfg(windows)]
    {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Ok(None),
            Ok(_) => {
                let file = fs::File::open(path)?;
                Ok(Some(file_identity_from_file(&file)?))
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err),
        }
    }
}

fn file_identity_of_open_file(file: &fs::File) -> io::Result<FileIdentity> {
    #[cfg(unix)]
    {
        Ok(file_identity_from_meta(&file.metadata()?))
    }
    #[cfg(windows)]
    {
        file_identity_from_file(file)
    }
}

fn reject_hardlink_or_protected_identity(
    path: &Path,
    protected_ids: &[(PathBuf, FileIdentity)],
    label: &str,
) -> io::Result<()> {
    let Some(id) = file_identity_of_path(path)? else {
        return Ok(());
    };
    if id.is_hardlinked() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing hardlinked {label}: {}", path.display()),
        ));
    }
    for (prot_path, prot_id) in protected_ids {
        if id.same_file(*prot_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{label} path {} shares file identity with protected file {}",
                    path.display(),
                    prot_path.display()
                ),
            ));
        }
    }
    Ok(())
}

fn verify_opened_file_identity(
    file: &fs::File,
    path: &Path,
    protected_ids: &[(PathBuf, FileIdentity)],
    label: &str,
) -> io::Result<()> {
    let id = file_identity_of_open_file(file)?;
    if id.is_hardlinked() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing hardlinked {label}: {}", path.display()),
        ));
    }
    for (prot_path, prot_id) in protected_ids {
        if id.same_file(*prot_id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{label} path {} shares file identity with protected file {}",
                    path.display(),
                    prot_path.display()
                ),
            ));
        }
    }
    Ok(())
}

fn collect_protected_paths(config_path: &Path, parent: &Path) -> Vec<PathBuf> {
    let mut protected = vec![
        config_path.to_path_buf(),
        parent.join("magpie.json"),
        parent.join("usage.jsonl"),
        parent.join("usage-state.json"),
        parent.join("usage-reset.epoch"),
        parent.join("usage.lock"),
    ];
    if let Some(reg_path) = crate::registry::registry_path() {
        protected.push(reg_path);
    }
    protected
}

fn collect_protected_identities(protected: &[PathBuf]) -> Vec<(PathBuf, FileIdentity)> {
    let mut ids = Vec::new();
    for p in protected {
        if let Ok(Some(id)) = file_identity_of_path(p) {
            ids.push((p.clone(), id));
        }
    }
    ids
}

fn reject_symlink_dir(dir: &Path, label: &str) -> io::Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(meta) if meta.file_type().is_symlink() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing symlink directory for {label}: {}", dir.display()),
        )),
        Ok(meta) if !meta.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing non-directory for {label}: {}", dir.display()),
        )),
        Ok(_) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn normalized_path_components(path: &Path) -> Vec<String> {
    path.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy();
            #[cfg(windows)]
            {
                let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
                stripped.to_ascii_lowercase()
            }
            #[cfg(not(windows))]
            {
                s.into_owned()
            }
        })
        .collect()
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    normalized_path_components(a) == normalized_path_components(b)
}

fn derive_lease_paths_from_config(config_path: &Path) -> io::Result<LeasePaths> {
    reject_relative_or_traversal(config_path, "config path")?;
    let parent = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "config path must have a parent directory",
            )
        })?;
    if config_path.file_stem().filter(|s| !s.is_empty()).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "config path must have a file name",
        ));
    }
    if let Some(ext) = config_path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if RESERVED_LEASE_EXTENSIONS.contains(&lower.as_str()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "config path {} cannot use reserved lease extension '.{lower}'",
                    config_path.display()
                ),
            ));
        }
    }
    reject_symlink_dir(parent, "lease directory")?;

    let paths = LeasePaths {
        pid: config_path.with_extension("pid"),
        running: config_path.with_extension("running"),
        listen: config_path.with_extension("listen"),
        version: config_path.with_extension("version"),
        lock: config_path.with_extension("lock"),
        log: config_path.with_extension("log"),
    };

    let protected = collect_protected_paths(config_path, parent);
    let protected_ids = collect_protected_identities(&protected);
    let config_canon = fs::canonicalize(config_path).ok();

    for (label, candidate) in [
        ("pid lease", &paths.pid),
        ("running lock", &paths.running),
        ("listen lease", &paths.listen),
        ("version lease", &paths.version),
        ("background lock", &paths.lock),
        ("background log", &paths.log),
    ] {
        reject_relative_or_traversal(candidate, label)?;
        if protected.iter().any(|p| paths_equal(candidate, p)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{label} path {} collides with protected config/data path",
                    candidate.display()
                ),
            ));
        }
        reject_symlink_or_non_file(candidate, label)?;
        reject_hardlink_or_protected_identity(candidate, &protected_ids, label)?;
        if let (Some(cfg_c), Ok(cand_c)) = (&config_canon, fs::canonicalize(candidate))
            && paths_equal(&cand_c, cfg_c)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{label} path {} resolves to config file {}",
                    candidate.display(),
                    config_path.display()
                ),
            ));
        }
    }

    Ok(paths)
}

fn resolve_lease_paths() -> io::Result<LeasePaths> {
    let config_path = setup::config_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing config path"))?;
    derive_lease_paths_from_config(&config_path)
}

fn resolve_active_lease_from(
    raw_env: Option<&OsStr>,
    config_path: Option<&Path>,
) -> io::Result<Option<LeasePaths>> {
    let Some(raw) = raw_env else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{LEASE} must not be empty"),
        ));
    }
    let raw_path = Path::new(raw);
    reject_relative_or_traversal(raw_path, LEASE)?;
    reject_symlink_or_non_file(raw_path, LEASE)?;
    if let Some(parent) = raw_path.parent() {
        reject_symlink_dir(parent, LEASE)?;
    }

    let config_path = config_path.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{LEASE} requires an active config path"),
        )
    })?;
    let expected = derive_lease_paths_from_config(config_path)?;
    if !paths_equal(raw_path, &expected.pid) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid {LEASE}: path {} does not match derived PID lease {}",
                raw_path.display(),
                expected.pid.display()
            ),
        ));
    }
    Ok(Some(expected))
}

fn resolve_active_lease() -> io::Result<Option<LeasePaths>> {
    let raw = env::var_os(LEASE);
    let cfg = raw.as_ref().and_then(|_| setup::config_path());
    resolve_active_lease_from(raw.as_deref(), cfg.as_deref())
}

/// Validates `MAGPIE_RUST_BACKGROUND_LEASE` before `serve` performs any side effects
/// (creating locks, binding sockets, opening ledgers, or writing lease files).
pub fn validate_lease_env() -> io::Result<()> {
    let _ = resolve_active_lease()?;
    Ok(())
}

fn io_err_with_path(op: &str, path: &Path, err: io::Error) -> io::Error {
    let clean = crate::paths::strip_temp_path(&err);
    if let Some(msg) = crate::paths::storage_full_message(&clean, Some(path)) {
        return io::Error::new(io::ErrorKind::StorageFull, msg);
    }
    let msg = clean.to_string();
    let path_str = path.display().to_string();
    let hint = crate::paths::permission_hint(&clean);
    if msg.contains(&path_str) {
        io::Error::new(clean.kind(), format!("{msg}{hint}"))
    } else {
        io::Error::new(clean.kind(), format!("{op} {path_str}: {clean}{hint}"))
    }
}

pub(crate) fn managed_runtime_paths_for_config(config_path: &Path) -> Option<[PathBuf; 3]> {
    let lease = derive_lease_paths_from_config(config_path).ok()?;
    Some([lease.lock, lease.log, lease.running])
}

fn open_lock(path: &std::path::Path) -> io::Result<fs::File> {
    reject_relative_or_traversal(path, "lock file")?;
    if let Some(parent) = path.parent() {
        reject_symlink_dir(parent, "lock directory")?;
    }
    reject_symlink_or_non_file(path, "lock file")?;
    reject_hardlink_or_protected_identity(path, &[], "lock file")?;
    let file = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| io_err_with_path("cannot write", path, e))?;
    verify_opened_file_identity(&file, path, &[], "lock file")?;
    Ok(file)
}

fn lock_background(lease: &LeasePaths) -> io::Result<fs::File> {
    let dir = lease.pid.parent().unwrap();
    fs::create_dir_all(dir).map_err(|e| io_err_with_path("cannot create directory", dir, e))?;
    let lock = open_lock(&lease.lock)?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .map_err(|e| io_err_with_path("cannot lock", &lease.lock, e))?;
    Ok(lock)
}

fn open_log_file(log_path: &Path, config_path: &Path) -> io::Result<fs::File> {
    reject_relative_or_traversal(log_path, "background log")?;
    let parent = log_path.parent().unwrap_or(Path::new("."));
    reject_symlink_dir(parent, "background log directory")?;
    let protected = collect_protected_paths(config_path, parent);
    let protected_ids = collect_protected_identities(&protected);
    reject_symlink_or_non_file(log_path, "background log")?;
    reject_hardlink_or_protected_identity(log_path, &protected_ids, "background log")?;
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|e| io_err_with_path("cannot write", log_path, e))?;
    verify_opened_file_identity(&file, log_path, &protected_ids, "background log")?;
    Ok(file)
}

/// Atomically writes an ephemeral runtime lease file (`.pid`, `.listen`, `.version`)
/// without stalling on `sync_all()` — OS `.running` flock already validates liveness
/// across crashes. Retries transient Windows sharing errors on replace.
fn write_lease_file(path: &Path, data: &[u8]) -> io::Result<()> {
    reject_relative_or_traversal(path, "lease file")?;
    let dir = path.parent().unwrap_or(Path::new("."));
    reject_symlink_dir(dir, "lease directory")?;
    reject_symlink_or_non_file(path, "lease file")?;
    reject_hardlink_or_protected_identity(path, &[], "lease file")?;
    fs::create_dir_all(dir).map_err(|e| io_err_with_path("cannot create directory", dir, e))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| io_err_with_path("cannot write", path, e))?;
    tmp.write_all(data)
        .map_err(|e| io_err_with_path("cannot write", path, e))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tmp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        let mut tmp = tmp;
        let mut attempt = 0usize;
        loop {
            match tmp.persist(path) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    let err = crate::paths::strip_temp_path(&e.error);
                    let transient = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32));
                    let readonly = fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
                    if attempt < 15 && transient && !readonly {
                        tmp = e.file;
                        let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                        std::thread::sleep(Duration::from_millis(delay_ms));
                        attempt += 1;
                        continue;
                    }
                    return Err(io_err_with_path("cannot write", path, err));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        tmp.persist(path)
            .map(|_| ())
            .map_err(|e| io_err_with_path("cannot write", path, e.error))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ShutdownResult {
    pid: u32,
    ok: bool,
    status: String,
    pending_events: usize,
    state_dirty: bool,
    dropped_events: usize,
}

const MAX_SHUTDOWN_RESULT_BYTES: u64 = 4096;

/// Records this managed instance's final usage-ledger shutdown outcome directly
/// into its already-open, exclusively locked `.running` handle before releasing
/// the lock. Because the descriptor is already open and writable, this succeeds
/// even if `usage.jsonl` or the config directory became read-only during runtime.
pub fn record_shutdown_result(
    running_file: Option<&mut fs::File>,
    outcome: &crate::ledger::FlushOutcome,
) {
    let Some(file) = running_file else {
        return;
    };
    let record = ShutdownResult {
        pid: std::process::id(),
        ok: outcome.check_shutdown().is_ok(),
        status: outcome.status.as_str().to_owned(),
        pending_events: outcome.pending_events,
        state_dirty: outcome.state_dirty,
        dropped_events: outcome.dropped_events,
    };
    if let Ok(mut bytes) = serde_json::to_vec(&record) {
        bytes.push(b'\n');
        let _ = file.set_len(0);
        let _ = file.seek(SeekFrom::Start(0));
        if let Err(err) = file.write_all(&bytes) {
            crate::paths::write_stderr_line(format!(
                "warning: could not persist .running shutdown state: {}",
                crate::paths::display_io_error(&err, Path::new(".running"))
            ));
        }
        let _ = file.flush();
    }
}

fn evaluate_shutdown_result(file: &mut fs::File, expected_pid: u32) -> Result<(), String> {
    let mut raw = String::new();
    let read_res = file.seek(SeekFrom::Start(0)).and_then(|_| {
        Read::by_ref(file)
            .take(MAX_SHUTDOWN_RESULT_BYTES)
            .read_to_string(&mut raw)
    });
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    read_res.map_err(|e| format!("failed to read gateway shutdown outcome: {e}"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        // Older/pre-fix daemons and abruptly exited processes leave `.running` empty.
        return Ok(());
    }
    let record: ShutdownResult = serde_json::from_str(trimmed).map_err(|_| {
        format!(
            "gateway PID {expected_pid} stopped, but its final shutdown status record was unreadable"
        )
    })?;
    if record.pid != expected_pid || record.ok {
        return Ok(());
    }
    Err(format!(
        "gateway PID {expected_pid} stopped, but final usage ledger flush failed (status={}, pending_events={}, state_dirty={}, dropped_events={})",
        record.status, record.pending_events, record.state_dirty, record.dropped_events
    ))
}

fn open_existing_running_lock(path: &std::path::Path) -> io::Result<Option<fs::File>> {
    reject_relative_or_traversal(path, "lock file")?;
    if let Some(parent) = path.parent() {
        reject_symlink_dir(parent, "lock directory")?;
    }
    reject_symlink_or_non_file(path, "lock file")?;
    reject_hardlink_or_protected_identity(path, &[], "lock file")?;
    match fs::File::options().read(true).write(true).open(path) {
        Ok(file) => {
            verify_opened_file_identity(&file, path, &[], "lock file")?;
            Ok(Some(file))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_err_with_path("cannot write", path, err)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PreDownFlush {
    status: String,
    persisted: bool,
    pending_events: usize,
    state_dirty: bool,
    dropped_events: usize,
}

struct PreDownProbe {
    daemon_alive: bool,
    flush: Option<PreDownFlush>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct StaleCleanupReport {
    pub live_gateways_removed: usize,
    pub lease_files_removed: bool,
}

impl StaleCleanupReport {
    pub(crate) fn notice(&self) -> Option<String> {
        match (self.live_gateways_removed, self.lease_files_removed) {
            (0, false) => None,
            (1, false) => Some("Cleaned 1 stale live-gateway entry.".to_owned()),
            (n, false) => Some(format!("Cleaned {n} stale live-gateway entries.")),
            (0, true) => Some("Cleaned stale gateway lease files.".to_owned()),
            (1, true) => {
                Some("Cleaned 1 stale live-gateway entry and stale lease files.".to_owned())
            }
            (n, true) => Some(format!(
                "Cleaned {n} stale live-gateway entries and stale lease files."
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PidStatus {
    Dead,
    AliveMaybeMagpie,
    AliveOther,
}

fn parse_live_gateway_stem(stem: &str) -> Option<(u32, u16)> {
    let (pid_str, port_str) = stem.split_once('-')?;
    if pid_str.is_empty()
        || port_str.is_empty()
        || !pid_str.bytes().all(|b| b.is_ascii_digit())
        || !port_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let pid: u32 = pid_str.parse().ok()?;
    let port: u16 = port_str.parse().ok()?;
    if pid == 0 || port == 0 || format!("{pid}-{port}") != stem {
        return None;
    }
    Some((pid, port))
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn exe_name_looks_like_magpie(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    lower == "magpie-rust" || lower == "magpie-rust.exe"
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pidpath(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
}

#[cfg(target_os = "linux")]
fn classify_pid(pid: u32) -> PidStatus {
    if pid == 0 || pid > i32::MAX as u32 {
        return PidStatus::Dead;
    }
    // SAFETY: `pid` is in 1..=i32::MAX; signal 0 checks existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc != 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => PidStatus::Dead,
            Some(libc::EPERM) => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        };
    }
    if pid == std::process::id() {
        return PidStatus::AliveOther;
    }
    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    if let Ok(stat) = fs::read_to_string(proc_dir.join("stat"))
        && let Some((_, rest)) = stat.rsplit_once(')')
        && rest.trim_start().starts_with('Z')
    {
        return PidStatus::Dead;
    }
    let exe_link = fs::read_link(proc_dir.join("exe"));
    let exe_is_magpie = exe_link
        .as_ref()
        .ok()
        .is_some_and(|p| exe_name_looks_like_magpie(p));
    match fs::read(proc_dir.join("cmdline")) {
        Ok(cmdline) => {
            let args: Vec<&[u8]> = cmdline
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .collect();
            if args.is_empty() {
                return PidStatus::AliveOther;
            }
            let argv0_is_magpie = std::str::from_utf8(args[0])
                .ok()
                .is_some_and(|s| exe_name_looks_like_magpie(Path::new(s)));
            let has_serve = args.iter().skip(1).any(|a| *a == b"serve");
            if (exe_is_magpie || argv0_is_magpie) && has_serve {
                PidStatus::AliveMaybeMagpie
            } else {
                PidStatus::AliveOther
            }
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => PidStatus::Dead,
        Err(_) => match exe_link {
            Ok(_) if !exe_is_magpie => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        },
    }
}

#[cfg(target_os = "macos")]
fn classify_pid(pid: u32) -> PidStatus {
    if pid == 0 || pid > i32::MAX as u32 {
        return PidStatus::Dead;
    }
    // SAFETY: `pid` is in 1..=i32::MAX; signal 0 checks existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc != 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => PidStatus::Dead,
            Some(libc::EPERM) => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        };
    }
    if pid == std::process::id() {
        return PidStatus::AliveOther;
    }
    const PROC_PIDPATHINFO_MAXSIZE: usize = 4096;
    let mut buf = [0u8; PROC_PIDPATHINFO_MAXSIZE];
    // SAFETY: `buf` is a valid writable buffer of length `PROC_PIDPATHINFO_MAXSIZE`.
    let len = unsafe {
        proc_pidpath(
            pid as libc::c_int,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if len > 0 {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(OsStr::from_bytes(&buf[..len as usize]));
        if exe_name_looks_like_magpie(path) {
            PidStatus::AliveMaybeMagpie
        } else {
            PidStatus::AliveOther
        }
    } else {
        match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => PidStatus::Dead,
            Some(libc::EPERM) => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        }
    }
}

#[cfg(all(unix, not(target_os = "linux"), not(target_os = "macos")))]
fn classify_pid(pid: u32) -> PidStatus {
    if pid == 0 || pid > i32::MAX as u32 {
        return PidStatus::Dead;
    }
    // SAFETY: `pid` is in 1..=i32::MAX; signal 0 checks existence without delivering a signal.
    let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
    if rc != 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => PidStatus::Dead,
            Some(libc::EPERM) => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        };
    }
    if pid == std::process::id() {
        PidStatus::AliveOther
    } else {
        PidStatus::AliveMaybeMagpie
    }
}

#[cfg(windows)]
fn classify_pid(pid: u32) -> PidStatus {
    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, HANDLE, STILL_ACTIVE,
        },
        System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        },
    };
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a valid non-null process handle from `OpenProcess`.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    if pid == 0 {
        return PidStatus::Dead;
    }
    if pid == std::process::id() {
        return PidStatus::AliveOther;
    }
    // SAFETY: `OpenProcess` is called with query-only access for `pid`.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return match io::Error::last_os_error().raw_os_error().map(|c| c as u32) {
            Some(ERROR_INVALID_PARAMETER) => PidStatus::Dead,
            Some(ERROR_ACCESS_DENIED) => PidStatus::AliveOther,
            _ => PidStatus::AliveMaybeMagpie,
        };
    }
    let _guard = HandleGuard(handle);
    let mut exit_code: u32 = 0;
    // SAFETY: `handle` is valid and `exit_code` is writable.
    if unsafe { GetExitCodeProcess(handle, &mut exit_code) } != 0
        && exit_code != (STILL_ACTIVE as u32)
    {
        return PidStatus::Dead;
    }
    let mut buf = [0u16; 4096];
    let mut len = buf.len() as u32;
    // SAFETY: `handle` is valid and `buf` has space for `len` UTF-16 code units.
    if unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) } != 0 && len > 0
    {
        let exe = String::from_utf16_lossy(&buf[..len as usize]);
        if exe_name_looks_like_magpie(Path::new(&exe)) {
            PidStatus::AliveMaybeMagpie
        } else {
            PidStatus::AliveOther
        }
    } else {
        PidStatus::AliveMaybeMagpie
    }
}

fn is_stale_live_gateway_pid(stem_pid: u32, json_path: Option<&Path>) -> bool {
    if classify_pid(stem_pid) == PidStatus::AliveMaybeMagpie {
        return false;
    }
    if let Some(path) = json_path
        && reject_symlink_or_non_file(path, "live-gateway endpoint").is_ok()
        && let Ok(raw) = fs::read_to_string(path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && let Some(json_pid) = val
            .get("pid")
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok())
        && json_pid != stem_pid
        && classify_pid(json_pid) == PidStatus::AliveMaybeMagpie
    {
        return false;
    }
    true
}

/// Scans `<config_dir>/live-gateways/` and removes only stale `<pid>-<port>.{json,lock}`
/// entries whose `.lock` is NOT held by an OS flock AND whose PID no longer exists (or
/// was reused by a non-`magpie-rust` process). Live gateways and unrelated files are
/// never touched. Returns the number of stale entries removed.
pub(crate) fn cleanup_stale_live_gateways_in(config_dir: &Path) -> usize {
    let live_dir = config_dir.join("live-gateways");
    if !live_dir.exists() || reject_symlink_dir(&live_dir, "live-gateways directory").is_err() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(&live_dir) else {
        return 0;
    };
    let mut candidates: std::collections::BTreeMap<String, (u32, bool, bool)> =
        std::collections::BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(OsStr::to_str) else {
            continue;
        };
        if ext != "json" && ext != "lock" {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(OsStr::to_str) else {
            continue;
        };
        let Some((pid, _port)) = parse_live_gateway_stem(stem) else {
            continue;
        };
        if reject_symlink_or_non_file(&path, "live-gateway entry").is_err() {
            continue;
        }
        let slot = candidates
            .entry(stem.to_owned())
            .or_insert((pid, false, false));
        if ext == "json" {
            slot.1 = true;
        } else {
            slot.2 = true;
        }
    }

    let mut cleaned = 0usize;
    for (stem, (pid, has_json, has_lock)) in candidates {
        let json_path = live_dir.join(format!("{stem}.json"));
        let lock_path = live_dir.join(format!("{stem}.lock"));
        if has_lock {
            if reject_symlink_or_non_file(&lock_path, "live-gateway lock").is_err() {
                continue;
            }
            match fs::OpenOptions::new().write(true).open(&lock_path) {
                Ok(lock_file) => {
                    if fs2::FileExt::try_lock_exclusive(&lock_file).is_err() {
                        // Lock is actively held by a live gateway; never touch it.
                        continue;
                    }
                    if !is_stale_live_gateway_pid(pid, has_json.then_some(json_path.as_path())) {
                        drop(lock_file);
                        continue;
                    }
                    let mut removed_any = false;
                    if has_json
                        && reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_ok()
                        && fs::remove_file(&json_path).is_ok()
                    {
                        removed_any = true;
                    }
                    #[cfg(unix)]
                    {
                        if fs::remove_file(&lock_path).is_ok() {
                            removed_any = true;
                        }
                        drop(lock_file);
                    }
                    #[cfg(not(unix))]
                    {
                        drop(lock_file);
                        if fs::remove_file(&lock_path).is_ok() {
                            removed_any = true;
                        }
                    }
                    if removed_any {
                        cleaned += 1;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    if has_json
                        && is_stale_live_gateway_pid(pid, Some(json_path.as_path()))
                        && reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_ok()
                        && fs::remove_file(&json_path).is_ok()
                    {
                        cleaned += 1;
                    }
                }
                Err(_) => continue,
            }
        } else if has_json
            && is_stale_live_gateway_pid(pid, Some(json_path.as_path()))
            && reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_ok()
            && !lock_path.exists()
            && fs::remove_file(&json_path).is_ok()
        {
            cleaned += 1;
        }
    }
    cleaned
}

fn cleanup_stale_live_gateways_for_lease(lease: &LeasePaths) -> usize {
    let Some(dir) = lease.pid.parent() else {
        return 0;
    };
    cleanup_stale_live_gateways_in(dir)
}

/// Removes stale managed lease files (`.pid`, `.listen`, `.version`, unlocked `.running`)
/// when `.running` is not locked and the recorded PID is dead or no longer a `magpie-rust`
/// gateway. Caller must already hold the exclusive `lease.lock`.
fn cleanup_stale_managed_lease(lease: &LeasePaths) -> bool {
    if !lease.pid.exists() && !lease.listen.exists() && !lease.version.exists() {
        return false;
    }
    if is_running_lock_held(&lease.pid) {
        return false;
    }
    if let Ok(raw) = fs::read_to_string(&lease.pid)
        && let Ok(id) = raw.trim().parse::<u32>()
        && (has_any_locked_live_endpoint_for_pid(lease, id)
            || classify_pid(id) == PidStatus::AliveMaybeMagpie)
    {
        return false;
    }
    let mut removed_any = false;
    for candidate in [&lease.pid, &lease.listen, &lease.version] {
        if reject_symlink_or_non_file(candidate, "stale lease file").is_ok()
            && fs::remove_file(candidate).is_ok()
        {
            removed_any = true;
        }
    }
    if let Ok(Some(running_file)) = open_existing_running_lock(&lease.running)
        && fs2::FileExt::try_lock_exclusive(&running_file).is_ok()
    {
        #[cfg(unix)]
        {
            let _ = fs::remove_file(&lease.running);
            drop(running_file);
        }
        #[cfg(not(unix))]
        {
            drop(running_file);
            let _ = fs::remove_file(&lease.running);
        }
    }
    removed_any
}

/// Best-effort cleanup of stale `live-gateways/` entries and stale managed lease files
/// for `doctor` (which does not hold `lease.lock` across the entire command).
pub(crate) fn cleanup_stale_runtime_state() -> StaleCleanupReport {
    let Ok(lease) = resolve_lease_paths() else {
        return StaleCleanupReport::default();
    };
    let live_gateways_removed = cleanup_stale_live_gateways_for_lease(&lease);
    let lease_files_removed = lease.pid.parent().is_some_and(|dir| {
        dir.is_dir()
            && open_lock(&lease.lock).ok().is_some_and(|lock| {
                fs2::FileExt::try_lock_exclusive(&lock).is_ok()
                    && cleanup_stale_managed_lease(&lease)
            })
    });
    StaleCleanupReport {
        live_gateways_removed,
        lease_files_removed,
    }
}

fn find_locked_live_endpoints_for_pid(
    lease: &LeasePaths,
    expected_pid: u32,
) -> Vec<(SocketAddr, Option<String>)> {
    let mut found = Vec::new();
    let Some(dir) = lease.pid.parent() else {
        return found;
    };
    let live_dir = dir.join("live-gateways");
    if reject_symlink_dir(&live_dir, "live-gateways directory").is_err() {
        return found;
    }
    let Ok(entries) = fs::read_dir(&live_dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let json_path = entry.path();
        if json_path.extension().and_then(OsStr::to_str) != Some("json") {
            continue;
        }
        let lock_path = json_path.with_extension("lock");
        if reject_symlink_or_non_file(&lock_path, "live-gateway lock").is_err()
            || reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_err()
        {
            continue;
        }
        if !is_lock_file_held(&lock_path) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&json_path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if val.get("pid").and_then(Value::as_u64) != Some(u64::from(expected_pid)) {
            continue;
        }
        let Some(ep_addr) = val
            .get("address")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<SocketAddr>().ok())
        else {
            continue;
        };
        let expected_stem = format!("{expected_pid}-{}", ep_addr.port());
        if json_path.file_stem().and_then(OsStr::to_str) != Some(expected_stem.as_str()) {
            continue;
        }
        let token = val
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned);
        found.push((normalize_probe_addr(ep_addr), token));
    }
    found
}

fn has_any_locked_live_endpoint_for_pid(lease: &LeasePaths, expected_pid: u32) -> bool {
    !find_locked_live_endpoints_for_pid(lease, expected_pid).is_empty()
}

fn probe_managed_before_down(lease: &LeasePaths, expected_pid: u32) -> PreDownProbe {
    let mut targets = find_locked_live_endpoints_for_pid(lease, expected_pid);
    let mut daemon_alive = !targets.is_empty();
    if let Ok(raw_listen) = fs::read_to_string(&lease.listen)
        && let Ok(addr) = raw_listen.trim().parse::<SocketAddr>()
    {
        let probe = normalize_probe_addr(addr);
        if !targets.iter().any(|(a, _)| *a == probe) {
            targets.push((probe, None));
        }
    }
    let loopback_targets: Vec<_> = targets
        .into_iter()
        .filter(|(addr, _)| addr.ip().is_loopback())
        .collect();
    if loopback_targets.is_empty() {
        return PreDownProbe {
            daemon_alive,
            flush: None,
        };
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return PreDownProbe {
            daemon_alive,
            flush: None,
        };
    };
    let Ok(http) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(300))
        .timeout(Duration::from_millis(1500))
        .build()
    else {
        return PreDownProbe {
            daemon_alive,
            flush: None,
        };
    };
    let mut flush = None;
    rt.block_on(async {
        for (probe_addr, token) in loopback_targets {
            let mut req = http.get(format!("http://{probe_addr}/api/status?flush=true"));
            if let Some(tok) = token {
                req = req.header(crate::ledger::LOCAL_CONTROL_TOKEN_HEADER, tok);
            }
            let Ok(resp) = req.send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if data["pid"].as_u64() != Some(u64::from(expected_pid)) {
                continue;
            }
            daemon_alive = true;
            if let Some(f) = data.pointer("/usage_ledger/flush") {
                let status = f
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_owned();
                let persisted = f.get("persisted").and_then(Value::as_bool).unwrap_or(false);
                let pending_events =
                    f.get("pending_events").and_then(Value::as_u64).unwrap_or(0) as usize;
                let state_dirty = f
                    .get("state_dirty")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let dropped_events =
                    f.get("dropped_events").and_then(Value::as_u64).unwrap_or(0) as usize;
                flush = Some(PreDownFlush {
                    status,
                    persisted,
                    pending_events,
                    state_dirty,
                    dropped_events,
                });
            }
            break;
        }
    });
    PreDownProbe {
        daemon_alive,
        flush,
    }
}

fn format_unverified_down_error(
    expected_pid: u32,
    reason: &str,
    flush: Option<PreDownFlush>,
) -> String {
    match flush {
        Some(f) if !f.persisted => format!(
            "gateway PID {expected_pid} stop requested, but `.running` lock file was {reason}; final shutdown outcome is unknown and pre-shutdown flush failed (status={}, pending_events={}, state_dirty={}, dropped_events={})",
            f.status, f.pending_events, f.state_dirty, f.dropped_events
        ),
        Some(f) => format!(
            "gateway PID {expected_pid} stop requested, but `.running` lock file was {reason}; final shutdown outcome is unknown (pre-shutdown flush status={}, pending_events=0)",
            f.status
        ),
        None => format!(
            "gateway PID {expected_pid} stop requested, but `.running` lock file was {reason}; final shutdown outcome is unknown"
        ),
    }
}

pub fn running_lock() -> io::Result<Option<fs::File>> {
    let Some(lease) = resolve_active_lease()? else {
        return Ok(None);
    };
    if let Some(dir) = lease.running.parent() {
        fs::create_dir_all(dir).map_err(|e| io_err_with_path("cannot create directory", dir, e))?;
    }
    let mut file = open_lock(&lease.running)?;
    fs2::FileExt::try_lock_exclusive(&file)
        .map_err(|e| io_err_with_path("cannot lock", &lease.running, e))?;
    // Clear any leftover shutdown record only after exclusive lock acquisition succeeds.
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    Ok(Some(file))
}

/// Writes the managed daemon's own PID lease file after `running_lock()` and
/// `TcpListener::bind()` succeed, before starting `axum::serve` and
/// `background::shutdown()`. Target path is strictly derived from the active
/// config path via `resolve_active_lease()`.
pub fn claim_lease() -> io::Result<()> {
    let Some(lease) = resolve_active_lease()? else {
        return Ok(());
    };
    write_lease_file(&lease.pid, std::process::id().to_string().as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeaseCheck {
    Active,
    Released,
    TransientError,
}

fn check_lease_state(read_result: io::Result<String>, expected_pid: &str) -> LeaseCheck {
    match read_result {
        Ok(content) if content.trim() == expected_pid => LeaseCheck::Active,
        Ok(_) => LeaseCheck::Released,
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
            ) =>
        {
            LeaseCheck::Released
        }
        Err(_) => LeaseCheck::TransientError,
    }
}

fn format_startup_failure_detail(
    log_path: &Path,
    log_error: Option<String>,
    child_exit: Option<ExitStatus>,
    probe_addr: SocketAddr,
    saw_healthz_200: bool,
) -> String {
    if let Some(msg) = log_error {
        return format!("{msg} (log: {})", log_path.display());
    }
    let cause = match child_exit {
        Some(status) => match status.code() {
            Some(code) => format!("child exited early with code {code}"),
            None => format!("child exited early ({status})"),
        },
        None => format!(
            "timed out waiting for readiness on http://{probe_addr}; healthz_ok={saw_healthz_200}"
        ),
    };
    format!(
        "gateway failed to start ({cause}). Check {} or run `magpie-rust doctor`.",
        log_path.display()
    )
}

pub const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedGatewayInfo {
    pub pid: u32,
    pub daemon_version: Option<String>,
    pub version_mismatch: bool,
}

fn listen_path(pid_path: &std::path::Path) -> PathBuf {
    pid_path.with_extension("listen")
}

fn version_path(pid_path: &std::path::Path) -> PathBuf {
    pid_path.with_extension("version")
}

fn normalize_version(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let ver = trimmed.strip_prefix('v').unwrap_or(trimmed);
    (!ver.is_empty()).then_some(ver)
}

fn read_lease_version(pid_path: &std::path::Path) -> Option<String> {
    let raw = fs::read_to_string(version_path(pid_path)).ok()?;
    normalize_version(&raw).map(str::to_owned)
}

fn status_version(data: &Value) -> Option<String> {
    data.get("version")
        .and_then(Value::as_str)
        .and_then(normalize_version)
        .map(str::to_owned)
}

/// Returns true when the running daemon's version does not match the CLI version.
/// A missing version (`None`, e.g. a legacy lease or status response without a
/// version field) is treated as unknown/older and therefore a mismatch.
pub fn is_version_mismatch(daemon_version: Option<&str>, cli_version: &str) -> bool {
    let cli = normalize_version(cli_version).unwrap_or(cli_version);
    daemon_version.and_then(normalize_version) != Some(cli)
}

pub fn format_version_mismatch_warning(daemon_version: Option<&str>, cli_version: &str) -> String {
    let cli = normalize_version(cli_version).unwrap_or(cli_version);
    match daemon_version.and_then(normalize_version) {
        Some(ver) => format!(
            "Running gateway is v{ver}, but CLI is v{cli}. Restart with `magpie-rust down && magpie-rust up`."
        ),
        None => format!(
            "Running gateway version is unknown (older release), but CLI is v{cli}. Restart with `magpie-rust down && magpie-rust up`."
        ),
    }
}

fn resolve_running_daemon_version(
    pid_path: &std::path::Path,
    status_data: Option<&Value>,
) -> Option<String> {
    let file_pid = fs::read_to_string(pid_path)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok());
    let is_managed = is_running_lock_held(pid_path)
        && match (file_pid, status_data.and_then(|d| d["pid"].as_u64())) {
            (Some(managed), Some(live)) => u64::from(managed) == live,
            (Some(_), None) => true,
            _ => false,
        };
    if is_managed {
        read_lease_version(pid_path).or_else(|| status_data.and_then(status_version))
    } else {
        status_data.and_then(status_version)
    }
}

fn is_lock_file_held(lock_path: &Path) -> bool {
    match fs::File::options().write(true).open(lock_path) {
        Ok(file) => fs2::FileExt::try_lock_exclusive(&file).is_err(),
        #[cfg(unix)]
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
            let Ok(file) = fs::File::open(lock_path) else {
                return false;
            };
            match fs2::FileExt::try_lock_shared(&file) {
                Ok(()) => false,
                Err(lock_err) => lock_err.kind() == io::ErrorKind::WouldBlock,
            }
        }
        Err(_) => false,
    }
}

fn is_running_lock_held(pid_path: &std::path::Path) -> bool {
    let running_path = pid_path.with_extension("running");
    if reject_symlink_or_non_file(&running_path, "running lock").is_err() {
        return false;
    }
    is_lock_file_held(&running_path)
}

/// Returns the listen address of the currently running managed gateway for this
/// config home, if its `.pid` lease exists and its `.running` lock is held.
fn env_bool_flag(key: &str) -> bool {
    env::var(key)
        .ok()
        .and_then(|v| crate::parse_bool_flag(&v).ok())
        .unwrap_or(false)
}

fn effective_share_flags(
    reg: Option<&crate::registry::Registry>,
    addr: SocketAddr,
) -> (bool, bool) {
    let share_enabled = env_bool_flag("MAGPIE_RUST_SHARE")
        || reg.is_some_and(|r| r.share.enabled)
        || !addr.ip().is_loopback();
    let require_local = share_enabled
        && (env_bool_flag("MAGPIE_RUST_REQUIRE_KEY_LOCAL")
            || reg.is_some_and(|r| r.share.require_key_local));
    (share_enabled, require_local)
}

pub fn active_managed_listen() -> Option<SocketAddr> {
    let lease = resolve_lease_paths().ok()?;
    if !lease.pid.exists() || !is_running_lock_held(&lease.pid) {
        return None;
    }
    if let Ok(raw) = fs::read_to_string(&lease.listen)
        && let Ok(addr) = raw.trim().parse::<SocketAddr>()
    {
        return Some(addr);
    }
    let managed_pid = fs::read_to_string(&lease.pid)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())?;
    let mut endpoints = find_locked_live_endpoints_for_pid(&lease, managed_pid);
    if endpoints.len() == 1 {
        Some(endpoints.remove(0).0)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveGatewayListen {
    None,
    Single(SocketAddr),
    Multiple(Vec<SocketAddr>),
}

fn find_locked_live_gateway_addrs(lease: &LeasePaths) -> Vec<SocketAddr> {
    let Some(dir) = lease.pid.parent() else {
        return Vec::new();
    };
    let live_dir = dir.join("live-gateways");
    if reject_symlink_dir(&live_dir, "live-gateways directory").is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&live_dir) else {
        return Vec::new();
    };
    let mut addrs: Vec<SocketAddr> = Vec::new();
    for entry in entries.flatten() {
        let json_path = entry.path();
        if json_path.extension().and_then(OsStr::to_str) != Some("json") {
            continue;
        }
        let lock_path = json_path.with_extension("lock");
        if reject_symlink_or_non_file(&lock_path, "live-gateway lock").is_err()
            || reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_err()
        {
            continue;
        }
        if !is_lock_file_held(&lock_path) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&json_path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(ep_pid_u64) = val.get("pid").and_then(Value::as_u64) else {
            continue;
        };
        let Ok(ep_pid) = u32::try_from(ep_pid_u64) else {
            continue;
        };
        let Some(ep_addr) = val
            .get("address")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<SocketAddr>().ok())
        else {
            continue;
        };
        let expected_stem = format!("{ep_pid}-{}", ep_addr.port());
        if json_path.file_stem().and_then(OsStr::to_str) != Some(expected_stem.as_str()) {
            continue;
        }
        let normalized = normalize_probe_addr(ep_addr);
        if !addrs.contains(&normalized) {
            addrs.push(normalized);
        }
    }
    addrs.sort_by(|a, b| a.port().cmp(&b.port()).then_with(|| a.ip().cmp(&b.ip())));
    addrs
}

/// Detects the active gateway listen address(es) for this home:
/// prefers the managed gateway lease (`.pid`/`.running`/`.listen` or its
/// locked `live-gateways/` entry), and otherwise inspects OS-locked foreground
/// entries in `<config_dir>/live-gateways/`.
pub fn detect_active_gateway_listen() -> ActiveGatewayListen {
    if let Some(addr) = active_managed_listen() {
        return ActiveGatewayListen::Single(addr);
    }
    let Ok(lease) = resolve_lease_paths() else {
        return ActiveGatewayListen::None;
    };
    let mut addrs = find_locked_live_gateway_addrs(&lease);
    match addrs.len() {
        0 => ActiveGatewayListen::None,
        1 => ActiveGatewayListen::Single(addrs.remove(0)),
        _ => ActiveGatewayListen::Multiple(addrs),
    }
}

/// Returns the listen address of the currently active gateway for this home
/// when unambiguous (managed gateway lease, or a single OS-locked foreground
/// entry in `<config_dir>/live-gateways/`).
pub fn active_gateway_listen() -> Option<SocketAddr> {
    match detect_active_gateway_listen() {
        ActiveGatewayListen::Single(addr) => Some(addr),
        ActiveGatewayListen::None | ActiveGatewayListen::Multiple(_) => None,
    }
}

/// Returns true if `addr` matches any currently running gateway for this home
/// (either the managed gateway lease or any OS-locked foreground `live-gateways/` entry).
pub fn is_active_gateway_listen(addr: SocketAddr) -> bool {
    let target = normalize_probe_addr(addr);
    if active_managed_listen().is_some_and(|active| normalize_probe_addr(active) == target) {
        return true;
    }
    let Ok(lease) = resolve_lease_paths() else {
        return false;
    };
    find_locked_live_gateway_addrs(&lease)
        .into_iter()
        .any(|active| normalize_probe_addr(active) == target)
}

/// How many ports after a busy one `suggest_free_listen` tries.
const FREE_PORT_PROBES: u16 = 32;

/// Finds a port after `addr`'s that can be bound right now on the same host,
/// so a suggested `--listen` does not point at another busy port.
pub(crate) fn suggest_free_listen(addr: SocketAddr) -> Option<SocketAddr> {
    let start = addr.port().checked_add(1)?;
    let end = start.saturating_add(FREE_PORT_PROBES - 1);
    (start..=end)
        .map(|port| SocketAddr::new(addr.ip(), port))
        .find(|candidate| std::net::TcpListener::bind(candidate).is_ok())
}

/// The command whose `--listen` a port suggestion is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListenCommand {
    /// A foreground `magpie-rust serve`.
    Serve,
    /// The managed `magpie-rust up`; `share` says LAN sharing is enabled, so
    /// `up` accepts non-loopback addresses too.
    Up { share: bool },
}

impl ListenCommand {
    /// The command for a `serve` process: `up` when `up` started it.
    pub(crate) fn for_serve() -> Self {
        if env::var_os(LEASE).is_some() {
            // `up` only launched this child because it accepted the address.
            Self::Up { share: true }
        } else {
            Self::Serve
        }
    }

    /// The subcommand that accepts `addr`: `up` never takes a non-loopback
    /// address without LAN sharing, so suggest `serve` there.
    fn name_for(self, addr: SocketAddr) -> &'static str {
        match self {
            Self::Up { share } if share || addr.ip().is_loopback() => "up",
            _ => "serve",
        }
    }
}

/// Quotes a listen address for pasting into a POSIX shell, where the brackets
/// of an IPv6 address are a glob (zsh fails with "no matches found"). cmd.exe
/// does not strip single quotes, so Windows keeps the bare address.
fn shell_listen(addr: &str) -> String {
    if cfg!(windows) {
        addr.to_owned()
    } else {
        format!("'{addr}'")
    }
}

/// The `magpie-rust <up|serve> --listen …` suggestion, or a generic one when
/// no nearby port is free.
pub(crate) fn listen_suggestion(addr: SocketAddr, command: ListenCommand) -> String {
    let name = command.name_for(addr);
    match suggest_free_listen(addr) {
        Some(free) => format!(
            "try `magpie-rust {name} --listen {}`",
            shell_listen(&free.to_string())
        ),
        None => format!(
            "choose another free port with `magpie-rust {name} --listen {}`",
            shell_listen("<host:port>")
        ),
    }
}

pub(crate) fn port_hint(addr: SocketAddr, command: ListenCommand) -> String {
    let port = addr.port();
    #[cfg(windows)]
    let inspect = format!("netstat -ano | findstr :{port}");
    #[cfg(not(windows))]
    let inspect = format!("lsof -nP -iTCP:{port} -sTCP:LISTEN");
    format!(
        "Check the listener with `{inspect}` or {}.",
        listen_suggestion(addr, command)
    )
}

// A TCP connection, /healthz or a generic status JSON is not a gateway identity.
// Never follow redirects or send credentials to the unknown listener.
async fn magpie_hello(addr: SocketAddr) -> Option<()> {
    let probe = normalize_probe_addr(addr);
    if !probe.ip().is_loopback() {
        return None;
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
        .ok()?;
    let mut response = http
        .get(format!("http://{probe}/api/hello"))
        .send()
        .await
        .ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > 4096 {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    let hello: Value = serde_json::from_slice(&body).ok()?;
    (hello["name"] == "magpie" && hello["implementation"] == "magpie-rust").then_some(())
}

pub(crate) async fn port_owner(addr: SocketAddr) -> &'static str {
    if magpie_hello(addr).await.is_some() {
        "another Magpie-Rust gateway. Stop it from its own home or terminal."
    } else {
        "an external process. Could not verify a Magpie-Rust gateway."
    }
}

pub(crate) async fn port_conflict(addr: SocketAddr, command: ListenCommand) -> String {
    let owner = port_owner(addr).await;
    format!(
        "{addr} is already in use by {owner} {}",
        port_hint(addr, command)
    )
}

fn normalize_probe_addr(addr: SocketAddr) -> SocketAddr {
    if addr.ip().is_unspecified() {
        if addr.is_ipv6() {
            SocketAddr::from((IpAddr::V6(Ipv6Addr::LOCALHOST), addr.port()))
        } else {
            SocketAddr::from(([127, 0, 0, 1], addr.port()))
        }
    } else {
        addr
    }
}

fn lease_listen_matches(
    lease: &LeasePaths,
    probe_addr: SocketAddr,
    managed_pid: Option<u32>,
) -> bool {
    match fs::read_to_string(&lease.listen) {
        Ok(raw) => raw
            .trim()
            .parse::<SocketAddr>()
            .is_ok_and(|recorded| normalize_probe_addr(recorded) == probe_addr),
        Err(err) if err.kind() == io::ErrorKind::NotFound => managed_pid
            .is_some_and(|pid| has_locked_live_endpoint(lease, probe_addr, u64::from(pid))),
        Err(_) => false,
    }
}

fn is_own_managed_status(lease: &LeasePaths, probe_addr: SocketAddr, data: &Value) -> bool {
    let Some(managed_pid) = fs::read_to_string(&lease.pid)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok())
    else {
        return false;
    };
    data["pid"].as_u64() == Some(u64::from(managed_pid))
        && is_running_lock_held(&lease.pid)
        && lease_listen_matches(lease, probe_addr, Some(managed_pid))
}

fn has_locked_live_endpoint(lease: &LeasePaths, probe_addr: SocketAddr, live_pid: u64) -> bool {
    let Some(dir) = lease.pid.parent() else {
        return false;
    };
    let live_dir = dir.join("live-gateways");
    if reject_symlink_dir(&live_dir, "live-gateways directory").is_err() {
        return false;
    }
    let stem = format!("{live_pid}-{}", probe_addr.port());
    let lock_path = live_dir.join(format!("{stem}.lock"));
    let json_path = live_dir.join(format!("{stem}.json"));
    if reject_symlink_or_non_file(&lock_path, "live-gateway lock").is_err()
        || reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_err()
    {
        return false;
    }
    if !is_lock_file_held(&lock_path) {
        return false;
    }
    let Ok(raw) = fs::read_to_string(&json_path) else {
        return false;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    let pid_ok = val.get("pid").and_then(Value::as_u64) == Some(live_pid);
    let addr_ok = val
        .get("address")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<SocketAddr>().ok())
        .is_some_and(|a| normalize_probe_addr(a) == probe_addr);
    pid_ok && addr_ok
}

fn find_locked_live_endpoint_for_addr(
    lease: &LeasePaths,
    probe_addr: SocketAddr,
) -> Option<(u32, String)> {
    let dir = lease.pid.parent()?;
    let live_dir = dir.join("live-gateways");
    if reject_symlink_dir(&live_dir, "live-gateways directory").is_err() {
        return None;
    }
    let entries = fs::read_dir(&live_dir).ok()?;
    for entry in entries.flatten() {
        let json_path = entry.path();
        if json_path.extension().and_then(OsStr::to_str) != Some("json") {
            continue;
        }
        let lock_path = json_path.with_extension("lock");
        if reject_symlink_or_non_file(&lock_path, "live-gateway lock").is_err()
            || reject_symlink_or_non_file(&json_path, "live-gateway endpoint").is_err()
        {
            continue;
        }
        if !is_lock_file_held(&lock_path) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&json_path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(ep_pid_u64) = val.get("pid").and_then(Value::as_u64) else {
            continue;
        };
        let Ok(ep_pid) = u32::try_from(ep_pid_u64) else {
            continue;
        };
        let Some(ep_addr) = val
            .get("address")
            .and_then(Value::as_str)
            .and_then(|s| s.parse::<SocketAddr>().ok())
        else {
            continue;
        };
        let expected_stem = format!("{ep_pid}-{}", ep_addr.port());
        if json_path.file_stem().and_then(OsStr::to_str) != Some(expected_stem.as_str()) {
            continue;
        }
        if normalize_probe_addr(ep_addr) != probe_addr {
            continue;
        }
        let Some(token) = val
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        return Some((ep_pid, token.to_owned()));
    }
    None
}

fn is_recognized_gateway_status(lease: &LeasePaths, probe_addr: SocketAddr, data: &Value) -> bool {
    if is_own_managed_status(lease, probe_addr, data) {
        return true;
    }
    data["pid"]
        .as_u64()
        .is_some_and(|live_pid| has_locked_live_endpoint(lease, probe_addr, live_pid))
}

/// Returns PID and version metadata for the gateway managed by this home if it
/// is currently serving `addr` (verified via `.running` lock + `.pid` + `.listen`
/// or OS-locked `live-gateways/` match on `/api/status` 200, or `/healthz` +
/// verified `.listen`/`live-gateways/` address + active `.running` lease lock
/// when local status requires a key).
pub async fn managed_gateway_info(
    addr: SocketAddr,
    share_enabled: bool,
) -> Option<ManagedGatewayInfo> {
    let lease = resolve_lease_paths().ok()?;
    let pid_path = lease.pid.clone();
    if !is_running_lock_held(&pid_path) {
        return None;
    }
    let managed_pid: u32 = fs::read_to_string(&pid_path).ok()?.trim().parse().ok()?;
    let probe_addr = normalize_probe_addr(addr);
    if !probe_addr.ip().is_loopback() && !share_enabled {
        return None;
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
        .ok()?;
    let status_resp = http
        .get(format!("http://{probe_addr}/api/status"))
        .send()
        .await
        .ok()?;
    if status_resp.status().is_success() {
        let data: Value = serde_json::from_slice(&status_resp.bytes().await.ok()?).ok()?;
        data["upstreams"].as_array()?;
        if !lease_listen_matches(&lease, probe_addr, Some(managed_pid))
            || data["pid"].as_u64() != Some(u64::from(managed_pid))
        {
            return None;
        }
        let daemon_version = resolve_running_daemon_version(&pid_path, Some(&data));
        let version_mismatch = is_version_mismatch(daemon_version.as_deref(), CLI_VERSION);
        return Some(ManagedGatewayInfo {
            pid: managed_pid,
            daemon_version,
            version_mismatch,
        });
    }
    if status_resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        // Restrict 401 fallback strictly to the verified `.listen` address (or
        // OS-locked `live-gateways/` entry) recorded for this HOME's managed
        // lease so a 401/healthz server on another port is never misidentified.
        if !lease_listen_matches(&lease, probe_addr, Some(managed_pid)) {
            return None;
        }
        let health_resp = http
            .get(format!("http://{probe_addr}/healthz"))
            .send()
            .await
            .ok()?;
        let health_ok = health_resp.status().is_success()
            && health_resp
                .text()
                .await
                .is_ok_and(|body| body.trim() == "ok");
        if health_ok && is_running_lock_held(&pid_path) {
            let daemon_version = read_lease_version(&pid_path);
            let version_mismatch = is_version_mismatch(daemon_version.as_deref(), CLI_VERSION);
            return Some(ManagedGatewayInfo {
                pid: managed_pid,
                daemon_version,
                version_mismatch,
            });
        }
    }
    None
}

/// Returns PID and version metadata for a foreground gateway registered under
/// `<config_dir>/live-gateways/` on `addr`, verified via its OS `.lock` and
/// authenticated `/api/status` probe.
pub async fn live_gateway_info(addr: SocketAddr) -> Option<ManagedGatewayInfo> {
    let lease = resolve_lease_paths().ok()?;
    let probe_addr = normalize_probe_addr(addr);
    if !probe_addr.ip().is_loopback() {
        return None;
    }
    let (ep_pid, token) = find_locked_live_endpoint_for_addr(&lease, probe_addr)?;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
        .ok()?;
    let resp = http
        .get(format!("http://{probe_addr}/api/status"))
        .header(crate::ledger::LOCAL_CONTROL_TOKEN_HEADER, token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: Value = serde_json::from_slice(&resp.bytes().await.ok()?).ok()?;
    data["upstreams"].as_array()?;
    if data["pid"].as_u64() != Some(u64::from(ep_pid)) {
        return None;
    }
    let daemon_version = status_version(&data);
    let version_mismatch = is_version_mismatch(daemon_version.as_deref(), CLI_VERSION);
    Some(ManagedGatewayInfo {
        pid: ep_pid,
        daemon_version,
        version_mismatch,
    })
}

async fn termination_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

pub async fn shutdown() {
    let lease = match resolve_active_lease() {
        Ok(Some(lease)) => lease,
        Ok(None) => {
            termination_signal().await;
            return;
        }
        Err(_) => return,
    };
    let pid = std::process::id().to_string();
    let lease_watcher = async {
        let mut transient_errors = 0u8;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let read_res = reject_symlink_or_non_file(&lease.pid, "pid lease")
                .and_then(|()| fs::read_to_string(&lease.pid));
            match check_lease_state(read_res, &pid) {
                LeaseCheck::Active => transient_errors = 0,
                LeaseCheck::Released => return,
                LeaseCheck::TransientError => {
                    transient_errors = transient_errors.saturating_add(1);
                    if transient_errors >= MAX_TRANSIENT_LEASE_READ_ERRORS {
                        return;
                    }
                }
            }
        }
    };
    tokio::select! {
        () = lease_watcher => {}
        () = termination_signal() => {}
    }
}

// Redirecting the child's standard streams does not exclude other inheritable
// handles from CreateProcess. A spare writer keeps Command::output waiting
// for EOF until the gateway exits. This short-lived CLI never needs to pass
// its original pipes to a child, and console handles need no modification.
#[cfg(windows)]
fn isolate_pipes() -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: the CLI owns its standard handles throughout spawn. We only
        // clear the inheritance bit, without closing or replacing the handles.
        unsafe {
            let handle = GetStdHandle(stream);
            if !handle.is_null()
                && handle != INVALID_HANDLE_VALUE
                && GetFileType(handle) == FILE_TYPE_PIPE
                && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

pub fn run(
    cmd: Command,
    home: Option<PathBuf>,
    persist_upstream_proxy: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let reg_for_share = if matches!(cmd, Command::Status { .. } | Command::Up { .. }) {
        Some(crate::registry::load()?)
    } else {
        None
    };
    let share_enabled = env_bool_flag("MAGPIE_RUST_SHARE")
        || reg_for_share.as_ref().is_some_and(|r| r.share.enabled);
    let lease = resolve_lease_paths()?;
    let path = lease.pid.clone();
    let (lock, lock_notice) = match lock_background(&lease) {
        Ok(lock) => (Some(lock), None),
        Err(err)
            if matches!(cmd, Command::Status { .. })
                && matches!(
                    err.kind(),
                    io::ErrorKind::StorageFull
                        | io::ErrorKind::ReadOnlyFilesystem
                        | io::ErrorKind::PermissionDenied
                        | io::ErrorKind::WouldBlock
                ) =>
        {
            (
                None,
                Some(format!(
                    "Reading status without the background lock. Stale runtime files were left in place. {err}"
                )),
            )
        }
        Err(err) => return Err(err.into()),
    };
    let pid = fs::read_to_string(&path)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok());
    if matches!(cmd, Command::Down) {
        let Some(id) = pid else {
            if is_running_lock_held(&path) {
                return Err("managed gateway is still active or draining. Wait for it to release the running lock before retrying `magpie-rust down`.".into());
            }
            let _ = cleanup_stale_live_gateways_for_lease(&lease);
            let _ = cleanup_stale_managed_lease(&lease);
            println!("No managed gateway");
            return Ok(());
        };
        let running_path = path.with_extension("running");
        match open_existing_running_lock(&running_path)? {
            Some(mut file) => {
                // Before removing `.pid`, verify whether the running daemon holds the
                // exclusive lock on THIS exact `.running` file (both current and legacy).
                if fs2::FileExt::try_lock_exclusive(&file).is_err() {
                    fs::remove_file(&path)
                        .map_err(|e| io_err_with_path("cannot remove", &path, e))?;
                    let _ = fs::remove_file(listen_path(&path));
                    let _ = fs::remove_file(version_path(&path));
                    for _ in 0..100 {
                        if fs2::FileExt::try_lock_exclusive(&file).is_ok() {
                            let _ = cleanup_stale_live_gateways_for_lease(&lease);
                            evaluate_shutdown_result(&mut file, id)?;
                            println!("Released gateway PID {id}");
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    return Err(
                        "shutdown requested, still draining. Wait a moment and check `magpie-rust status`."
                            .into(),
                    );
                }
                // `.running` exists but was NOT held by the daemon before stopping:
                // either `.running` was replaced while the daemon is live, or `.pid` is stale.
                let pre = probe_managed_before_down(&lease, id);
                fs::remove_file(&path).map_err(|e| io_err_with_path("cannot remove", &path, e))?;
                let _ = fs::remove_file(listen_path(&path));
                let _ = fs::remove_file(version_path(&path));
                if pre.daemon_alive {
                    for _ in 0..60 {
                        if !has_any_locked_live_endpoint_for_pid(&lease, id) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    let _ = cleanup_stale_live_gateways_for_lease(&lease);
                    return Err(format_unverified_down_error(id, "replaced", pre.flush).into());
                }
                let _ = cleanup_stale_live_gateways_for_lease(&lease);
                evaluate_shutdown_result(&mut file, id)?;
                println!("Released gateway PID {id}");
                return Ok(());
            }
            None => {
                // `.running` is missing (deleted or moved away). Never recreate an empty
                // file and mistake it for a legacy clean exit.
                let pre = probe_managed_before_down(&lease, id);
                fs::remove_file(&path).map_err(|e| io_err_with_path("cannot remove", &path, e))?;
                let _ = fs::remove_file(listen_path(&path));
                let _ = fs::remove_file(version_path(&path));
                if pre.daemon_alive {
                    for _ in 0..60 {
                        if !has_any_locked_live_endpoint_for_pid(&lease, id) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                let _ = cleanup_stale_live_gateways_for_lease(&lease);
                return Err(format_unverified_down_error(id, "missing", pre.flush).into());
            }
        }
    }
    let listen_override = match &cmd {
        Command::Up { listen, .. } => *listen,
        _ => None,
    };
    let managed_listen = active_managed_listen();
    let addr: SocketAddr = if let Some(listen) = listen_override {
        listen
    } else if let Some(active) = managed_listen {
        active
    } else {
        env::var("MAGPIE_RUST_LISTEN")
            .ok()
            .or_else(|| {
                reg_for_share
                    .as_ref()
                    .filter(|r| r.share.enabled)
                    .and_then(|r| r.share.listen.clone())
            })
            .unwrap_or_else(|| "127.0.0.1:8787".into())
            .parse()?
    };
    let (effective_share, require_local) = effective_share_flags(reg_for_share.as_ref(), addr);
    let probe_addr = normalize_probe_addr(addr);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _guard = rt.enter();
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()?;
    enum ProbeOutcome {
        Unreachable,
        Status200(Value),
        RespondedOther,
    }
    let probe_status = || {
        rt.block_on(async {
            if !probe_addr.ip().is_loopback() && !share_enabled {
                return ProbeOutcome::Unreachable;
            }
            let Ok(response) = http
                .get(format!("http://{probe_addr}/api/status"))
                .send()
                .await
            else {
                return ProbeOutcome::Unreachable;
            };
            if !response.status().is_success() {
                return ProbeOutcome::RespondedOther;
            }
            let Ok(bytes) = response.bytes().await else {
                return ProbeOutcome::RespondedOther;
            };
            let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
                return ProbeOutcome::RespondedOther;
            };
            if data["pid"].as_u64().is_some() && data["upstreams"].as_array().is_some() {
                ProbeOutcome::Status200(data)
            } else {
                ProbeOutcome::RespondedOther
            }
        })
    };
    let inspect = || match probe_status() {
        ProbeOutcome::Status200(data) => Some(data),
        ProbeOutcome::Unreachable | ProbeOutcome::RespondedOther => None,
    };
    let probe_live_endpoint_status = || {
        if !probe_addr.ip().is_loopback() {
            return None;
        }
        let (ep_pid, token) = find_locked_live_endpoint_for_addr(&lease, probe_addr)?;
        rt.block_on(async {
            let response = http
                .get(format!("http://{probe_addr}/api/status"))
                .header(crate::ledger::LOCAL_CONTROL_TOKEN_HEADER, token)
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            let data: Value = serde_json::from_slice(&response.bytes().await.ok()?).ok()?;
            if data["pid"].as_u64() != Some(u64::from(ep_pid)) || !data["upstreams"].is_array() {
                return None;
            }
            Some(data)
        })
    };
    let probe = probe_status();
    let unverified_listener = matches!(
        probe,
        ProbeOutcome::Status200(_) | ProbeOutcome::RespondedOther
    );
    let status = match probe {
        ProbeOutcome::Status200(data) => Some(data),
        ProbeOutcome::Unreachable | ProbeOutcome::RespondedOther => None,
    };
    match cmd {
        Command::Status { json, .. } => {
            let stale_cleanup = lock.as_ref().map(|_| StaleCleanupReport {
                live_gateways_removed: cleanup_stale_live_gateways_for_lease(&lease),
                lease_files_removed: cleanup_stale_managed_lease(&lease),
            });
            let status = status
                .filter(|s| is_recognized_gateway_status(&lease, probe_addr, s))
                .or_else(probe_live_endpoint_status);
            let managed_fallback = if status.is_none() {
                rt.block_on(managed_gateway_info(addr, effective_share))
            } else {
                None
            };
            let running = status.is_some() || managed_fallback.is_some();
            let ownership = if running {
                "confirmed"
            } else if unverified_listener {
                "unknown"
            } else {
                "none"
            };
            let (daemon_version, version_mismatch) = if let Some(ref s) = status {
                let ver = resolve_running_daemon_version(&path, Some(s));
                let mismatch = is_version_mismatch(ver.as_deref(), CLI_VERSION);
                (ver, mismatch)
            } else if let Some(ref info) = managed_fallback {
                (info.daemon_version.clone(), info.version_mismatch)
            } else {
                (None, false)
            };
            let live_status = status.clone();
            let mut data = status.unwrap_or_else(|| {
                let pid_val = managed_fallback
                    .as_ref()
                    .map_or(Value::Null, |info| json!(info.pid));
                json!({"pid":pid_val,"upstreams":[],"failover_count":0,"recent_requests":[],"cooldowns":[]})
            });
            if let Some(live) = live_status.as_ref() {
                data["in_flight"] = live.get("in_flight").cloned().unwrap_or_else(|| json!(0));
                data["in_flight_breakdown"] = live
                    .get("in_flight_breakdown")
                    .cloned()
                    .unwrap_or_else(|| json!({"by_provider": {}, "by_client": {}}));
            } else {
                data["in_flight"] = json!(0);
                data["in_flight_breakdown"] = json!({"by_provider": {}, "by_client": {}});
            }
            if !running && let Some(reg) = &reg_for_share {
                data["providers"] = json!(crate::status::status_providers(reg));
            }
            data["running"] = json!(running);
            data["ownership"] = json!(ownership);
            data["listen"] = json!(addr);
            data["cli_version"] = json!(CLI_VERSION);
            data["daemon_version"] = json!(daemon_version);
            data["version_mismatch"] = json!(version_mismatch);
            let mut client_report = clients::report(home, None, true, false)?;
            data["clients"] = client_report["clients"].take();
            if let Some(paths) = client_report
                .get("client_paths")
                .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            {
                data["client_paths"] = paths.clone();
            }
            if let Some(notices) = client_report
                .get("client_notices")
                .filter(|v| v.as_array().is_some_and(|a| !a.is_empty()))
            {
                data["client_notices"] = notices.clone();
            }
            if let Some(mismatches) = client_report
                .get("client_port_mismatches")
                .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            {
                data["client_port_mismatches"] = mismatches.clone();
            }
            if let Some(conflicts) = client_report
                .get("client_conflicts")
                .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            {
                data["client_conflicts"] = conflicts.clone();
            }
            if let Some(notice) = stale_cleanup.and_then(|report| report.notice()) {
                data["stale_cleanup_notice"] = json!(notice);
            }
            if let Some(notice) = lock_notice.as_deref() {
                data["status_lock_notice"] = json!(notice);
            }
            if json {
                println!("{data}")
            } else {
                if running {
                    let active_suffix = data["current_provider"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|p| format!("  ·  serving: {p}"))
                        .unwrap_or_default();
                    println!(
                        "✓ Running  http://{}  (PID {}){active_suffix}",
                        addr,
                        data["pid"].as_u64().unwrap_or(0)
                    );
                    if version_mismatch {
                        println!(
                            "⚠ {}",
                            format_version_mismatch_warning(daemon_version.as_deref(), CLI_VERSION)
                        );
                    }
                } else if unverified_listener {
                    println!(
                        "? Unknown  http://{addr}  (unverified service responded on port; ownership by this home could not be confirmed)"
                    );
                } else {
                    println!("✗ Stopped  http://{addr}");
                }
                if let Some(notice) = data["stale_cleanup_notice"].as_str() {
                    println!("  · {notice}");
                }
                if let Some(notice) = lock_notice {
                    println!("  · {notice}");
                }
                println!(
                    "In-flight requests: {}",
                    data["in_flight"].as_u64().unwrap_or(0)
                );
                if let Some(map) = data["in_flight_breakdown"]["by_provider"]
                    .as_object()
                    .filter(|m| !m.is_empty())
                {
                    println!(
                        "  by provider: {}",
                        map.iter()
                            .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                if let Some(map) = data["in_flight_breakdown"]["by_client"]
                    .as_object()
                    .filter(|m| !m.is_empty())
                {
                    println!(
                        "  by client: {}",
                        map.iter()
                            .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                println!("\nUpstreams:");
                match data["upstreams"].as_array() {
                    Some(list) if !list.is_empty() => {
                        for u in list {
                            let url = u["url"].as_str().unwrap_or("(unknown)");
                            if u["reachable"] == true {
                                let ms = u["connect_ms"]
                                    .as_f64()
                                    .map(|v| format!(" ({v:.1} ms)"))
                                    .unwrap_or_default();
                                println!("  ✓ {url}{ms}");
                            } else if u["reachable"] == false {
                                let err = u["error"].as_str().unwrap_or("unreachable");
                                println!("  ✗ {url} ({err})");
                            } else {
                                println!("  · {url} (checking)");
                            }
                        }
                    }
                    _ => println!("  (none)"),
                }
                if let Some(providers) = data["providers"].as_array()
                    && !providers.is_empty()
                {
                    let current_prov = data["current_provider"].as_str();
                    let by_provider = data["usage_ledger"]["by_provider"].as_object();
                    let cooldowns_arr = data["cooldowns"].as_array();
                    let rate_limits_arr = data["rate_limits"].as_array();
                    println!("\nProviders:");
                    for provider in providers {
                        let name = provider["name"].as_str().unwrap_or("—");
                        let proto = provider["protocol"].as_str().unwrap_or("—");
                        let auth = provider["auth"].as_str().unwrap_or("api-key");
                        let enabled = provider["enabled"].as_bool().unwrap_or(true);
                        let url = provider["base_url"].as_str().unwrap_or("—");
                        let is_active = current_prov == Some(name);
                        let active_cd = cooldowns_arr.and_then(|list| {
                            list.iter().find(|cd| cd["provider"].as_str() == Some(name))
                        });
                        let oauth_needs_attention = matches!(
                            provider["oauth"]["status"].as_str(),
                            Some("expired" | "missing" | "refresh_required")
                        ) || matches!(
                            provider["oauth"]["refresh_health"]["state"].as_str(),
                            Some("relogin_required" | "degraded" | "missing")
                        );
                        let icon = if !enabled {
                            "·"
                        } else if active_cd.is_some()
                            || oauth_needs_attention
                            || provider["api_key_configured"] == false
                        {
                            "!"
                        } else {
                            "✓"
                        };
                        let mut tags = Vec::new();
                        if is_active {
                            tags.push("serving".to_owned());
                        }
                        if !enabled {
                            tags.push("disabled".to_owned());
                        } else if let Some(cd) = active_cd {
                            let rem = cd["remaining_seconds"].as_u64().unwrap_or(0);
                            tags.push(format!(
                                "429 cooldown {} left",
                                crate::observability::format_countdown(rem)
                            ));
                        }
                        if auth == "oauth" {
                            let oa = &provider["oauth"];
                            let kind = oa["provider"].as_str().unwrap_or("oauth");
                            let st = oa["status"].as_str().unwrap_or("unknown");
                            let exp =
                                crate::oauth::format_expires_in(oa["expires_in_seconds"].as_i64());
                            let health = oa["refresh_health"]["state"].as_str().unwrap_or("ready");
                            let src = oa["import_source"]
                                .as_str()
                                .map(|s| format!(" src:{s}"))
                                .unwrap_or_default();
                            let err_suffix = oa["refresh_health"]["last_error_code"]
                                .as_str()
                                .map(|c| format!(" ({c})"))
                                .unwrap_or_default();
                            tags.push(format!(
                                "oauth:{kind}{src} {st} exp {exp} refresh:{health}{err_suffix}"
                            ));
                        } else if provider["api_key_configured"] == false {
                            tags.push("no key".to_owned());
                        }
                        let tag_str = if tags.is_empty() {
                            String::new()
                        } else {
                            format!("  [{}]", tags.join(" · "))
                        };
                        println!("  {icon} {name} · {proto} · {url}{tag_str}");
                        if let Some(u) = by_provider.and_then(|m| m.get(name)) {
                            let bucket: crate::ledger::Bucket =
                                serde_json::from_value(u.clone()).unwrap_or_default();
                            if bucket.requests > 0 {
                                println!(
                                    "      tokens: in {} / out {} / cache rd {} wr {} / total {}  ·  cost {}  ·  {} ok / {} err ({}×429)",
                                    crate::observability::format_tokens_short(bucket.input_tokens),
                                    crate::observability::format_tokens_short(bucket.output_tokens),
                                    crate::observability::format_tokens_short(
                                        bucket.cache_read_tokens
                                    ),
                                    crate::observability::format_tokens_short(
                                        bucket.cache_write_tokens
                                    ),
                                    crate::observability::format_tokens_short(
                                        bucket.total_tokens()
                                    ),
                                    bucket.display_cost(),
                                    bucket.success,
                                    bucket.errors,
                                    bucket.status_429,
                                );
                            }
                        }
                        if let Some(rls) = rate_limits_arr {
                            let matches: Vec<String> = rls
                                .iter()
                                .filter(|w| w["provider"].as_str() == Some(name))
                                .map(|w| {
                                    let win = w["window"].as_str().unwrap_or("window");
                                    let rem_part = match (
                                        w["remaining"].as_f64(),
                                        w["limit"].as_f64(),
                                        w["unit"].as_str(),
                                    ) {
                                        (Some(r), Some(l), Some("%")) => {
                                            format!("{r:.1}/{l:.0}% left")
                                        }
                                        (Some(r), Some(l), _) => format!(
                                            "{}/{l:.0} left",
                                            crate::observability::format_tokens_short(
                                                r.max(0.0) as u64
                                            )
                                        ),
                                        (Some(r), None, _) => format!("{r:.0} left"),
                                        _ => w["used_percent"]
                                            .as_f64()
                                            .map(|p| format!("{p:.1}% used"))
                                            .unwrap_or_default(),
                                    };
                                    let reset = w["reset_in_seconds"]
                                        .as_u64()
                                        .map(|s| {
                                            format!(
                                                " resets {}",
                                                crate::observability::format_countdown(s)
                                            )
                                        })
                                        .unwrap_or_default();
                                    format!("{win}: {rem_part}{reset}")
                                })
                                .collect();
                            if !matches.is_empty() {
                                println!("      rate limits: {}", matches.join(" · "));
                            }
                        }
                    }
                }
                if let Some(alerts) = data["alerts"].as_array()
                    && !alerts.is_empty()
                {
                    println!("\nAlerts:");
                    for alert in alerts {
                        if let Some(msg) = alert["message"].as_str() {
                            println!("  ! {msg}");
                        }
                    }
                }
                if let Some(cooldowns) = data["cooldowns"].as_array()
                    && !cooldowns.is_empty()
                {
                    println!("\nCooldowns:");
                    for cd in cooldowns {
                        let key = cd["key"].as_str().unwrap_or("(unknown)");
                        let rem = cd["remaining_seconds"].as_u64().unwrap_or(0);
                        let reason = cd["reason"].as_str().unwrap_or("http_429");
                        let grp = cd["group"]
                            .as_str()
                            .map(|g| format!(" [group/{g}]"))
                            .unwrap_or_default();
                        println!(
                            "  ! {key}{grp}  {reason} cooldown ({} remaining)",
                            crate::observability::format_countdown(rem)
                        );
                    }
                }
                if let Some(tasks) = data["tasks"].as_array()
                    && !tasks.is_empty()
                {
                    println!("\nTask Budgets:");
                    for task in tasks {
                        let id = task["id"].as_str().unwrap_or("—");
                        let req_u = task["requests"]["used"].as_u64().unwrap_or(0);
                        let req_l = task["requests"]["limit"].as_u64().unwrap_or(0);
                        let req_p = task["requests_used_percent"].as_f64().unwrap_or(0.0);
                        let bytes_u = task["input_bytes"]["used"].as_u64().unwrap_or(0);
                        let bytes_l = task["input_bytes"]["limit"].as_u64().unwrap_or(0);
                        let tot_tok = task["total_tokens"].as_u64().unwrap_or(0);
                        let cost_usd = task["cost_usd"].as_f64().unwrap_or(0.0);
                        println!(
                            "  {id:<20} req {req_u}/{req_l} ({req_p:.0}%) · in_bytes {bytes_u}/{bytes_l} · tokens {} · cost {}",
                            crate::observability::format_tokens_short(tot_tok),
                            crate::pricing::format_usd(cost_usd),
                        );
                    }
                }
                println!(
                    "\nTraffic:\n  Failovers: {}  ·  Recent requests: {}",
                    data["failover_count"].as_u64().unwrap_or(0),
                    data["recent_requests"].as_array().map_or(0, Vec::len),
                );
                if let Some(failovers) = data["failovers"].as_array()
                    && !failovers.is_empty()
                {
                    println!("  Recent failovers:");
                    for ev in failovers.iter().rev().take(3) {
                        let from = ev["provider_from"]
                            .as_str()
                            .or_else(|| ev["from"].as_str())
                            .unwrap_or("—");
                        let to = ev["provider_to"]
                            .as_str()
                            .or_else(|| ev["to"].as_str())
                            .unwrap_or("—");
                        let reason = ev["reason"].as_str().unwrap_or("failover");
                        let grp = ev["group"]
                            .as_str()
                            .map(|g| format!(" [group/{g}]"))
                            .unwrap_or_default();
                        println!("    → {from} -> {to}{grp} ({reason})");
                    }
                }
                if let Some(recent) = data["recent_requests"].as_array() {
                    let blocked: Vec<&Value> =
                        recent.iter().filter(|r| r["blocked"] == true).collect();
                    if !blocked.is_empty() {
                        let mut counts: std::collections::BTreeMap<&str, usize> =
                            std::collections::BTreeMap::new();
                        for r in &blocked {
                            let reason = r["reason"].as_str().unwrap_or("blocked");
                            *counts.entry(reason).or_default() += 1;
                        }
                        let summary: Vec<String> = counts
                            .into_iter()
                            .map(|(k, v)| format!("{k}×{v}"))
                            .collect();
                        println!("  Blocked: {} ({})", blocked.len(), summary.join(", "));
                    }
                }
                if let Some(today) = data.get("usage_windows").and_then(|w| w.get("today")) {
                    let req = today["requests"].as_u64().unwrap_or(0);
                    let bucket: crate::ledger::Bucket =
                        serde_json::from_value(today.clone()).unwrap_or_default();
                    let saved = today["cache_saved_usd"].as_f64().unwrap_or(0.0);
                    let hit = today["cache_hit_rate_pct"].as_f64().unwrap_or(0.0);
                    println!(
                        "  Today: {} client requests · {} upstream attempts · estimated cost {}  ·  cache {:.1}% (saved {})",
                        bucket.client_requests(),
                        req,
                        bucket.display_cost(),
                        hit,
                        crate::pricing::format_usd(saved),
                    );
                }
                if running {
                    println!(
                        "  Costs are estimates for reference only and may differ from actual billing."
                    );
                }
                let priv_enabled = data["privacy"]["enabled"]
                    .as_bool()
                    .unwrap_or_else(|| crate::registry::load().is_ok_and(|r| r.privacy_enabled));
                let priv_redacted = data["privacy"]["redacted_count"].as_u64().unwrap_or(0);
                let priv_restored = data["privacy"]["restored_count"].as_u64().unwrap_or(0);
                if priv_enabled {
                    if running {
                        println!(
                            "\nPrivacy:\n  ✓ Enabled  ({priv_redacted} redacted, {priv_restored} restored this session)"
                        );
                    } else {
                        println!("\nPrivacy:\n  ✓ Enabled  (start gateway with `magpie-rust up`)");
                    }
                } else {
                    println!("\nPrivacy:\n  · Disabled  (enable with `magpie-rust privacy on`)");
                }
                if share_enabled {
                    let keys = reg_for_share.as_ref().map_or(0, |r| r.caller_keys.len());
                    println!("\nLAN Sharing:\n  ✓ Enabled  (listen: {addr}, {keys} caller key(s))");
                }
                println!("\nClients:");
                let mismatches = data
                    .get("client_port_mismatches")
                    .and_then(Value::as_object);
                let paths = data.get("client_paths").and_then(Value::as_object);
                if let Some(clients) = data["clients"].as_object() {
                    for name in ["claude", "codex", "opencode", "gemini"] {
                        if let Some(active) = clients.get(name).and_then(Value::as_bool) {
                            let path_suffix = paths
                                .and_then(|p| p.get(name))
                                .and_then(Value::as_str)
                                .map(|p| format!(" ({p})"))
                                .unwrap_or_default();
                            if active {
                                println!("  ✓ {name:<9} connected{path_suffix}");
                            } else if let Some(wired) =
                                mismatches.and_then(|m| m.get(name)).and_then(Value::as_str)
                            {
                                println!(
                                    "  ! {name:<9} points to http://{wired} (gateway is on http://{addr}){path_suffix}"
                                );
                            } else if let Some(c) =
                                data.get("client_conflicts").and_then(|c| c.get(name))
                            {
                                let conflict = c["state"] == "conflict";
                                println!(
                                    "  {} {name:<9} {} since connect: {}{path_suffix}",
                                    if conflict { "✗" } else { "!" },
                                    if conflict { "conflict" } else { "modified" },
                                    c["message"].as_str().unwrap_or_default()
                                );
                            } else {
                                println!("  ✗ {name:<9} not connected");
                            }
                        }
                    }
                }
                if let Some(notices) = data.get("client_notices").and_then(Value::as_array) {
                    for notice in notices.iter().filter_map(Value::as_str) {
                        println!("  {notice}");
                    }
                }
                if mismatches.is_some_and(|m| !m.is_empty()) {
                    println!(
                        "  Hint: re-bind mismatched client(s) to http://{addr} (e.g. `MAGPIE_RUST_LISTEN={addr} magpie-rust claude <provider/model>`) or restart the gateway on their port."
                    );
                } else if let Some(target) =
                    reg_for_share.as_ref().and_then(clients::first_bind_target)
                    && data["clients"]
                        .as_object()
                        .is_some_and(|c| !c.values().any(|v| v.as_bool() == Some(true)))
                {
                    // Same one-line next step `doctor` gives when a provider exists
                    // but no client is connected. Text output only; JSON is unchanged.
                    println!("  Next: {}", clients::bind_hint(&target));
                }
            }
        }
        Command::Up {
            listen,
            upstream_proxy,
        } => {
            if (!addr.ip().is_loopback() && !share_enabled) || addr.port() == 0 {
                return Err(
                    "up requires a fixed loopback listen address (or enable LAN sharing with `magpie-rust share on --listen 0.0.0.0:8787`)."
                        .into(),
                );
            }
            let _ = cleanup_stale_live_gateways_for_lease(&lease);
            let own_lock_held = is_running_lock_held(&path);
            if let Some(data) = status {
                if is_own_managed_status(&lease, probe_addr, &data) {
                    println!("Already running http://{addr} PID {}", data["pid"]);
                    let daemon_ver = resolve_running_daemon_version(&path, Some(&data));
                    if is_version_mismatch(daemon_ver.as_deref(), CLI_VERSION) {
                        println!(
                            "⚠ {}",
                            format_version_mismatch_warning(daemon_ver.as_deref(), CLI_VERSION)
                        );
                    }
                    return Ok(());
                }
                return Err(rt
                    .block_on(port_conflict(
                        addr,
                        ListenCommand::Up {
                            share: share_enabled,
                        },
                    ))
                    .into());
            }
            if let Some(info) = rt.block_on(managed_gateway_info(addr, effective_share)) {
                println!("Already running http://{addr} PID {}", info.pid);
                if info.version_mismatch {
                    println!(
                        "⚠ {}",
                        format_version_mismatch_warning(
                            info.daemon_version.as_deref(),
                            CLI_VERSION
                        )
                    );
                }
                return Ok(());
            }
            if probe_addr.ip().is_loopback()
                && let Some((fg_pid, _)) = find_locked_live_endpoint_for_addr(&lease, probe_addr)
            {
                let suggestion = listen_suggestion(
                    addr,
                    ListenCommand::Up {
                        share: share_enabled,
                    },
                );
                return Err(format!(
                    "{addr} is already in use by a foreground Magpie-Rust gateway (PID {fg_pid}, not managed by up/down). Stop it in its terminal, or {suggestion} for this home."
                )
                .into());
            }
            if own_lock_held {
                let detail = managed_listen.map_or_else(
                    || {
                        "existing gateway lease found. Wait for it to finish draining or run `magpie-rust down` before restarting with `magpie-rust up`.".to_owned()
                    },
                    |active| {
                        format!(
                            "existing gateway lease found (running on http://{active}). Run `magpie-rust down` before restarting with `magpie-rust up`."
                        )
                    },
                );
                return Err(detail.into());
            }
            if path.exists() {
                // Previous gateway died abruptly (e.g. SIGKILL / crash) and released its OS
                // `.running` lock, leaving a stale `.pid` lease behind. Clean it up so `up` recovers.
                let _ = fs::remove_file(&path);
                let _ = fs::remove_file(&lease.listen);
                let _ = fs::remove_file(&lease.version);
                let _ = fs::remove_file(&lease.running);
            }
            let log_path = lease.log.clone();
            let config_path = setup::config_path().ok_or("missing config path")?;
            let log = open_log_file(&log_path, &config_path)?;
            let log_start = log.metadata().map(|m| m.len()).unwrap_or(0);
            let probe_http = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_millis(200))
                .timeout(Duration::from_millis(500))
                .build()?;
            let mut child = Process::new(env::current_exe()?);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                child.process_group(0);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                isolate_pipes()?;
                child.creation_flags(0x08000000); // CREATE_NO_WINDOW
            }
            child.arg("serve");
            if let Some(listen_addr) = listen {
                child.arg("--listen").arg(listen_addr.to_string());
            }
            // Pass upstream proxy via env var (never CLI argv) so credentials never appear in ps.
            if let Some(ref proxy) = upstream_proxy {
                if let Some(val) = proxy.persist_value() {
                    child.env(crate::upstream_proxy::ENV_VAR, val);
                } else {
                    child.env_remove(crate::upstream_proxy::ENV_VAR);
                    child.arg("--upstream-proxy").arg("off");
                }
            }
            child
                .env(LEASE, &path)
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log);
            write_lease_file(&lease.listen, addr.to_string().as_bytes())?;
            if let Err(e) = write_lease_file(&lease.version, CLI_VERSION.as_bytes()) {
                let _ = fs::remove_file(&lease.listen);
                return Err(e.into());
            }
            let child = match child.spawn() {
                Ok(child) => child,
                Err(e) => {
                    let _ = fs::remove_file(&lease.listen);
                    let _ = fs::remove_file(&lease.version);
                    return Err(e.into());
                }
            };
            let id = child.id();
            let pid_str = id.to_string();
            let mut starting = StartingGateway {
                child,
                lease: &lease,
                ready: false,
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut child_exit: Option<ExitStatus> = None;
            let mut saw_healthz_200 = false;
            while std::time::Instant::now() < deadline {
                if let Some(status) = starting.child.try_wait()? {
                    child_exit = Some(status);
                    break;
                }
                let health_ok = rt
                    .block_on(
                        probe_http
                            .get(format!("http://{probe_addr}/healthz"))
                            .send(),
                    )
                    .is_ok_and(|r| r.status() == 200);
                if health_ok {
                    saw_healthz_200 = true;
                    let lease_ready = is_running_lock_held(&path)
                        && fs::read_to_string(&path)
                            .ok()
                            .is_some_and(|s| s.trim() == pid_str);
                    if lease_ready && (require_local || inspect().is_some_and(|s| s["pid"] == id)) {
                        if persist_upstream_proxy
                            && let Some(ref proxy) = upstream_proxy
                            && let Ok(mut reg) = crate::registry::load()
                        {
                            let desired = proxy.persist_value();
                            if reg.upstream_proxy != desired {
                                reg.upstream_proxy = desired;
                                crate::registry::save(&reg)?;
                            }
                        }
                        starting.ready = true;
                        println!("Running http://{addr} PID {id}");
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            let detail = format_startup_failure_detail(
                &log_path,
                read_startup_error(&log_path, log_start),
                child_exit,
                probe_addr,
                saw_healthz_200,
            );
            return Err(io::Error::other(detail).into());
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        LeaseCheck, ListenCommand, PreDownFlush, check_lease_state, derive_lease_paths_from_config,
        evaluate_shutdown_result, extract_startup_error, format_startup_failure_detail,
        format_unverified_down_error, format_version_mismatch_warning, is_own_managed_status,
        is_recognized_gateway_status, is_version_mismatch, open_existing_running_lock, port_hint,
        record_shutdown_result, resolve_active_lease_from, suggest_free_listen,
    };
    use serde_json::json;
    use std::{ffi::OsStr, fs, io, net::SocketAddr, path::Path};

    /// Binds two adjacent loopback ports, returning both listeners.
    fn bind_adjacent_pair() -> (std::net::TcpListener, std::net::TcpListener) {
        for _ in 0..64 {
            let first = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = first.local_addr().unwrap().port();
            let Some(next) = port.checked_add(1) else {
                continue;
            };
            if let Ok(second) = std::net::TcpListener::bind(("127.0.0.1", next)) {
                return (first, second);
            }
        }
        panic!("no adjacent pair of free loopback ports");
    }

    fn quoted(addr: SocketAddr) -> String {
        if cfg!(windows) {
            addr.to_string()
        } else {
            format!("'{addr}'")
        }
    }

    #[test]
    fn port_hint_names_a_command_that_accepts_the_address() {
        let loopback: SocketAddr = "127.0.0.1:8787".parse().unwrap();
        let all: SocketAddr = "0.0.0.0:8787".parse().unwrap();
        let up = ListenCommand::Up { share: false };
        let shared_up = ListenCommand::Up { share: true };
        assert_eq!(up.name_for(loopback), "up");
        assert_eq!(up.name_for(all), "serve");
        assert_eq!(shared_up.name_for(all), "up");
        assert_eq!(ListenCommand::Serve.name_for(loopback), "serve");
        assert_eq!(ListenCommand::Serve.name_for(all), "serve");
    }

    #[test]
    fn port_hint_skips_a_busy_next_port() {
        let (busy, busy_next) = bind_adjacent_pair();
        let addr = busy.local_addr().unwrap();
        let next = busy_next.local_addr().unwrap();
        let free = suggest_free_listen(addr).expect("a nearby free port");
        assert_eq!(free.ip(), addr.ip());
        assert!(free.port() > next.port(), "{free} must skip {next}");
        assert!(std::net::TcpListener::bind(free).is_ok());
        let hint = port_hint(addr, ListenCommand::Up { share: false });
        assert!(hint.contains("lsof") || hint.contains("netstat"), "{hint}");
        assert!(!hint.contains(&next.to_string()), "{hint}");
        assert!(
            hint.contains(&format!("magpie-rust up --listen {}`", quoted(free))),
            "{hint}"
        );
    }

    #[test]
    fn port_hint_keeps_the_requested_host() {
        let busy = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let addr = busy.local_addr().unwrap();
        let free = suggest_free_listen(addr).expect("a nearby free port");
        assert_eq!(free.ip(), addr.ip());
        if let Ok(v6) = std::net::TcpListener::bind("[::1]:0") {
            let addr = v6.local_addr().unwrap();
            let free = suggest_free_listen(addr).expect("a nearby free port");
            assert!(free.is_ipv6(), "{free}");
            let hint = port_hint(addr, ListenCommand::Serve);
            assert!(
                hint.contains(&format!("magpie-rust serve --listen {}`", quoted(free))),
                "{hint}"
            );
        }
    }

    #[test]
    fn port_hint_gives_no_number_when_nothing_nearby_is_free() {
        let addr: SocketAddr = "127.0.0.1:65535".parse().unwrap();
        assert_eq!(suggest_free_listen(addr), None);
        let hint = port_hint(addr, ListenCommand::Up { share: false });
        assert!(hint.contains("lsof") || hint.contains("netstat"), "{hint}");
        assert!(hint.contains("choose another free port"), "{hint}");
        assert!(!hint.contains("127.0.0.1:"), "{hint}");
    }

    #[test]
    fn shutdown_result_roundtrip_handles_ok_failure_legacy_empty_and_mismatched_pid() {
        let dir = tempfile::tempdir().unwrap();
        let running = dir.path().join("magpie-rust.running");
        let mut file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(&running)
            .unwrap();
        let my_pid = std::process::id();

        // 1. Empty `.running` (older pre-fix daemon) is treated as compatible success.
        assert!(evaluate_shutdown_result(&mut file, my_pid).is_ok());

        // 2. Persisted outcome succeeds and clears `.running`.
        let ok_outcome = crate::ledger::FlushOutcome::for_test(
            crate::ledger::FlushStatus::Persisted,
            0,
            false,
            false,
            0,
        );
        record_shutdown_result(Some(&mut file), &ok_outcome);
        assert!(evaluate_shutdown_result(&mut file, my_pid).is_ok());
        assert_eq!(fs::read_to_string(&running).unwrap(), "");

        // 3. Failed PendingRetry outcome returns sanitized non-OK error with counts.
        let fail_outcome = crate::ledger::FlushOutcome::for_test(
            crate::ledger::FlushStatus::PendingRetry,
            2,
            true,
            false,
            0,
        );
        record_shutdown_result(Some(&mut file), &fail_outcome);
        let err = evaluate_shutdown_result(&mut file, my_pid).unwrap_err();
        assert!(err.contains("status=pending_retry"), "{err}");
        assert!(err.contains("pending_events=2"), "{err}");
        assert!(err.contains("state_dirty=true"), "{err}");
        assert!(err.contains("dropped_events=0"), "{err}");
        assert!(
            !err.contains(&dir.path().display().to_string()),
            "must not leak paths: {err}"
        );

        // 4. Stale record from a different PID is ignored safely.
        record_shutdown_result(Some(&mut file), &fail_outcome);
        let other_pid = my_pid.wrapping_add(1);
        assert!(evaluate_shutdown_result(&mut file, other_pid).is_ok());

        // 5. Unreadable non-empty `.running` fails safely rather than claiming success.
        fs::write(&running, "corrupted-non-json").unwrap();
        let corrupt_err = evaluate_shutdown_result(&mut file, my_pid).unwrap_err();
        assert!(corrupt_err.contains("unreadable"), "{corrupt_err}");

        // 6. Missing `.running` must return Ok(None) without creating a new empty file,
        //    and unverified down errors surface both unknown outcome and pre-flush failure counts.
        let missing = dir.path().join("missing.running");
        assert!(open_existing_running_lock(&missing).unwrap().is_none());
        assert!(!missing.exists(), "must not create missing .running file");
        let err_with_flush = format_unverified_down_error(
            my_pid,
            "missing",
            Some(PreDownFlush {
                status: "pending_retry".into(),
                persisted: false,
                pending_events: 1,
                state_dirty: true,
                dropped_events: 0,
            }),
        );
        assert!(
            err_with_flush.contains("missing")
                && err_with_flush.contains("unknown")
                && err_with_flush.contains("pending_events=1"),
            "{err_with_flush}"
        );
        let err_replaced = format_unverified_down_error(my_pid, "replaced", None);
        assert!(
            err_replaced.contains("replaced") && err_replaced.contains("unknown"),
            "{err_replaced}"
        );
    }

    #[test]
    fn recognized_gateway_status_blocks_cross_port_pid_and_empty_ledger_while_keeping_valid_instances()
     {
        use fs2::FileExt;

        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("magpie-rust.env");
        let lease = derive_lease_paths_from_config(&cfg).unwrap();
        let addr_a: SocketAddr = "127.0.0.1:18781".parse().unwrap();
        let addr_b: SocketAddr = "127.0.0.1:18782".parse().unwrap();

        // 1. Unleased empty-ledger spoof (`totals: {}`, `state_path: null`) must be rejected.
        let empty_ledger_spoof = json!({
            "pid": 42,
            "upstreams": [],
            "usage_ledger": { "totals": {}, "state_path": null }
        });
        assert!(!is_recognized_gateway_status(
            &lease,
            addr_b,
            &empty_ledger_spoof
        ));

        // 2. Unleased external spoof matching this HOME's `state_path` and core fields
        //    must STILL be rejected without an OS-locked lease or `live-gateways/` lock.
        let state_path = dir.path().join("usage-state.json");
        let forged_unleased = json!({
            "pid": 77,
            "upstreams": [],
            "failover_count": 0,
            "recent_requests": [],
            "usage_ledger": {
                "totals": { "requests": 3 },
                "state_path": state_path.display().to_string()
            }
        });
        assert!(!is_recognized_gateway_status(
            &lease,
            addr_b,
            &forged_unleased
        ));

        // 3. Managed lease on port A with `.listen` = A matches A, rejects port B even with same PID!
        fs::write(&lease.pid, "4242").unwrap();
        fs::write(&lease.listen, addr_a.to_string()).unwrap();
        let run_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lease.running)
            .unwrap();
        run_lock.try_lock_exclusive().unwrap();
        let same_pid_stub = json!({ "pid": 4242, "upstreams": [] });
        assert!(is_own_managed_status(&lease, addr_a, &same_pid_stub));
        assert!(!is_own_managed_status(&lease, addr_b, &same_pid_stub));
        assert!(!is_recognized_gateway_status(
            &lease,
            addr_b,
            &same_pid_stub
        ));

        // 4. Missing `.listen` WITHOUT OS-locked `live-gateways/` must NOT match either port,
        //    preventing cross-port PID spoofing when `.listen` is removed.
        fs::remove_file(&lease.listen).unwrap();
        assert!(!is_own_managed_status(&lease, addr_a, &same_pid_stub));
        assert!(!is_own_managed_status(&lease, addr_b, &same_pid_stub));

        // With OS-locked `live-gateways/<pid>-<portA>`, port A is verified while port B stays rejected.
        let live_dir = dir.path().join("live-gateways");
        fs::create_dir_all(&live_dir).unwrap();
        let managed_stem = format!("4242-{}", addr_a.port());
        fs::write(
            live_dir.join(format!("{managed_stem}.json")),
            json!({"pid": 4242, "address": addr_a.to_string(), "token": "tok-a"}).to_string(),
        )
        .unwrap();
        let managed_live_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(live_dir.join(format!("{managed_stem}.lock")))
            .unwrap();
        managed_live_lock.try_lock_exclusive().unwrap();
        assert!(is_own_managed_status(&lease, addr_a, &same_pid_stub));
        assert!(!is_own_managed_status(&lease, addr_b, &same_pid_stub));
        drop(managed_live_lock);
        drop(run_lock);
        fs::remove_file(&lease.pid).unwrap();
        fs::remove_file(&lease.running).unwrap();

        // 5. OS-locked `live-gateways/<pid>-<port>` matches exact `(pid, port)` and rejects wrong port.
        let stem = format!("8888-{}", addr_a.port());
        fs::write(
            live_dir.join(format!("{stem}.json")),
            json!({"pid": 8888, "address": addr_a.to_string(), "token": "tok"}).to_string(),
        )
        .unwrap();
        let live_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(live_dir.join(format!("{stem}.lock")))
            .unwrap();
        live_lock.try_lock_exclusive().unwrap();
        let minimal_live = json!({ "pid": 8888, "upstreams": [] });
        assert!(is_recognized_gateway_status(&lease, addr_a, &minimal_live));
        assert!(!is_recognized_gateway_status(&lease, addr_b, &minimal_live));
        drop(live_lock);
        assert!(!is_recognized_gateway_status(&lease, addr_a, &minimal_live));
    }

    #[test]
    fn derive_lease_paths_rejects_relative_traversal_reserved_extensions_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("magpie-rust.env");
        let ok = derive_lease_paths_from_config(&cfg).unwrap();
        assert_eq!(ok.pid, dir.path().join("magpie-rust.pid"));
        assert_eq!(ok.running, dir.path().join("magpie-rust.running"));
        assert_eq!(ok.listen, dir.path().join("magpie-rust.listen"));
        assert_eq!(ok.version, dir.path().join("magpie-rust.version"));

        // Relative and traversal paths must be rejected.
        assert!(derive_lease_paths_from_config(Path::new("magpie-rust.env")).is_err());
        assert!(
            derive_lease_paths_from_config(&dir.path().join("..").join("magpie-rust.env")).is_err()
        );

        // Custom config files whose extension collides with any lease file must be rejected.
        for ext in ["pid", "PID", "running", "listen", "version", "lock", "log"] {
            let colliding = dir.path().join(format!("custom.{ext}"));
            assert!(
                derive_lease_paths_from_config(&colliding).is_err(),
                "expected collision error for .{ext}"
            );
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            fs::write(&cfg, "MAGPIE_RUST_MAX_ATTEMPTS=3\n").unwrap();
            let pid_link = dir.path().join("magpie-rust.pid");
            symlink(&cfg, &pid_link).unwrap();
            assert!(derive_lease_paths_from_config(&cfg).is_err());
            fs::remove_file(&pid_link).unwrap();

            let link_dir = dir.path().join("link-dir");
            let real_dir = dir.path().join("real-dir");
            fs::create_dir_all(&real_dir).unwrap();
            symlink(&real_dir, &link_dir).unwrap();
            assert!(derive_lease_paths_from_config(&link_dir.join("magpie-rust.env")).is_err());
        }
    }

    #[test]
    fn resolve_active_lease_rejects_mismatched_config_overwrite_and_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("magpie-rust.env");
        let expected_pid = dir.path().join("magpie-rust.pid");

        // Unset lease env -> standalone serve (Ok(None)).
        assert_eq!(resolve_active_lease_from(None, Some(&cfg)).unwrap(), None);

        // Pointing lease env at magpie-rust.env must be rejected before any write.
        assert!(resolve_active_lease_from(Some(cfg.as_os_str()), Some(&cfg)).is_err());

        // Empty, relative, and traversal lease paths must be rejected.
        assert!(resolve_active_lease_from(Some(OsStr::new("")), Some(&cfg)).is_err());
        assert!(
            resolve_active_lease_from(Some(OsStr::new("magpie-rust.pid")), Some(&cfg)).is_err()
        );
        let traversal = dir.path().join("..").join("magpie-rust.pid");
        assert!(resolve_active_lease_from(Some(traversal.as_os_str()), Some(&cfg)).is_err());

        // Exact matching derived PID lease succeeds and returns derived LeasePaths.
        let lease = resolve_active_lease_from(Some(expected_pid.as_os_str()), Some(&cfg))
            .unwrap()
            .unwrap();
        assert_eq!(lease.pid, expected_pid);

        // Hardlinked log or pid file targeting magpie-rust.env must be rejected.
        fs::write(&cfg, "MAGPIE_RUST_MAX_ATTEMPTS=3\n").unwrap();
        let log_hardlink = dir.path().join("magpie-rust.log");
        fs::hard_link(&cfg, &log_hardlink).unwrap();
        assert!(derive_lease_paths_from_config(&cfg).is_err());
        fs::remove_file(&log_hardlink).unwrap();
    }

    #[test]
    fn extract_startup_error_surfaces_clap_error_instead_of_help_hint() {
        let log = "\nerror: invalid value 'bogus' for '--shared-idempotency'\n  [possible values: true, false, 1, 0, yes, no]\n\nFor more information, try '--help'.\n";
        let extracted = extract_startup_error(log).unwrap();
        assert!(extracted.contains("invalid value 'bogus'"), "{extracted}");
        assert!(extracted.contains("--shared-idempotency"), "{extracted}");
        assert!(!extracted.contains("For more information"), "{extracted}");
    }

    #[test]
    fn extract_startup_error_preserves_runtime_error_and_skips_json() {
        let log = "{\"event\":\"starting\"}\nmagpie-rust: 127.0.0.1:8787 is already in use\n";
        assert_eq!(
            extract_startup_error(log).as_deref(),
            Some("127.0.0.1:8787 is already in use")
        );
    }

    #[test]
    fn check_lease_state_distinguishes_active_released_and_transient_errors() {
        assert_eq!(
            check_lease_state(Ok("12345\n".into()), "12345"),
            LeaseCheck::Active
        );
        assert_eq!(
            check_lease_state(Ok("99999".into()), "12345"),
            LeaseCheck::Released
        );
        assert_eq!(
            check_lease_state(Err(io::Error::from(io::ErrorKind::NotFound)), "12345"),
            LeaseCheck::Released
        );
        assert_eq!(
            check_lease_state(
                Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                "12345"
            ),
            LeaseCheck::TransientError
        );
    }

    #[test]
    fn format_startup_failure_detail_includes_sanitized_cause_when_log_empty() {
        let log_path = Path::new("/tmp/magpie-rust.log");
        let addr: SocketAddr = "127.0.0.1:18787".parse().unwrap();

        let from_log = format_startup_failure_detail(
            log_path,
            Some("127.0.0.1:18787 is already in use".into()),
            None,
            addr,
            false,
        );
        assert_eq!(
            from_log,
            "127.0.0.1:18787 is already in use (log: /tmp/magpie-rust.log)"
        );

        let timeout_detail = format_startup_failure_detail(log_path, None, None, addr, false);
        assert!(
            timeout_detail.contains("gateway failed to start"),
            "{timeout_detail}"
        );
        assert!(
            timeout_detail.contains(
                "timed out waiting for readiness on http://127.0.0.1:18787; healthz_ok=false"
            ),
            "{timeout_detail}"
        );
        assert!(
            timeout_detail.contains("/tmp/magpie-rust.log"),
            "{timeout_detail}"
        );
    }

    #[test]
    fn version_mismatch_handles_missing_same_and_different_versions() {
        assert!(is_version_mismatch(None, "0.12.7"));
        assert!(is_version_mismatch(Some(""), "0.12.7"));
        assert!(!is_version_mismatch(Some("0.12.7"), "0.12.7"));
        assert!(!is_version_mismatch(Some("v0.12.7"), "0.12.7"));
        assert!(is_version_mismatch(Some("0.12.6"), "0.12.7"));

        let old_msg = format_version_mismatch_warning(Some("0.12.6"), "0.12.7");
        assert!(old_msg.contains("v0.12.6") && old_msg.contains("v0.12.7"));
        assert!(old_msg.contains("magpie-rust down && magpie-rust up"));

        let unknown_msg = format_version_mismatch_warning(None, "0.12.7");
        assert!(unknown_msg.contains("unknown (older release)") && unknown_msg.contains("v0.12.7"));
        assert!(unknown_msg.contains("magpie-rust down && magpie-rust up"));
    }

    #[test]
    fn parse_live_gateway_stem_validates_strict_pid_port_format() {
        use super::parse_live_gateway_stem;

        assert_eq!(parse_live_gateway_stem("12345-18424"), Some((12345, 18424)));
        assert_eq!(parse_live_gateway_stem("1-80"), Some((1, 80)));
        assert_eq!(parse_live_gateway_stem("0-18424"), None);
        assert_eq!(parse_live_gateway_stem("12345-0"), None);
        assert_eq!(parse_live_gateway_stem("00123-18424"), None);
        assert_eq!(parse_live_gateway_stem("12345-08787"), None);
        assert_eq!(parse_live_gateway_stem("notes"), None);
        assert_eq!(parse_live_gateway_stem("foo-bar"), None);
        assert_eq!(parse_live_gateway_stem("12345-70000"), None);
        assert_eq!(parse_live_gateway_stem(".tmp12345"), None);
    }

    #[test]
    fn cleanup_stale_live_gateways_removes_unlocked_stale_and_preserves_locked_and_unrelated() {
        use super::{StaleCleanupReport, cleanup_stale_live_gateways_in};
        use fs2::FileExt;

        let dir = tempfile::tempdir().unwrap();
        let live_dir = dir.path().join("live-gateways");
        fs::create_dir_all(&live_dir).unwrap();

        // 1. Unlocked stale pair with dead PID -> removed.
        let dead_json = live_dir.join("999999991-18424.json");
        let dead_lock = live_dir.join("999999991-18424.lock");
        fs::write(
            &dead_json,
            json!({"pid": 999999991, "address": "127.0.0.1:18424", "token": "mgp_stale"})
                .to_string(),
        )
        .unwrap();
        fs::write(&dead_lock, b"").unwrap();

        // 2. Unlocked stale pair whose PID is reused by a non-gateway process (this test runner) -> removed.
        let reused_pid = std::process::id();
        let reused_json = live_dir.join(format!("{reused_pid}-18425.json"));
        let reused_lock = live_dir.join(format!("{reused_pid}-18425.lock"));
        fs::write(
            &reused_json,
            json!({"pid": reused_pid, "address": "127.0.0.1:18425", "token": "mgp_reused"})
                .to_string(),
        )
        .unwrap();
        fs::write(&reused_lock, b"").unwrap();

        // 3. Orphan unlocked .lock with dead PID -> removed.
        let orphan_lock = live_dir.join("999999992-18426.lock");
        fs::write(&orphan_lock, b"").unwrap();

        // 4. Orphan .json without .lock and dead PID -> removed.
        let orphan_json = live_dir.join("999999993-18427.json");
        fs::write(
            &orphan_json,
            json!({"pid": 999999993, "address": "127.0.0.1:18427", "token": "mgp_orphan"})
                .to_string(),
        )
        .unwrap();

        // 5. Actively locked entry -> MUST NOT be removed even with a non-existent PID
        //    (proves lock-held check takes priority over PID check).
        let live_json = live_dir.join("999999994-18428.json");
        let live_lock_path = live_dir.join("999999994-18428.lock");
        fs::write(
            &live_json,
            json!({"pid": 999999994, "address": "127.0.0.1:18428", "token": "mgp_live"})
                .to_string(),
        )
        .unwrap();
        let live_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&live_lock_path)
            .unwrap();
        live_lock.try_lock_exclusive().unwrap();

        // 6. Unrelated files & subdirectory -> MUST NOT be touched.
        let unrelated_txt = live_dir.join("notes.txt");
        let unrelated_json = live_dir.join("custom.json");
        let unrelated_lock = live_dir.join("other.lock");
        let unrelated_dir = live_dir.join("subdir");
        fs::write(&unrelated_txt, "keep").unwrap();
        fs::write(&unrelated_json, "{}").unwrap();
        fs::write(&unrelated_lock, "").unwrap();
        fs::create_dir_all(&unrelated_dir).unwrap();

        let cleaned = cleanup_stale_live_gateways_in(dir.path());
        assert_eq!(cleaned, 4, "expected 4 stale entries removed");

        assert!(!dead_json.exists() && !dead_lock.exists());
        assert!(!reused_json.exists() && !reused_lock.exists());
        assert!(!orphan_lock.exists());
        assert!(!orphan_json.exists());

        assert!(live_json.exists() && live_lock_path.exists());
        assert!(unrelated_txt.exists());
        assert!(unrelated_json.exists());
        assert!(unrelated_lock.exists());
        assert!(unrelated_dir.is_dir());

        // Second pass cleans nothing while the live lock is still held.
        assert_eq!(cleanup_stale_live_gateways_in(dir.path()), 0);
        drop(live_lock);

        // Once lock is released, the dead-PID entry is cleaned.
        assert_eq!(cleanup_stale_live_gateways_in(dir.path()), 1);
        assert!(!live_json.exists() && !live_lock_path.exists());

        assert_eq!(
            StaleCleanupReport {
                live_gateways_removed: 1,
                lease_files_removed: true
            }
            .notice()
            .as_deref(),
            Some("Cleaned 1 stale live-gateway entry and stale lease files.")
        );
        assert_eq!(StaleCleanupReport::default().notice(), None);
    }

    #[test]
    fn cleanup_stale_managed_lease_preserves_active_and_removes_stale() {
        use super::cleanup_stale_managed_lease;
        use fs2::FileExt;

        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("magpie-rust.env");
        let lease = derive_lease_paths_from_config(&cfg).unwrap();

        // Active `.running` lock -> lease files must be preserved.
        fs::write(&lease.pid, "999999991").unwrap();
        fs::write(&lease.listen, "127.0.0.1:18424").unwrap();
        fs::write(&lease.version, "0.14.2").unwrap();
        let run_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lease.running)
            .unwrap();
        run_lock.try_lock_exclusive().unwrap();
        assert!(!cleanup_stale_managed_lease(&lease));
        assert!(lease.pid.exists() && lease.listen.exists() && lease.version.exists());

        // Release `.running`, but keep a locked live-gateway entry for the same PID -> still preserved.
        drop(run_lock);
        let live_dir = dir.path().join("live-gateways");
        fs::create_dir_all(&live_dir).unwrap();
        fs::write(
            live_dir.join("999999991-18424.json"),
            json!({"pid": 999999991, "address": "127.0.0.1:18424", "token": "mgp_live"})
                .to_string(),
        )
        .unwrap();
        let gw_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(live_dir.join("999999991-18424.lock"))
            .unwrap();
        gw_lock.try_lock_exclusive().unwrap();
        assert!(!cleanup_stale_managed_lease(&lease));
        assert!(lease.pid.exists());

        // Release live-gateway lock -> stale lease files are now cleaned.
        drop(gw_lock);
        assert!(cleanup_stale_managed_lease(&lease));
        assert!(!lease.pid.exists());
        assert!(!lease.listen.exists());
        assert!(!lease.version.exists());
        assert!(!lease.running.exists());
    }

    #[cfg(unix)]
    #[test]
    fn is_running_lock_held_works_under_readonly_permissions() {
        use super::is_running_lock_held;
        use fs2::FileExt;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let cfg = dir.path().join("magpie-rust.env");
        let lease = derive_lease_paths_from_config(&cfg).unwrap();
        let run_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lease.running)
            .unwrap();
        run_lock.try_lock_exclusive().unwrap();

        fs::set_permissions(&lease.running, fs::Permissions::from_mode(0o555)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        // While exclusive lock is held, read-only fallback must still detect it.
        assert!(is_running_lock_held(&lease.pid));

        // Once lock is dropped, read-only fallback must accurately report false.
        drop(run_lock);
        assert!(!is_running_lock_held(&lease.pid));

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&lease.running, fs::Permissions::from_mode(0o644)).unwrap();
    }
}
