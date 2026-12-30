use super::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const VERSION: &str = "1.5.0";
const IO: &str = "cannot install Bun in the private runtime directory";
const DOWNLOAD: &str = "cannot download Bun 1.5.0 from GitHub";
const INVALID: &str = "Bun archive or executable failed verification";
const LIMIT: u64 = 128 << 20;

struct Build {
    name: &'static str,
    archive: &'static str,
    executable: &'static str,
}

// Archive hashes from upstream bunSums. Executable hashes were computed from
// the matching verified release ZIPs. Never trust a digest stored beside Bun.
fn build() -> Result<Build> {
    let key = (
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    );
    let (name, archive, executable) = match key {
        ("macos", "aarch64", _) => (
            "bun-darwin-aarch64",
            "f194c2c97c18cf3b1e55b5be86bcc6f31d8fb614e196da266986df44027e6e67",
            "1a41a4c12c8d5ea97ae760da50fdd914a8c912214ac12581026530f75f3a3a00",
        ),
        ("macos", "x86_64", _) => (
            "bun-darwin-x64",
            "02fc11bf84ae4fc0ff8b63e744f4e25599a277109e144f65b0e2f491bc9e29d5",
            "c446966a6e02f8c630c70668432c847c5a2e1638d0495bcd29ba48db4debba5d",
        ),
        ("linux", "aarch64", false) => (
            "bun-linux-aarch64",
            "24f0230bcb70747cf48920197a22ba4e057d67636381a3a764b6a77f7062f159",
            "7f88e16aa5cf5a683d25b6896d10f1c9bd3d3c060055f668c309904da4d04a29",
        ),
        ("linux", "x86_64", false) => (
            "bun-linux-x64-baseline",
            "95e57eecbe15d4570b0353bad0e9eee33656c8a4e533aee867781adbe2da701d",
            "323303f7f3d43ff465f76d452a6a3a4a95c1493f76a4441b3f819f9a4e197f63",
        ),
        ("linux", "aarch64", true) => (
            "bun-linux-aarch64-musl",
            "b5f0ded586b0df8b01e6ed6747c7e34fe3deed2f3e2a5600c5c43172b2af2d43",
            "1dc3c5941a14e7a514f065742c0af6f33e18081c9530f11ddbc3d8446544863f",
        ),
        ("linux", "x86_64", true) => (
            "bun-linux-x64-musl-baseline",
            "a68553da0160d45be95d8eca6d4a34320877edf6e5b81286d69080cd956bfa74",
            "f3566d9efae4ec00f41bf7d827fb062b160d25ae25200d47ecd5ec0beaabb916",
        ),
        ("windows", "x86_64", _) => (
            "bun-windows-x64-baseline",
            "b6f2774ac46a886adfc51882b1246fb2bc7ea54eda23de045877c09c65990238",
            "19c7f6a954e07af88d7bd7dbdbef6fc8f77a361a2dbd0d11d96f45cb45d0734e",
        ),
        ("windows", "aarch64", _) => (
            "bun-windows-aarch64",
            "57487677cf4310a3770b6eab8758611cb267a40b50df5f13eefd0bcdff2e42c5",
            "6f5e9c6bdcbbf050e0e7d1202119a0a80a39423d190eaa6c6c994c80fda71b5c",
        ),
        ("android", "aarch64", _) => (
            "bun-linux-aarch64-android",
            "9610f78e357d65578f6ce79f0737c8b7ac9e4f0388df43f9986da330b58552df",
            "412c5e4f3c3bdeb27ff94079e8c24178949da2795cf083eca345e7550a1dedc5",
        ),
        ("android", "x86_64", _) => (
            "bun-linux-x64-android-baseline",
            "3f2dd66e873a68f19608068669e6c40d8da73d66e3b84e63bf7353d1151bce41",
            "b4ee8036c5687657c19d355f175a5522893b5511f1ab8846144abdfcf0356264",
        ),
        _ => return Err("unsupported Bun platform"),
    };
    Ok(Build {
        name,
        archive,
        executable,
    })
}

fn directory(home: Option<PathBuf>) -> Result<PathBuf> {
    let home = home.filter(|p| p.is_absolute()).ok_or(IO)?;
    let home = home.canonicalize().map_err(|_| IO)?;
    private(&home, true)?;
    Ok(home.join(".magpie-rust-bun"))
}

fn private(path: &Path, directory: bool) -> Result<()> {
    let meta = path.symlink_metadata().map_err(|_| IO)?;
    if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
        return Err(IO);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
            return Err(IO);
        }
    }
    Ok(())
}

fn digest(file: &mut File) -> Result<String> {
    let mut sha = Sha256::new();
    io::copy(file, &mut sha).map_err(|_| IO)?;
    Ok(format!("{:x}", sha.finalize()))
}

#[cfg(unix)]
fn settled(ctime: i64, ctime_nsec: i64) -> bool {
    const RACY: Duration = Duration::from_secs(2);
    let Ok(secs) = u64::try_from(ctime) else {
        return false;
    };
    let changed = std::time::UNIX_EPOCH
        + Duration::from_secs(secs)
        + Duration::from_nanos(u64::try_from(ctime_nsec).unwrap_or(0));
    std::time::SystemTime::now()
        .duration_since(changed)
        .is_ok_and(|age| age >= RACY)
}

fn verified(path: &Path, build: &Build) -> Result<()> {
    private(path, false)?;
    if !super::worker::is_executable_file(path) {
        return Err(INVALID);
    }
    let mut file = File::open(path).map_err(|_| IO)?;
    let meta = file.metadata().map_err(|_| IO)?;
    if meta.len() > 256 << 20 {
        return Err(INVALID);
    }

    // Long-lived hosts probe on each call. Cache only a successful check of
    // this inode, including change time so restoring mtime cannot hide edits.
    #[cfg(unix)]
    let stamp = {
        use std::os::unix::fs::MetadataExt;
        (
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.ctime(),
            meta.ctime_nsec(),
            build.executable,
        )
    };
    #[cfg(unix)]
    type Stamp = (u64, u64, u64, i64, i64, &'static str);
    #[cfg(unix)]
    static LAST: std::sync::Mutex<Option<Stamp>> = std::sync::Mutex::new(None);
    #[cfg(unix)]
    if LAST.lock().is_ok_and(|last| *last == Some(stamp)) {
        return Ok(());
    }
    if digest(&mut file)? != build.executable {
        return Err(INVALID);
    }
    // Filesystems keep ctime at kernel clock-tick granularity, so a same-size
    // rewrite within one tick keeps the stamp. Only cache once the change time
    // is clearly in the past, so such an edit is always hashed again.
    #[cfg(unix)]
    if settled(
        std::os::unix::fs::MetadataExt::ctime(&meta),
        std::os::unix::fs::MetadataExt::ctime_nsec(&meta),
    ) && let Ok(mut last) = LAST.lock()
    {
        *last = Some(stamp);
    }
    Ok(())
}

fn destination(dir: &Path) -> PathBuf {
    dir.join(format!("bun-{VERSION}{}", std::env::consts::EXE_SUFFIX))
}

pub(super) fn managed() -> std::result::Result<PathBuf, String> {
    let home = std::env::var_os("MAGPIE_RUST_BUN_HOME")
        .map(PathBuf::from)
        .or_else(std::env::home_dir);
    let dir = directory(home.clone()).map_err(|_| format!(
        "{}: private Bun home must be absolute, owned by the current user and not group/world writable",
        home.unwrap_or_default().display()
    ))?;
    let path = destination(&dir);
    private(&dir, true).map_err(|_| {
        format!(
            "{}: missing private directory or invalid permissions/owner",
            dir.display()
        )
    })?;
    verified(&path, &build().map_err(str::to_owned)?).map_err(|_| {
        format!(
            "{}: missing executable, unsafe permissions/owner, symlink or failed checksum",
            path.display()
        )
    })?;
    Ok(path)
}

async fn download(build: &Build, file: &mut File) -> Result<()> {
    let url = format!(
        "https://github.com/oven-sh/bun/releases/download/bun-v{VERSION}/{}.zip",
        build.name
    );
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| DOWNLOAD)?
        .get(url)
        .send()
        .await
        .map_err(|_| DOWNLOAD)?
        .error_for_status()
        .map_err(|_| DOWNLOAD)?;
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| DOWNLOAD)? {
        size += chunk.len() as u64;
        if size > LIMIT {
            return Err(INVALID);
        }
        file.write_all(&chunk).map_err(|_| IO)?;
    }
    Ok(())
}

// Only parse pinned archives. Bun ships an optional empty directory followed
// by the deflated binary. Never use ZIP names as filesystem paths.
fn extract(file: &mut File, build: &Build, output: &mut File) -> Result<()> {
    file.rewind().map_err(|_| IO)?;
    if digest(file)? != build.archive {
        return Err(INVALID);
    }
    file.rewind().map_err(|_| IO)?;
    for _ in 0..2 {
        let mut header = [0; 30];
        file.read_exact(&mut header).map_err(|_| INVALID)?;
        if &header[..4] != b"PK\x03\x04" {
            return Err(INVALID);
        }
        let mut name = vec![0; u16::from_le_bytes([header[26], header[27]]) as usize];
        file.read_exact(&mut name).map_err(|_| INVALID)?;
        file.seek_relative(u16::from_le_bytes([header[28], header[29]]) as i64)
            .map_err(|_| INVALID)?;
        if name == format!("{}/", build.name).as_bytes() {
            continue;
        }
        let expected = format!("{}/bun{}", build.name, std::env::consts::EXE_SUFFIX);
        if name != expected.as_bytes() || header[8..10] != [8, 0] {
            return Err(INVALID);
        }
        let mut reader = flate2::read::DeflateDecoder::new(file).take((256 << 20) + 1);
        io::copy(&mut reader, output).map_err(|_| INVALID)?;
        return Ok(());
    }
    Err(INVALID)
}

pub(super) async fn run() -> Result<Value> {
    let build = build()?;
    let dir = directory(std::env::home_dir())?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(&dir)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(IO);
    }
    private(&dir, true)?;
    let path = destination(&dir);
    let installed = verified(&path, &build).is_err();
    if installed {
        let stage = tempfile::tempdir_in(&dir).map_err(|_| IO)?;
        let mut archive = tempfile::tempfile_in(stage.path()).map_err(|_| IO)?;
        download(&build, &mut archive).await?;
        let mut binary = tempfile::NamedTempFile::new_in(stage.path()).map_err(|_| IO)?;
        extract(&mut archive, &build, binary.as_file_mut())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            binary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))
                .map_err(|_| IO)?;
        }
        binary.as_file().sync_all().map_err(|_| IO)?;
        verified(binary.path(), &build)?;
        binary.persist(&path).map_err(|_| IO)?;
    }
    Ok(json!({"version": VERSION, "target":build.name, "installed":installed, "path":path}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_archive_check_keeps_output_empty() {
        let mut archive = tempfile::tempfile().unwrap();
        archive.write_all(b"PK\x03\x04").unwrap();
        let mut output = tempfile::tempfile().unwrap();
        let target = Build {
            name: "fixture",
            archive: "wrong",
            executable: "wrong",
        };
        assert_eq!(extract(&mut archive, &target, &mut output), Err(INVALID));
        assert_eq!(output.metadata().unwrap().len(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn runtime_rechecks_changes_and_rejects_links() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let path = destination(dir.path());
        let target = Build {
            name: "fixture",
            archive: "",
            executable: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        fs::write(&path, b"abc").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        verified(&path, &target).unwrap();
        verified(&path, &target).unwrap();
        fs::write(&path, b"bad").unwrap();
        assert!(verified(&path, &target).is_err());
        fs::write(&path, b"abc").unwrap();
        let link = dir.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(verified(&link, &target).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(verified(&path, &target).is_err());
    }
}
