//! Read-only Bun runtime diagnostics shared by all local plugin entry points.

use serde_json::{Value, json};
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MIN_VERSION: (u64, u64, u64) = (1, 5, 0);

fn version(path: &std::path::Path) -> Option<String> {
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
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.by_ref().take(4096).read_to_end(&mut bytes);
        let _ = sender.send(bytes);
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                let bytes = receiver.recv_timeout(Duration::from_millis(100)).ok()?;
                let value = String::from_utf8(bytes).ok()?.trim().to_owned();
                return parse_version(value);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn parse_version(value: String) -> Option<String> {
    let value = value.strip_prefix('v').unwrap_or(&value);
    let mut parts = value.split('.');
    let parsed = (
        parts.next()?.parse::<u64>().ok()?,
        parts.next()?.parse::<u64>().ok()?,
        parts.next()?.parse::<u64>().ok()?,
    );
    (parts.next().is_none()).then_some(format!("{}.{}.{}", parsed.0, parsed.1, parsed.2))
}

fn compatible(version: Option<&str>) -> bool {
    let Some(version) = version else { return false };
    let mut parts = version.split('.').filter_map(|v| v.parse::<u64>().ok());
    let (Some(major), Some(minor), Some(patch)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    (major, minor, patch) >= MIN_VERSION
}

pub(super) fn report() -> Value {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let Ok(path) = super::worker::bun() else {
        return json!({
            "available": false, "version": Value::Null, "platform": platform,
            "source": Value::Null, "compatible": false,
            "hint": "Install Bun 1.5.0 or newer and put it on PATH, then retry the probe."
        });
    };
    let version = version(&path);
    let is_compatible = compatible(version.as_deref());
    let source = if std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| path.starts_with(d)))
    {
        "path"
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
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn compatibility_obeys_minimum_version() {
        assert!(!compatible(Some("1.4.9")));
        assert!(compatible(Some("1.5.0")));
        assert!(compatible(Some("2.0.0")));
        assert!(!compatible(Some("garbage")));
    }

    #[test]
    fn report_never_contains_a_private_runtime_path() {
        let report = report();
        assert!(!report.to_string().contains("/Users/"));
        if !report["available"].as_bool().unwrap() {
            assert!(report["hint"].as_str().unwrap().contains("PATH"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn version_accepts_plain_semver_output_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bun");
        std::fs::write(&path, "#!/bin/sh\nprintf '1.5.0\\n'").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(version(&path).as_deref(), Some("1.5.0"));
    }
}
