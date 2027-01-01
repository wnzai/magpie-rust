//! Bun's Linux parent-death signal is SIGKILL. Neither the Rust TempDir
//! destructor nor the JS EOF handler is guaranteed to run on owner death.
//! Use kernel-released leases instead of PIDs, which can be recycled.
use super::Result;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

const IO: &str = "cannot safely access plugin runtime snapshots";
const PREFIX: &str = "worker-";
const RANDOM: usize = 20;

fn root() -> Result<PathBuf> {
    Ok(super::state_path()?.with_file_name("plugin-runtime-snapshots"))
}

fn lock_file(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    options.open(path)
}

// Serialize publication (mkdir -> lease) with scans across all serve processes.
// The gate never spans plugin loading or execution.
fn sweep(dir: &Path) -> Result<File> {
    super::private_dir(dir)?;
    let gate = lock_file(&dir.join(".gate")).map_err(|_| IO)?;
    fs2::FileExt::lock_exclusive(&gate).map_err(|_| IO)?;
    for entry in fs::read_dir(dir).map_err(|_| IO)?.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || !entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix(PREFIX))
                .is_some_and(|suffix| {
                    suffix.len() == RANDOM && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                })
        {
            continue;
        }
        let path = entry.path();
        // An interrupted mkdir may not have reached lease creation. Under
        // the gate we can safely create the missing marker and claim it.
        let Ok(lease) = lock_file(&path.join(".owner")) else {
            continue;
        };
        if fs2::FileExt::try_lock_exclusive(&lease).is_ok() {
            // Workers only ever acquire leases on fresh directories. Close
            // this handle before deletion for Windows. A busy file or a
            // concurrent EOF cleanup is harmless; retry on the next sweep.
            drop(lease);
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(gate)
}

pub(super) fn recover() -> Result<()> {
    let dir = root()?;
    if !matches!(dir.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        drop(sweep(&dir)?);
    }
    Ok(())
}

pub(super) fn create() -> Result<(TempDir, File)> {
    create_in(&root()?)
}

fn create_in(dir: &Path) -> Result<(TempDir, File)> {
    let _gate = sweep(dir)?;
    let temp = tempfile::Builder::new()
        .prefix(PREFIX)
        .rand_bytes(RANDOM)
        .tempdir_in(dir)
        .map_err(|_| IO)?;
    let lease = lock_file(&temp.path().join(".owner")).map_err(|_| IO)?;
    fs2::FileExt::lock_exclusive(&lease).map_err(|_| IO)?;
    Ok((temp, lease))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recover_only_abandoned_snapshots() {
        let base = tempfile::tempdir().unwrap();
        let dir = base.path().join("snapshots");
        let (active, _owner) = create_in(&dir).unwrap();
        let asset = active.path().join("asset");
        fs::write(&asset, "active").unwrap();
        let (old, lease) = create_in(&dir).unwrap();
        let stale = old.keep();
        fs::write(stale.join("asset"), "old").unwrap();
        drop(lease);
        let unrelated = dir.join("worker-unrelated");
        fs::create_dir(&unrelated).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&unrelated, dir.join("worker-12345678901234567890")).unwrap();
        drop(sweep(&dir).unwrap());
        assert!(!stale.exists());
        assert!(unrelated.exists());
        assert_eq!(fs::read_to_string(asset).unwrap(), "active");
    }
}
