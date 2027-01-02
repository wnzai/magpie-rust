//! Read-only Bun runtime diagnostics shared by all local plugin entry points.

use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

const MIN_VERSION: (u64, u64, u64) = (1, 5, 0);

async fn version(path: &std::path::Path) -> Option<String> {
    let dir = tempfile::tempdir().ok()?;
    let mut command = Command::new(path);
    command
        .arg("--version")
        .env_clear()
        .env("HOME", dir.path())
        .env("TMPDIR", dir.path())
        .env("TEMP", dir.path())
        .env("TMP", dir.path())
        .current_dir(dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    let mut child = command.spawn().ok()?;
    let Ok(tree) = crate::process_tree::ProcessTree::after_spawn(&child) else {
        let _ = child.kill().await;
        return None;
    };
    let stdout = child.stdout.take()?;
    let result = timeout(Duration::from_secs(5), async {
        tokio::try_join!(
            async {
                let status = child.wait().await;
                drop(tree);
                status
            },
            async {
                let mut bytes = Vec::new();
                stdout.take(4097).read_to_end(&mut bytes).await?;
                if bytes.len() > 4096 {
                    return Err(io::Error::other("Bun version output exceeds limit"));
                }
                Ok(bytes)
            }
        )
    })
    .await;
    let Ok(Ok((status, bytes))) = result else {
        let _ = child.kill().await;
        return None;
    };
    if !status.success() {
        return None;
    }
    let value = std::str::from_utf8(&bytes).ok()?.trim();
    parse_version(value).map(|(a, b, c)| format!("{a}.{b}.{c}"))
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let mut parts = value.strip_prefix('v').unwrap_or(value).split('.');
    let mut number = || {
        let text = parts.next()?;
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    };
    let parsed = (number()?, number()?, number()?);
    parts.next().is_none().then_some(parsed)
}

fn compatible(version: Option<&str>) -> bool {
    version
        .and_then(parse_version)
        .is_some_and(|v| v >= MIN_VERSION)
}

struct Runtime {
    path: PathBuf,
    source: &'static str,
    version: String,
}

// Check the actual executable even for PATH entries. A trusted PATH may
// contain symlinks (npm, Homebrew) and absolute temporary test directories.
fn executable(path: &Path) -> Result<(), &'static str> {
    let meta = std::fs::metadata(path).map_err(|_| "cannot read executable permissions")?;
    if !meta.is_file() || !super::worker::is_executable_file(path) {
        return Err("not an executable file, check permissions");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid only reads the effective process owner.
        if meta.uid() != 0 && meta.uid() != unsafe { libc::geteuid() } {
            return Err("owner must be the current user or root");
        }
        if meta.mode() & 0o6002 != 0 {
            return Err("unsafe executable permissions (world-writable or set-ID)");
        }
    }
    Ok(())
}

type Candidate = Result<PathBuf, String>;

pub(super) fn path_candidates(path: &OsStr) -> impl Iterator<Item = Candidate> + '_ {
    let name = if cfg!(windows) { "bun.exe" } else { "bun" };
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .filter_map(move |dir| {
            if !dir.is_absolute() {
                return Some(Err(format!(
                    "{}: not an allowed absolute PATH directory",
                    dir.display()
                )));
            }
            let file = dir.join(name);
            match file.symlink_metadata() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                _ => Some(Ok(file)),
            }
        })
}

#[derive(Debug)]
struct Unavailable {
    detail: String,
    // Only normalized versions may leave the local runtime diagnostic.
    hint: String,
}

async fn select(
    path: &OsStr,
    managed: impl FnOnce() -> Candidate,
    fallback: impl FnOnce() -> Vec<Candidate>,
) -> Result<Runtime, Unavailable> {
    let mut reasons = Vec::new();
    let mut hint = None;
    let mut seen = std::collections::HashSet::new();
    let paths = path_candidates(path);
    for (source, candidate) in paths
        .map(|p| ("path", p))
        .chain(std::iter::once_with(|| ("managed", managed())))
        .chain(
            std::iter::once_with(fallback)
                .flatten()
                .map(|p| ("standard", p)),
        )
    {
        let path = match candidate {
            Ok(path) => path,
            Err(reason) => {
                reasons.push(reason);
                continue;
            }
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        if let Err(reason) = executable(&path) {
            reasons.push(format!("{}: {reason}", path.display()));
            continue;
        }
        let Some(reported) = version(&path).await else {
            reasons.push(format!(
                "{}: --version failed (check permissions or invalid version)",
                path.display()
            ));
            continue;
        };
        if compatible(Some(&reported)) {
            return Ok(Runtime {
                path,
                source,
                version: reported,
            });
        }
        reasons.push(format!(
            "{}: Bun {reported} is too old (requires >=1.5.0)",
            path.display()
        ));
        hint.get_or_insert_with(|| format!("Bun {reported} is too old (requires >=1.5.0)."));
    }

    let reason = hint.unwrap_or_else(|| super::worker::NO_BUN.to_owned());
    Err(Unavailable {
        hint: format!(
            "{reason} Run magpie-rust plugin host setup-bun or put a trusted Bun >=1.5.0 on PATH."
        ),
        detail: format!(
            "Bun unavailable: {}. Run magpie-rust plugin host setup-bun or put a trusted Bun >=1.5.0 on PATH.",
            reasons.join("; ")
        ),
    })
}

async fn resolve() -> Result<Runtime, Unavailable> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    select(&path, super::bun_setup::managed, || {
        super::worker::standard_candidates(&path)
    })
    .await
}

pub(super) async fn bun_issue() -> Option<String> {
    resolve().await.err().map(|failure| failure.hint)
}

pub(super) async fn runtime() -> super::Result<PathBuf> {
    let found = resolve().await;
    found.map(|runtime| runtime.path).map_err(|reason| {
        let _ = FAILURE.try_with(|slot| slot.replace(Some(reason.detail)));
        super::worker::NO_BUN
    })
}

// The plugin interface uses static errors. Keep local filesystem diagnostics
// scoped to the invoking CLI, never in MCP responses or remote gateway logs.
tokio::task_local! { static FAILURE: std::cell::RefCell<Option<String>>; }

pub(in crate::plugin) async fn command<T>(
    future: impl Future<Output = super::Result<T>>,
) -> Result<T, String> {
    FAILURE
        .scope(Default::default(), async {
            future.await.map_err(|error| {
                if error == super::worker::NO_BUN
                    && let Some(reason) = FAILURE.with(|slot| slot.take())
                {
                    return reason;
                }
                error.to_owned()
            })
        })
        .await
}

pub(super) async fn report() -> Value {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    match resolve().await {
        Ok(runtime) => json!({"available":true,"version":runtime.version,"platform":platform,
            "source":runtime.source,"compatible":true,"hint":Value::Null}),
        Err(hint) => json!({"available":false,"version":Value::Null,"platform":platform,
            "source":Value::Null,"compatible":false,"hint":hint.detail}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn compatibility_obeys_minimum_version() {
        assert!(!compatible(Some("1.4.9")));
        assert!(compatible(Some("1.5.0")));
        assert!(compatible(Some("2.0.0")));
        assert!(!compatible(Some("garbage")));
        for v in [
            "1.5.0.preview",
            "1.no.5.0",
            "+1.5.0",
            "1.5.0\n/private/path",
        ] {
            assert!(!compatible(Some(v)));
        }
    }

    #[tokio::test]
    async fn report_agrees_on_availability_and_compatibility() {
        let report = report().await;
        assert_eq!(report["available"], report["compatible"]);
        if !report["available"].as_bool().unwrap() {
            assert!(report["hint"].as_str().unwrap().contains("PATH"));
        }
    }

    #[cfg(unix)]
    fn fixture(dir: &Path, name: &str, reported: &str) -> PathBuf {
        let file = dir.join(name);
        std::fs::write(&file, format!("#!/bin/sh\necho {reported}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700)).unwrap();
        file
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn compatible_path_precedes_private_install() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "bun", "1.5.1");
        let chosen = select(
            dir.path().as_os_str(),
            || panic!("unnecessary private probe"),
            || panic!("unexpected fallback"),
        )
        .await
        .unwrap();
        assert_eq!(chosen.path, path);
        assert_eq!(chosen.source, "path");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn old_path_uses_verified_private_runtime() {
        let dir = tempfile::tempdir().unwrap();
        fixture(dir.path(), "bun", "1.4.5");
        let private = fixture(dir.path(), "bun-1.5.0", "1.5.0");
        let chosen = select(
            dir.path().as_os_str(),
            || Ok(private.clone()),
            || panic!("unexpected fallback"),
        )
        .await
        .unwrap();
        assert_eq!(chosen.path, private);
        assert_eq!(chosen.source, "managed");
        assert_eq!(chosen.version, "1.5.0");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rejected_runtime_explains_selection_and_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), "bun", "1.4.5");
        let private = fixture(dir.path(), "bun-1.5.0", "1.5.0");
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o600)).unwrap();
        let entries = std::env::join_paths([Path::new("relative"), dir.path()]).unwrap();
        let Err(reason) = select(&entries, || Ok(private.clone()), Vec::new).await else {
            panic!("unexpected approval")
        };
        for detail in [
            path.to_str().unwrap(),
            private.to_str().unwrap(),
            "1.4.5",
            "permissions",
            "relative",
            "setup-bun",
        ] {
            assert!(reason.detail.contains(detail), "{reason:?}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn version_accepts_plain_semver_output_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bun");
        std::fs::write(&path, "#!/bin/sh\nprintf '1.5.0\\n'").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(version(&path).await.as_deref(), Some("1.5.0"));
    }
}
