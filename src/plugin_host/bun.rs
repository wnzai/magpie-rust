//! Read-only Bun runtime diagnostics shared by all local plugin entry points.

use serde_json::{Value, json};
use std::{io, process::Stdio, time::Duration};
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
    let Ok(tree) = super::worker::ProcessTree::after_spawn(&child) else {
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

pub(super) async fn report() -> Value {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let Ok(path) = super::worker::bun() else {
        return json!({
            "available": false, "version": Value::Null, "platform": platform,
            "source": Value::Null, "compatible": false,
            "hint": "Run magpie-rust plugin host setup-bun or install Bun 1.5.0 or newer and put it on PATH, then retry the probe."
        });
    };
    let version = version(&path).await;
    let is_compatible = compatible(version.as_deref());
    let source = if std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| d.is_absolute() && path.parent() == Some(d.as_path()))
    }) {
        "path"
    } else if super::bun_setup::managed().as_ref() == Some(&path) {
        "managed"
    } else {
        "standard"
    };
    json!({
        "available": true, "version": version, "platform": platform,
        "source": source, "compatible": is_compatible,
        "hint": if is_compatible { Value::Null } else { json!("Bun was found but is older than the supported 1.5.0 runtime, or did not report a valid version.") }
    })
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
    async fn report_never_contains_a_private_runtime_path() {
        let report = report().await;
        assert!(!report.to_string().contains("/Users/"));
        if !report["available"].as_bool().unwrap() {
            assert!(report["hint"].as_str().unwrap().contains("PATH"));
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
