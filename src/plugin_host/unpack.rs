use super::{Result, install, source};
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::bufread::GzDecoder;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

const INVALID: &str = "invalid or unsupported npm tarball";
const OUTPUT: &str =
    "cannot create new plugin directory, check the parent and choose an unused path";
const TOO_LARGE: &str = "npm tarball exceeds unpack limits";
const BAD_PATH: &str = "unsafe npm package path";
const DUPLICATE: &str = "duplicate or conflicting npm package path";
const TAR_LIMIT: usize = 80 * 1024 * 1024;

fn verified_tar(path: &Path, integrity: &str) -> Result<Vec<u8>> {
    let expected = integrity
        .strip_prefix("sha512-")
        .filter(|s| s.len() == 88)
        .and_then(|s| STANDARD.decode(s).ok())
        .filter(|bytes| bytes.len() == 64)
        .ok_or("expected a single sha512- SRI with padded base64")?;
    let meta = path.symlink_metadata().map_err(|_| INVALID)?;
    if !meta.is_file() {
        return Err("expected a local regular npm archive");
    }
    if meta.len() > source::LIMIT as u64 {
        return Err(TOO_LARGE);
    }
    // Verify and decompress the same bytes, even if the input is replaced.
    let mut compressed = Vec::new();
    File::open(path)
        .map_err(|_| INVALID)?
        .take(source::LIMIT as u64 + 1)
        .read_to_end(&mut compressed)
        .map_err(|_| INVALID)?;
    if compressed.len() > source::LIMIT {
        return Err(TOO_LARGE);
    }
    if Sha512::digest(&compressed)[..] != expected {
        return Err("archive does not match --integrity");
    }
    decompress(&compressed)
}

fn decompress(compressed: &[u8]) -> Result<Vec<u8>> {
    let mut gzip = GzDecoder::new(compressed);
    let mut tar = Vec::new();
    gzip.by_ref()
        .take(TAR_LIMIT as u64 + 1)
        .read_to_end(&mut tar)
        .map_err(|_| INVALID)?;
    if tar.len() > TAR_LIMIT {
        return Err(TOO_LARGE);
    }
    if !gzip.into_inner().is_empty() || tar.len() % 512 != 0 {
        return Err(INVALID);
    }
    Ok(tar)
}

pub(super) fn valid_component(part: &str) -> bool {
    if part.is_empty()
        || part.len() > 255
        || part.ends_with(['.', ' '])
        || part
            .chars()
            .any(|c| c.is_control() || "<>:\"\\|?*".contains(c))
    {
        return false;
    }
    // Windows device names are reserved even with a file extension.
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|s| {
            matches!(s, "¹" | "²" | "³") || (s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
        })
    })
}

fn extract(bytes: &[u8], root: &Path, github: bool) -> Result<(Vec<String>, usize)> {
    let mut prefix = if github {
        None
    } else {
        Some(String::from("package"))
    };
    let mut archive = tar::Archive::new(bytes);
    let mut seen = BTreeSet::new();
    let mut directories = BTreeSet::new();
    let mut files = Vec::new();
    let mut total = 0;
    let mut end = 0;
    // Raw entries keep PAX/GNU overrides visible so we can reject them.
    for item in archive.entries().map_err(|_| INVALID)?.raw(true) {
        let entry = item.map_err(|_| INVALID)?;
        let header = entry.header();
        let kind = header.entry_type();
        // Reject names with hidden bytes after a NUL in a fixed-width field.
        let hidden = |field: &[u8]| field.iter().skip_while(|b| **b != 0).any(|b| *b != 0);
        if hidden(&header.as_old().name) || header.as_ustar().is_some_and(|h| hidden(&h.prefix)) {
            return Err(BAD_PATH);
        }
        let size = usize::try_from(entry.size()).map_err(|_| TOO_LARGE)?;
        if size > source::LIMIT - total || (kind.is_dir() && size != 0) {
            return Err(TOO_LARGE);
        }
        let start = entry.raw_file_position() as usize;
        end = start + size.next_multiple_of(512);
        let data = bytes.get(start..start + size).ok_or(INVALID)?;
        if bytes
            .get(start + size..end)
            .ok_or(INVALID)?
            .iter()
            .any(|b| *b != 0)
        {
            return Err(INVALID);
        }
        // GitHub's git archive starts with a global PAX commit comment.
        // Accept only that record, never path, size or link overrides.
        if github
            && entry.raw_header_position() == 0
            && kind.is_pax_global_extensions()
            && header.path_bytes().as_ref() == b"pax_global_header"
            && data
                .strip_prefix(b"52 comment=")
                .and_then(|v| v.strip_suffix(b"\n"))
                .is_some_and(|v| v.len() == 40 && v.iter().all(u8::is_ascii_hexdigit))
        {
            continue;
        }
        if !(kind.is_file() || kind.is_dir()) || header.as_old().linkname.iter().any(|b| *b != 0) {
            return Err("only regular files and directories are allowed");
        }
        let name = header.path_bytes();
        let name = std::str::from_utf8(&name).map_err(|_| BAD_PATH)?;
        let name = if kind.is_dir() {
            name.strip_suffix('/').unwrap_or(name)
        } else {
            name
        };
        let (top, path) = match name.split_once('/') {
            Some((top, path)) if !path.is_empty() => (top, path),
            None if kind.is_dir() => (name, ""),
            _ => return Err(BAD_PATH),
        };
        if !valid_component(top)
            || top != prefix.get_or_insert_with(|| top.to_owned())
            || (!path.is_empty()
                && (path.split('/').count() > source::MAX_DEPTH
                    || !path.split('/').all(valid_component)))
        {
            return Err(BAD_PATH);
        }
        if !seen.insert(path.to_owned()) {
            return Err(DUPLICATE);
        }
        let target = root.join(path);
        let parent = if kind.is_dir() {
            target.as_path()
        } else {
            target.parent().ok_or(BAD_PATH)?
        };
        let mut build = root.to_owned();
        for part in parent
            .strip_prefix(root)
            .map_err(|_| BAD_PATH)?
            .components()
        {
            build.push(part);
            if directories.insert(build.clone()) {
                fs::create_dir(&build).map_err(|_| DUPLICATE)?;
            }
        }
        if kind.is_file() {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&target)
                .map_err(|_| DUPLICATE)?;
            file.write_all(data).map_err(|_| OUTPUT)?;
            total += size;
            files.push(path.to_owned());
        }
        if 1 + directories.len() + files.len() > source::MAX_ENTRIES {
            return Err(TOO_LARGE);
        }
    }
    // tar stops at the first zero block. Require both end markers and no hidden entries.
    let tail = bytes.get(end..).ok_or(INVALID)?;
    if tail.len() < 1024 || tail.iter().any(|b| *b != 0) {
        return Err(INVALID);
    }
    files.sort();
    Ok((files, total))
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
pub(super) fn publish(stage: &Path, destination: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, stage, CWD, destination, RenameFlags::NOREPLACE).map_err(|_| OUTPUT)
}

#[cfg(windows)]
pub(super) fn publish(stage: &Path, destination: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let from = wide(stage);
    let to = wide(destination);
    // SAFETY: both buffers are live, NUL-terminated paths. Zero flags forbid replacement.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(OUTPUT);
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
pub(super) fn publish(_: &Path, _: &Path) -> Result<()> {
    Err("atomic no-replace directory moves are unsupported on this platform")
}

fn destination(dir: &Path) -> Result<PathBuf> {
    if dir
        .to_str()
        .is_none_or(|s| s.trim_end_matches(std::path::is_separator).ends_with('.'))
    {
        return Err(BAD_PATH);
    }
    let name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| valid_component(s))
        .ok_or(BAD_PATH)?;
    let parent = dir.parent().ok_or(BAD_PATH)?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let dest = parent.canonicalize().map_err(|_| OUTPUT)?.join(name);
    if dest.to_str().is_none()
        || !matches!(dest.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(OUTPUT);
    }
    Ok(dest)
}

pub(super) fn run(archive: &Path, integrity: &str, dir: &Path) -> Result<Value> {
    unpack(verified_tar(archive, integrity)?, Some(integrity), dir)
}

pub(super) fn github(compressed: &[u8], dir: &Path) -> Result<Value> {
    if compressed.len() > source::LIMIT {
        return Err(TOO_LARGE);
    }
    unpack(decompress(compressed)?, None, dir)
}

fn unpack(bytes: Vec<u8>, integrity: Option<&str>, dir: &Path) -> Result<Value> {
    let dest = destination(dir)?;
    let mut builder = tempfile::Builder::new();
    // Keep the temporary name distinct even if the caller chose a staging-like name.
    let prefix = if dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(".magpie-unpack-")
    {
        ".magpie-stage-"
    } else {
        ".magpie-unpack-"
    };
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let mut stage = builder
        .tempdir_in(dest.parent().ok_or(OUTPUT)?)
        .map_err(|_| OUTPUT)?;
    let (files, size) = extract(&bytes, stage.path(), integrity.is_none())?;
    let (mut source_report, manifest) = source::review(stage.path(), false)?;
    if ![&source_report["package"], &source_report["version"]]
        .iter()
        .all(|s| {
            s.as_str().is_some_and(|text| {
                !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
            })
        })
    {
        return Err("expected package.json with a package name and version");
    }
    source_report["path"] = json!(dest);
    let fields: Vec<_> = [
        "scripts",
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
        "bundledDependencies",
        "bundleDependencies",
        "bin",
        "config",
        "magpie",
    ]
    .into_iter()
    .filter(|field| manifest.get(field).is_some())
    .collect();
    let (compatibility, next) = install::guidance(&source_report, install::Stage::Unpacked);
    let mut result = json!({
        "action": "unpacked_for_review",
        "executed": false,
        "compatibility": compatibility,
        "integrity": integrity,
        "source": source_report,
        "files": files,
        "bytes": size,
        "manifest_fields_to_review": fields,
        "risk": "Integrity checks bytes only. Bun plugins run with your OS privileges and can access files, network and subprocesses.",
        "next": next
    });
    if result["source"]["page_only"] == true {
        result["risk"] = json!(
            "Integrity checks bytes only. HTML and linked assets may contain active content."
        );
    }
    if result["source"]["review_only"] == true {
        result["risk"] =
            json!("Integrity verifies bytes only. Review files as text without executing them.");
    }
    publish(stage.path(), &dest)?;
    stage.disable_cleanup(true);
    Ok(result)
}
