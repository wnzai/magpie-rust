#![cfg(unix)]

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command, time::Instant};
use tempfile::TempDir;

fn fixture(_mode: &str) -> (TempDir, std::path::PathBuf) {
    let root = tempfile::tempdir().unwrap();
    for name in ["home", "config", "data", "cache", "bin"] {
        fs::create_dir(root.path().join(name)).unwrap();
    }
    let agy = root.path().join("bin/agy");
    fs::write(
        &agy,
        r#"#!/bin/sh
case "$AGY_MODE" in
  valid) printf '%s' '{"command":{"name":"usage","data":{"groups":[]}}}' ;;
  large|inherit)
    sleep 30 &
    echo "$$ $!" > "$HOME/pids"
    if [ "$AGY_MODE" = inherit ]; then exit 0; fi
    dd if=/dev/zero bs=65536 count=17 2>/dev/null; exec sleep 10 ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    let mut perms = fs::metadata(&agy).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&agy, perms).unwrap();
    (root, agy)
}

fn run(root: &Path, agy: &Path, args: &[&str], mode: &str) -> (String, String, bool) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .env("MAGPIE_RUST_CONFIG", root.join("config.env"))
        .env("AGY_MODE", mode)
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", agy.parent().unwrap().display()),
        )
        .args(args);
    let out = cmd.output().unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
        out.status.success(),
    )
}

#[test]
fn fake_agy_is_opt_in_and_offline_conflicts_without_changing_totals() {
    let (root, agy) = fixture("valid");
    let (out, _, ok) = run(
        root.path(),
        &agy,
        &["quota", "--offline", "--json"],
        "valid",
    );
    assert!(ok);
    assert!(!out.is_empty());
    assert!(out.contains("\"requests\": 0"));
    assert!(out.contains("\"status\": \"disabled\""));
    let (_, err, ok) = run(
        root.path(),
        &agy,
        &["quota", "--offline", "--antigravity-usage"],
        "valid",
    );
    assert!(!ok);
    assert!(err.contains("cannot be used with") || err.contains("conflict"));
}

fn assert_reaped(root: &Path) {
    let pids = fs::read_to_string(root.join("home/pids")).unwrap();
    let started = Instant::now();
    for pid in pids.split_whitespace() {
        let pid: libc::pid_t = pid.parse().unwrap();
        // Signal zero only checks existence. Orphans may take a moment to be reaped.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                started.elapsed().as_secs() < 2,
                "agy process {pid} survived"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ESRCH)
        );
    }
}

#[test]
fn fake_agy_large_output_and_inherited_stdout_are_bounded() {
    let (root, agy) = fixture("large");
    let (out, _, ok) = run(
        root.path(),
        &agy,
        &["quota", "--antigravity-usage", "--json"],
        "large",
    );
    assert!(ok);
    assert_reaped(root.path());
    assert!(out.contains("unsupported_schema"), "{out}");
    assert!(out.contains("output exceeds the supported size"), "{out}");
    assert!(out.contains("\"requests\": 0"));
    let (root, agy) = fixture("inherit");
    let started = Instant::now();
    let (out, _, ok) = run(
        root.path(),
        &agy,
        &["quota", "--antigravity-usage", "--json"],
        "inherit",
    );
    assert!(ok);
    assert_reaped(root.path());
    assert!(out.contains("timeout"));
    assert!(started.elapsed().as_secs() < 8);
    assert!(out.contains("\"requests\": 0"));
}

#[test]
fn missing_agy_is_nonfatal_and_preserves_gateway_totals() {
    let (root, agy) = fixture("valid");
    let missing_path = root.path().join("missing-bin");
    fs::create_dir(&missing_path).unwrap();
    let (out, _, ok) = run(
        root.path(),
        &missing_path.join("agy"),
        &["quota", "--antigravity-usage", "--json"],
        "valid",
    );
    assert!(ok);
    assert!(out.contains("\"status\": \"unavailable\""));
    assert!(out.contains("\"requests\": 0"));
    assert!(agy.exists());
}
