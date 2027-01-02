use std::{
    error::Error,
    fmt, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// Writes a single line to stderr in one buffered write without panicking on
/// `ENOSPC`, `EPIPE`, or other I/O errors.
#[allow(dead_code)]
pub(crate) fn write_stderr_line(msg: impl fmt::Display) {
    use std::fmt::Write as _;
    let mut buf = String::with_capacity(256);
    let _ = writeln!(buf, "{msg}");
    let mut stderr = io::stderr().lock();
    let _ = stderr.write_all(buf.as_bytes());
}

/// Serializes a JSON log record into a single contiguous buffer and writes it
/// atomically to stderr with a trailing newline, avoiding intermediate
/// `serde_json::Value` trees and per-token unbuffered `write(2)` syscalls.
#[allow(dead_code)]
pub(crate) fn write_stderr_json<T: serde::Serialize>(val: &T) {
    let mut buf = Vec::with_capacity(256);
    if serde_json::to_writer(&mut buf, val).is_ok() {
        buf.push(b'\n');
        let mut stderr = io::stderr().lock();
        let _ = stderr.write_all(&buf);
    }
}

/// Extracts the underlying OS error from `tempfile`'s `PathError`-wrapped `io::Error`
/// so user-facing errors report only the target path and OS error, never `.tmp*` paths.
#[allow(dead_code)]
pub(crate) fn strip_temp_path(err: &io::Error) -> io::Error {
    if let Some(code) = err.raw_os_error() {
        return io::Error::from_raw_os_error(code);
    }
    let mut cur = err.get_ref().map(|e| e as &(dyn Error + 'static));
    while let Some(src) = cur {
        if let Some(io_err) = src.downcast_ref::<io::Error>()
            && let Some(code) = io_err.raw_os_error()
        {
            return io::Error::from_raw_os_error(code);
        }
        cur = src.source();
    }
    let msg = err.to_string();
    if let Some((head, _)) = msg.rsplit_once(" at path \"") {
        return io::Error::new(err.kind(), head.to_owned());
    }
    io::Error::new(err.kind(), msg)
}

/// Formats storage exhaustion errors consistently, including wrapped OS errors.
/// The supplied path is included when the caller knows which file was affected.
#[allow(dead_code)]
pub(crate) fn storage_full_message(
    err: &(dyn Error + 'static),
    path: Option<&Path>,
) -> Option<String> {
    let mut current = Some(err);
    while let Some(source) = current {
        if let Some(ioe) = source
            .downcast_ref::<io::Error>()
            .filter(|e| is_storage_full_io_error(e))
        {
            let problem = if ioe.kind() == io::ErrorKind::FileTooLarge {
                "file too large / file size limit reached"
            } else {
                "disk full / no space left on device"
            };
            let location = path
                .map(|p| format!(" at {}", p.display()))
                .unwrap_or_default();
            return Some(format!(
                "{problem}{location}. Free disk space or select a home on another volume with MAGPIE_RUST_HOME or --home."
            ));
        }
        current = source.source();
    }
    None
}

#[allow(dead_code)] // The desktop crate includes only a subset of this module.
pub(crate) fn permission_hint(err: &io::Error) -> &'static str {
    match err.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            ". Check write permissions on the file and its parent directory, or select a writable home with --home or MAGPIE_RUST_HOME."
        }
        _ => "",
    }
}

#[allow(dead_code)] // The desktop crate includes only a subset of this module.
pub(crate) fn display_io_error(err: &io::Error, path: &Path) -> String {
    storage_full_message(err, Some(path)).unwrap_or_else(|| {
        format!(
            "cannot write {}: {}{}",
            path.display(),
            strip_temp_path(err),
            permission_hint(err)
        )
    })
}

fn is_storage_full_io_error(ioe: &io::Error) -> bool {
    if matches!(
        ioe.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::FileTooLarge
    ) {
        return true;
    }
    match ioe.raw_os_error() {
        #[cfg(unix)]
        Some(28) => true,
        #[cfg(any(target_os = "linux", target_os = "android"))]
        Some(122) => true,
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))]
        Some(69) => true,
        #[cfg(windows)]
        Some(112 | 39) => true,
        _ => false,
    }
}

pub(crate) struct ResolvedFile {
    pub(crate) write_path: PathBuf,
    // The desktop crate only needs this flag when preserving Unix mode bits.
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) is_symlink: bool,
    pub(crate) exists: bool,
}

pub(crate) fn resolve_file(path: &Path) -> io::Result<ResolvedFile> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(ResolvedFile {
            write_path: path.to_path_buf(),
            is_symlink: false,
            exists: true,
        }),
        Ok(meta) if meta.file_type().is_symlink() => match fs::metadata(path) {
            Ok(target_meta) if target_meta.is_file() => {
                let canonical = fs::canonicalize(path)?;
                Ok(ResolvedFile {
                    write_path: canonical,
                    is_symlink: true,
                    exists: true,
                })
            }
            Ok(_) => Err(io::Error::other(format!(
                "symlink {} points to a non-file",
                path.display()
            ))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let target_desc = fs::read_link(path)
                    .map(|t| format!(" -> {}", t.display()))
                    .unwrap_or_default();
                Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "dangling symlink {}{} (target does not exist)",
                        path.display(),
                        target_desc
                    ),
                ))
            }
            Err(e) => Err(io::Error::new(
                e.kind(),
                format!("cannot resolve symlink {}: {e}", path.display()),
            )),
        },
        Ok(_) => Err(io::Error::other("refusing a non-file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(ResolvedFile {
            write_path: path.to_path_buf(),
            is_symlink: false,
            exists: false,
        }),
        Err(e) => Err(e),
    }
}

pub(crate) fn ensure_writable(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("refusing a symlink or non-file"));
    }
    if meta.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} is read-only", path.display()),
        ));
    }
    // A rename only checks the directory. Probe the file itself without truncating it.
    #[cfg(windows)]
    {
        let mut attempt = 0usize;
        loop {
            match fs::OpenOptions::new().write(true).open(path) {
                Ok(_) => return Ok(()),
                Err(err) => {
                    let transient = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32));
                    let readonly = fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
                    if attempt < 15 && transient && !readonly {
                        let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                        attempt += 1;
                        continue;
                    }
                    return Err(io::Error::new(
                        err.kind(),
                        format!("{} is not writable: {err}", path.display()),
                    ));
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .map_err(|err| {
                io::Error::new(
                    err.kind(),
                    format!("{} is not writable: {err}", path.display()),
                )
            })?;
        Ok(())
    }
}

pub(crate) fn resolve_for_write(path: &Path) -> io::Result<ResolvedFile> {
    let resolved = resolve_file(path)?;
    if resolved.exists {
        ensure_writable(&resolved.write_path)?;
    }
    Ok(resolved)
}

/// Verifies that `dir` (or its nearest existing ancestor when `dir` does not yet
/// exist) allows creating and removing entries without leaving any files or
/// newly created directories behind.
#[allow(dead_code)]
pub(crate) fn preflight_dir_writable(dir: &Path) -> io::Result<()> {
    let mut probe_dir = dir;
    loop {
        match fs::metadata(probe_dir) {
            Ok(meta) if meta.is_dir() => break,
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "{} is not a directory",
                    probe_dir.display()
                )));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => match probe_dir.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => probe_dir = parent,
                _ => {
                    probe_dir = Path::new(".");
                    break;
                }
            },
            Err(e) => return Err(e),
        }
    }
    let _probe = tempfile::NamedTempFile::new_in(probe_dir).map_err(|e| strip_temp_path(&e))?;
    Ok(())
}

/// Verifies that `path` can be atomically replaced: the resolved target file
/// (if it exists) is writable, and its parent directory permits staging and
/// renaming a temporary replacement file.
#[allow(dead_code)]
pub(crate) fn preflight_atomic_write(path: &Path) -> io::Result<ResolvedFile> {
    let resolved = resolve_for_write(path)?;
    let dir = resolved.write_path.parent().unwrap_or(Path::new("."));
    preflight_dir_writable(dir)?;
    Ok(resolved)
}

/// Stage the replacement beside the final target. Keep the caller's mode policy
/// for ordinary files and preserve the target's permissions for linked files.
#[allow(dead_code)]
pub(crate) fn prepare_write(
    path: &Path,
    data: &[u8],
    mode: Option<u32>,
) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    prepare_write_with_link_policy(path, data, mode, || true)
}

/// Consult the caller only for links, before setting any staged permissions.
pub(crate) fn prepare_write_with_link_policy(
    path: &Path,
    data: &[u8],
    mode: Option<u32>,
    preserve_link_mode: impl FnOnce() -> bool,
) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    prepare_write_with(path, mode, preserve_link_mode, |tmp| tmp.write_all(data))
}

fn prepare_write_with(
    path: &Path,
    mode: Option<u32>,
    preserve_link_mode: impl FnOnce() -> bool,
    write: impl FnOnce(&mut tempfile::NamedTempFile) -> io::Result<()>,
) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    let resolved = resolve_for_write(path)?;
    let target = resolved.write_path;
    let dir = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| strip_temp_path(&e))?;
    write(&mut tmp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = if (resolved.is_symlink && preserve_link_mode())
            || (mode.is_none() && resolved.exists)
        {
            Some(fs::metadata(&target)?.permissions())
        } else {
            mode.map(|bits| fs::Permissions::from_mode(bits & 0o777))
        };
        if let Some(permissions) = permissions {
            tmp.as_file().set_permissions(permissions)?;
        }
    }
    #[cfg(not(unix))]
    let _ = (mode, preserve_link_mode);
    tmp.as_file().sync_all()?;
    Ok((tmp, target))
}

pub(crate) fn write_atomic(
    path: &Path,
    data: &[u8],
    new: bool,
    mode: Option<u32>,
) -> io::Result<()> {
    write_atomic_with(path, new, mode, |tmp| tmp.write_all(data))
}

pub(crate) fn write_atomic_with(
    path: &Path,
    new: bool,
    mode: Option<u32>,
    write: impl FnOnce(&mut tempfile::NamedTempFile) -> io::Result<()>,
) -> io::Result<()> {
    let (tmp, target) = prepare_write_with(path, mode, || true, write)?;
    if new {
        return tmp
            .persist_noclobber(path)
            .map(|_| ())
            .map_err(|e| strip_temp_path(&e.error));
    }
    #[cfg(windows)]
    {
        let mut tmp = tmp;
        let mut attempt = 0usize;
        loop {
            match tmp.persist(&target) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    let err = strip_temp_path(&e.error);
                    let transient = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32));
                    let readonly = fs::metadata(&target).is_ok_and(|m| m.permissions().readonly());
                    if attempt < 15 && transient && !readonly {
                        tmp = e.file;
                        let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                        attempt += 1;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        tmp.persist(target)
            .map(|_| ())
            .map_err(|e| strip_temp_path(&e.error))
    }
}

pub fn config_path() -> Option<PathBuf> {
    resolve(|key| {
        std::env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    })
}

#[allow(dead_code)]
pub fn config_path_in_config_dir(base: &Path) -> PathBuf {
    base.join("magpie-rust").join("magpie-rust.env")
}

fn resolve(get: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    get("MAGPIE_RUST_CONFIG").or_else(|| {
        get("XDG_CONFIG_HOME")
            .or_else(|| get("HOME").map(|p| p.join(".config")))
            .or_else(|| if cfg!(windows) { get("APPDATA") } else { None })
            .or_else(|| get("USERPROFILE").map(|p| p.join(".config")))
            .map(|p| config_path_in_config_dir(&p))
    })
}

#[cfg(unix)]
#[test]
fn create_only_never_replaces_a_link_or_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("original");
    let path = dir.path().join("backup");
    fs::write(&target, b"original").unwrap();
    std::os::unix::fs::symlink("original", &path).unwrap();
    let err = write_atomic(&path, b"replacement", true, None).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert!(path.is_symlink());
    assert_eq!(fs::read(&target).unwrap(), b"original");
}

#[test]
fn explicit_home_beats_roaming_profile() {
    let vars = [
        ("MAGPIE_RUST_CONFIG", "magpie-override"),
        ("XDG_CONFIG_HOME", "xdg"),
        ("HOME", "sandbox"),
        ("APPDATA", "roaming"),
        ("USERPROFILE", "other"),
    ];
    for (n, expected) in [
        "magpie-override",
        "xdg/magpie-rust/magpie-rust.env",
        "sandbox/.config/magpie-rust/magpie-rust.env",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(
            resolve(|k| vars[n..]
                .iter()
                .find(|(name, _)| k == *name)
                .map(|(_, v)| PathBuf::from(v))),
            Some(PathBuf::from(expected))
        );
    }
}

#[test]
fn storage_full_message_detects_efbig_enospc_and_edquot() {
    #[cfg(all(
        unix,
        any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )
    ))]
    let codes = [27, 28, 69].as_slice();
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))
    ))]
    let codes = [27, 28, 122].as_slice();
    #[cfg(windows)]
    let codes = [112, 39].as_slice();
    for code in codes {
        let err = io::Error::from_raw_os_error(*code);
        let msg = storage_full_message(&err, Some(Path::new("/tmp/magpie.json"))).unwrap();
        if *code == 27 {
            assert!(msg.contains("file size limit"));
        } else {
            assert!(msg.contains("disk full / no space left on device"));
        }
        assert!(msg.contains("/tmp/magpie.json"));
        assert!(msg.contains("Free disk space"));
        assert!(msg.contains("--home"));
    }
}

#[test]
fn storage_full_message_walks_nested_io_error_chain() {
    #[derive(Debug)]
    struct Nested(io::Error);
    impl fmt::Display for Nested {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "nested: {}", self.0)
        }
    }
    impl Error for Nested {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }
    #[cfg(all(
        unix,
        any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        )
    ))]
    let codes = [27, 28, 69].as_slice();
    #[cfg(all(
        unix,
        not(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))
    ))]
    let codes = [27, 28, 122].as_slice();
    #[cfg(windows)]
    let codes = [112, 39].as_slice();
    for code in codes {
        let inner = io::Error::from_raw_os_error(*code);
        let wrapped = Nested(inner);
        let msg = storage_full_message(&wrapped, Some(Path::new("/state/usage.json"))).unwrap();
        assert!(msg.contains("/state/usage.json"));
        assert!(msg.contains("Free disk space"));
        assert!(msg.contains("MAGPIE_RUST_HOME"));
        assert!(msg.contains("--home"));
    }
}

#[test]
fn display_io_error_strips_temp_path_in_generic_fallback() {
    let err = io::Error::other("permission denied at path \"/tmp/.tmp123/usage.jsonl\"");
    let msg = display_io_error(&err, Path::new("/state/usage.jsonl"));
    assert!(!msg.contains(".tmp123"));
    assert!(msg.contains("cannot write /state/usage.jsonl"));
}

#[test]
fn write_errors_suggest_a_writable_home_only_for_permissions() {
    let target = Path::new("config/usage-state.json");
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::ReadOnlyFilesystem,
    ] {
        let msg = display_io_error(&kind.into(), target);
        assert!(msg.contains("config/usage-state.json") && msg.contains("MAGPIE_RUST_HOME"));
    }
    assert!(!display_io_error(&io::ErrorKind::InvalidInput.into(), target).contains("--home"));
}
