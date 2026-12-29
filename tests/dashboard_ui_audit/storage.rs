use super::*;

#[tokio::test]
async fn storage_health_tracks_rotation_and_backup_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ctrl, fs::Permissions::from_mode(0o700)).unwrap();
    }
    seed(&home);
    let dir = home.join(".config/magpie-rust");
    let event = json!({
        "time_unix_ms":1,
        "provider":"private-provider",
        "model":"model",
        "agent":"test",
        "client":"cli",
        "route":"/v1",
        "status":200,
        "failed":false,
        "failover":false,
        "input_bytes":123,
        "output_bytes":27,
        "input_tokens":5,
        "output_tokens":13,
        "cache_read_tokens":2,
        "cache_write_tokens":1,
        "estimated_input_tokens":0,
        "estimated_output_tokens":0,
        "cost_usd":0.125,
        "priced":true
    });
    fs::write(dir.join("usage.jsonl"), format!("{event}\n").repeat(100)).unwrap();
    let out = StdCommand::new(magpie_bin())
        .env("HOME", &home)
        .env("MAGPIE_LEDGER_MAX_BYTES", "4096")
        .args(["quota", "--offline", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ledger_storage"]["rollup_records"], 100);
    let gw = Gateway::start(&home, &ctrl).await;
    let html = client()
        .get(gw.url("/dashboard"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_no_banned_colors("storage", &html);
    for token in [
        "storage-health",
        "flex-wrap:wrap",
        "backup_used",
        "rotation_pending",
        "quota --offline --json",
    ] {
        assert!(html.contains(token), "{token}");
    }
    let primary = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|s| s == "gz") && !p.to_string_lossy().contains(".bak"))
        .unwrap();
    for recovered in [false, true] {
        if recovered {
            fs::write(&primary, b"truncated").unwrap();
            tokio::time::sleep(Duration::from_millis(2100)).await;
        }
        for endpoint in ["/api/status", "/api/quota"] {
            let data: Value = client()
                .get(gw.url(endpoint))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let mut expected = report["ledger_storage"].clone();
            expected["backup_used"] = json!(recovered);
            assert_eq!(data["ledger_storage"], expected, "{endpoint}");
            assert!(!expected.to_string().contains("private-provider"));
        }
    }
}
