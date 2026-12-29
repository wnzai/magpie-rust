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
    let out = isolated_command(&home)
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
        "backup_degraded",
        "Backup missing or damaged",
        "rotation_pending",
        "quota --offline --json",
    ] {
        assert!(html.contains(token), "{token}");
    }
    let primary = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name().unwrap().to_string_lossy().ends_with(".gz")
                && !p
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .ends_with(".bak.gz")
        })
        .unwrap();
    let backup = primary.with_extension("bak.gz");
    let valid = fs::read(&backup).unwrap();
    assert_eq!(fs::read(&primary).unwrap(), valid);
    for state in ["healthy", "missing", "damaged", "recovered"] {
        match state {
            "missing" => fs::remove_file(&backup).unwrap(),
            "damaged" => fs::write(&backup, vec![0; valid.len()]).unwrap(),
            "recovered" => {
                fs::write(&backup, &valid).unwrap();
                fs::write(&primary, b"truncated").unwrap();
            }
            _ => {}
        }
        let actual = [dir.join("usage.jsonl"), primary.clone(), backup.clone()]
            .iter()
            .filter_map(|path| fs::metadata(path).ok())
            .map(|meta| meta.len())
            .sum::<u64>();
        let mut expected = report["ledger_storage"].clone();
        expected["total_bytes"] = json!(actual);
        expected["backup_used"] = json!(state == "recovered");
        expected["backup_degraded"] = json!(matches!(state, "missing" | "damaged"));
        // Wait for the shared status/quota cache to expire after each mutation.
        if state != "healthy" {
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
            assert_eq!(data["ledger_storage"], expected, "{state} {endpoint}");
            assert!(!expected.to_string().contains("private-provider"));
        }
    }
}
