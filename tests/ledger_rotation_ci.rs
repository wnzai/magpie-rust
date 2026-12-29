//! Exercise the public CLI in a separate process so thresholds and HOME
//! cannot leak to parallel tests.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

struct Home(tempfile::TempDir);
impl Home {
    fn new() -> Self {
        let h = Self(tempfile::tempdir().unwrap());
        let doctor = h.run(&["doctor", "--clients-only", "--json"], 4096);
        let paths = doctor["client_paths"].as_object().unwrap();
        assert!(!paths.is_empty());
        for path in paths.values() {
            assert!(std::path::Path::new(path.as_str().unwrap()).starts_with(h.0.path()));
        }
        fs::create_dir_all(h.dir()).unwrap();
        h
    }
    fn dir(&self) -> PathBuf {
        self.0.path().join(".config/magpie-rust")
    }
    fn file(&self) -> PathBuf {
        self.dir().join("usage.jsonl")
    }
    fn run(&self, args: &[&str], limit: u64) -> Value {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for key in [
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "XDG_CONFIG_HOME",
            "OPENCODE_CONFIG",
            "GEMINI_CLI_HOME",
            "MAGPIE_RUST_CONFIG",
        ] {
            cmd.env_remove(key);
        }
        let out = cmd
            .env("HOME", self.0.path())
            .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
            .env("MAGPIE_LEDGER_MAX_BYTES", limit.to_string())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );

        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn quota(&self) -> Value {
        self.run(&["quota", "--offline", "--json"], 4096)
    }
    fn append(&self, count: usize) {
        let mut out = std::io::BufWriter::new(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.file())
                .unwrap(),
        );
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis();
        for i in 0..count {
            let age = if count <= 100 || i >= 1100 {
                1000
            } else {
                (1 + i % 35) * 86400000 + 3600000
            };
            let event = json!({
                "time_unix_ms":now-age as u128,
                "provider":format!("p{}",i%3),
                "model":format!("m{}",i%4),
                "agent":"test",
                "client":"cli",
                "route":"/v1",
                "status":if i%7==0{429}else{200},
                "failed":i%7==0,
                "failover":i%13==0,
                "input_bytes":123,
                "output_bytes":27,
                "input_tokens":i%57,
                "output_tokens":13,
                "cache_read_tokens":2,
                "cache_write_tokens":1,
                "estimated_input_tokens":0,
                "estimated_output_tokens":0,
                "cost_usd":0.125,
                "priced":true
            });
            writeln!(out, "{event}").unwrap();
        }
        out.flush().unwrap();
    }
}

#[test]
fn legacy_windows_and_burst_survive_restart() {
    let h = Home::new();
    h.append(9401);
    let windows = ["--today", "--7d", "--30d", ""];
    let query = |flag: &str, limit| {
        let mut args = vec!["quota", "--offline", "--json"];
        if !flag.is_empty() {
            args.push(flag);
        }
        h.run(&args, limit)
    };
    let baseline = windows.map(|w| query(w, 1 << 26));
    for _ in 0..2 {
        for (w, expected) in windows.iter().zip(&baseline) {
            let got = query(w, 4096);
            for key in [
                "totals",
                "by_provider",
                "by_model",
                "by_client",
                "by_target",
                "by_agent",
                "by_caller",
                "cache",
            ] {
                assert_eq!(got[key], expected[key], "{w} {key}");
            }
            assert_eq!(
                got["burn_rate"]["samples"],
                expected["burn_rate"]["samples"]
            );
            assert_eq!(got["ledger_storage"]["rollup_records"], 9401);
        }
    }
}

#[test]
fn repeated_rotation_recovers_from_truncation_and_reset() {
    let h = Home::new();
    for i in 1..=8 {
        h.append(150);
        let mut file = fs::OpenOptions::new().append(true).open(h.file()).unwrap();
        file.write_all(b"invalid\n{").unwrap();
        drop(file);
        h.append(21);
        let q = h.quota();
        assert_eq!(q["totals"]["requests"], i * 170);
        assert!(h.file().metadata().unwrap().len() <= 4096);
        assert_eq!(q["ledger_storage"]["skipped_lines"], 2 * i);
        assert!(q["ledger_storage"]["total_bytes"].as_u64().unwrap() < 131072);
    }
    let primary = fs::read_dir(h.dir())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|s| s == "gz") && !p.to_string_lossy().contains(".bak"))
        .unwrap();
    fs::write(primary, b"short").unwrap();
    let q = h.quota();
    assert_eq!(q["totals"]["requests"], 1360);
    assert_eq!(q["ledger_storage"]["backup_used"], true);
    let mut reset = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for key in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "OPENCODE_CONFIG",
        "GEMINI_CLI_HOME",
        "MAGPIE_RUST_CONFIG",
    ] {
        reset.env_remove(key);
    }
    assert!(
        reset
            .env("HOME", h.0.path())
            .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
            .args(["quota", "--reset", "--offline"])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(h.quota()["totals"]["requests"], 0);
    assert!(
        fs::read_dir(h.dir())
            .unwrap()
            .flatten()
            .all(|e| e.path().extension().is_none_or(|s| s != "gz"))
    );
}

#[cfg(unix)]
#[test]
fn staging_failure_and_link_refusal_preserve_source() {
    use std::os::unix::fs::symlink;
    let h = Home::new();
    h.append(100);
    let original = fs::read(h.file()).unwrap();
    let victim = h.dir().join("target");
    fs::write(&victim, b"untouched").unwrap();
    let slot = h.dir().join("usage-rollup-1.gz");
    symlink(&victim, &slot).unwrap();
    assert_eq!(h.quota()["totals"]["requests"], 100);
    assert_eq!(fs::read(h.file()).unwrap(), original);
    assert_eq!(fs::read(&victim).unwrap(), b"untouched");
    fs::remove_file(&slot).unwrap();
    fs::create_dir(&slot).unwrap();
    assert_eq!(h.quota()["totals"]["requests"], 100);
    assert_eq!(fs::read(h.file()).unwrap(), original);
    fs::remove_dir(&slot).unwrap();
    fs::rename(h.file(), &victim).unwrap();
    symlink(&victim, h.file()).unwrap();
    assert_eq!(h.quota()["totals"]["requests"], 0);
    assert_eq!(fs::read(&victim).unwrap(), original);
    fs::remove_file(h.file()).unwrap();
    fs::rename(&victim, h.file()).unwrap();
    assert_eq!(h.quota()["totals"]["requests"], 100);
    fs::rename(&slot, &victim).unwrap();
    symlink(&victim, &slot).unwrap();
    assert_eq!(h.quota()["disk_read_status"], "unreadable");
    assert_eq!(fs::read(&victim).unwrap()[..2], [31, 139]);
}

#[test]
fn cold_days_are_summarized_without_losing_dimensions() {
    let h = Home::new();
    h.append(2500);
    let rows = fs::read_to_string(h.file()).unwrap();
    let mut out = fs::File::create(h.file()).unwrap();
    for (i, row) in rows.lines().enumerate() {
        let mut e: Value = serde_json::from_str(row).unwrap();
        e["time_unix_ms"] = json!((i as u64 % 20 + 1) * 86400000_u64);
        writeln!(out, "{e}").unwrap();
    }
    drop(out);
    let expected = h.run(&["quota", "--offline", "--json"], 1 << 25);
    let got = h.quota();
    assert_eq!(got["ledger_storage"]["rollup_days"], 20);
    assert_eq!(got["totals"], expected["totals"]);
    assert_eq!(got["by_model"], expected["by_model"]);
    assert_eq!(got["by_provider"], expected["by_provider"]);
    assert_eq!(
        h.run(&["quota", "--offline", "--json", "--30d"], 4096)["totals"]["requests"],
        0
    );
    h.append(150);
    assert_eq!(h.quota()["totals"]["requests"], 2650);
}

#[cfg(unix)]
#[test]
fn readonly_source_keeps_legacy_bytes_until_retry() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    home.append(201);
    let bytes = fs::read(home.file()).unwrap();
    fs::set_permissions(home.file(), fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(home.quota()["totals"]["requests"], 201);
    assert_eq!(fs::read(home.file()).unwrap(), bytes);
    assert_eq!(
        fs::read_dir(home.dir())
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "gz"))
            .count(),
        0
    );
    fs::set_permissions(home.file(), fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(home.quota()["ledger_storage"]["rollup_records"], 201);
}

#[test]
fn parallel_quota_processes_commit_one_legacy_prefix() {
    let home = Home::new();
    home.append(2100);
    let original = fs::read(home.file()).unwrap();
    for invalid in [0, 1, 4095, u64::MAX] {
        assert_eq!(
            home.run(&["quota", "--offline", "--json"], invalid)["totals"]["requests"],
            2100
        );
        assert_eq!(fs::read(home.file()).unwrap(), original);
    }
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let report = home.quota();
                assert_eq!(report["totals"]["requests"], 2100);
                assert_eq!(report["ledger_storage"]["rollup_records"], 2100);
            });
        }
    });
    assert_eq!(home.quota()["totals"]["requests"], 2100);
}

#[test]
fn reviewed_page_matches_legacy_summary_across_rollup_and_tail() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let home = Home::new();
    let store = home.0.path().join(".config/magpie-rust/plugin-packages");
    let staging = store.join("stage");
    fs::create_dir_all(&staging).unwrap();
    let manifest = json!({"name":"unit-page","version":"1.0.0","magpie":{"page":{"file":"page.html"},"permissions":["usage:summary"]}});
    fs::write(staging.join("package.json"), manifest.to_string()).unwrap();
    fs::write(
        staging.join("page.html"),
        "<script src='_magpie/bridge.js'></script>",
    )
    .unwrap();
    let report = home.run(
        &[
            "plugin",
            "host",
            "--json",
            "inspect",
            staging.to_str().unwrap(),
        ],
        16384,
    );
    let digest = report["sha256"].as_str().unwrap();
    fs::rename(&staging, store.join(digest)).unwrap();
    let export = |name: &str| {
        let file = home.0.path().join(name);
        home.run(
            &[
                "plugin",
                "host",
                "--json",
                "page",
                "--sha256",
                digest,
                "--output",
                file.to_str().unwrap(),
                "--allow-usage-summary",
            ],
            16384,
        );
        let html = fs::read_to_string(file).unwrap();
        let encoded = html
            .split_once("base64,")
            .unwrap()
            .1
            .split('&')
            .next()
            .unwrap();
        let js = String::from_utf8(STANDARD.decode(encoded).unwrap()).unwrap();
        let payload = js
            .rsplit_once("JSON.parse(")
            .unwrap()
            .1
            .strip_suffix("));")
            .unwrap();
        let raw: String = serde_json::from_str(payload).unwrap();
        let mut usage = serde_json::from_str::<Value>(&raw).unwrap()["usage"].take();
        // Different processes compute rolling boundaries at different times.
        for window in usage.as_object_mut().unwrap().values_mut() {
            window.as_object_mut().unwrap().remove("since");
        }
        usage
    };
    home.append(100);
    let before = export("before.html");
    assert_eq!(before["30d"]["calls"], 100);
    assert_eq!(
        home.run(&["quota", "--offline", "--json"], 16384)["ledger_storage"]["rollup_records"],
        100
    );
    assert_eq!(export("after.html"), before);
    home.append(2);
    let with_tail = export("tail.html");
    assert_eq!(with_tail["30d"]["calls"], 102);
    assert_eq!(with_tail["30d"]["cost"], 12.75);
    assert_eq!(with_tail["30d"]["models"].as_array().unwrap().len(), 4);
}
