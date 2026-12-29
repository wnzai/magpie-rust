use serde_json::Value;
use std::{
    fs,
    io::{BufWriter, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn cli(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    command
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .env("MAGPIE_RUST_LISTEN", "127.0.0.1:0")
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .current_dir(home)
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
}

fn run(home: &Path, args: &[&str]) -> Output {
    cli(home).args(args).output().unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn verify_client_paths(home: &Path) {
    let out = success(run(
        home,
        &["doctor", "--offline", "--clients-only", "--json"],
    ));
    let report: Value = serde_json::from_str(&out).unwrap();
    let paths = report["client_paths"].as_object().unwrap();
    assert_eq!(paths.len(), 4);
    for path in paths.values() {
        assert!(Path::new(path.as_str().unwrap()).starts_with(home));
    }
}

#[tokio::test]
async fn status_and_quota_keep_all_8300_events_in_each_date_window() {
    use tokio::io::AsyncBufReadExt;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    verify_client_paths(home);
    let config = home.join(".config/magpie-rust");
    fs::create_dir_all(&config).unwrap();
    // Keep the fixture in the selected window if UTC midnight passes during startup.
    let time = (SystemTime::now().duration_since(UNIX_EPOCH).unwrap() + Duration::from_secs(30))
        .as_millis() as u64;
    let row = serde_json::json!({
        "time_unix_ms": time, "provider": "fixture", "agent": "codex", "client": "codex",
        "model": "fixture-model", "route": "/v1/responses", "status": 200,
        "failed": false, "failover": false, "input_bytes": 100, "output_bytes": 30,
        "input_tokens": 11, "output_tokens": 7, "estimated_input_tokens": 0,
        "estimated_output_tokens": 0,
    });
    let mut log = BufWriter::new(fs::File::create(config.join("usage.jsonl")).unwrap());
    let line = format!("{row}\n");
    for _ in 0..8_300 {
        log.write_all(line.as_bytes()).unwrap();
    }
    log.into_inner().unwrap();

    let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut gateway = tokio::process::Command::from(cli(home));
    let mut child = gateway
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &format!("http://{}", upstream.local_addr().unwrap()),
        ])
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stderr = tokio::io::BufReader::new(child.stderr.take().unwrap()).lines();
    let addr = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let line = stderr
                .next_line()
                .await
                .unwrap()
                .expect("gateway exited before listening");
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["event"] == "listening"
            {
                break event["address"].as_str().unwrap().to_owned();
            }
        }
    })
    .await
    .unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let status: Value = client
        .get(format!("http://{addr}/api/status"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    for window in ["today", "7d", "30d"] {
        let quota: Value = client
            .get(format!(
                "http://{addr}/api/quota?window={window}&offline=true"
            ))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let bucket = &status["usage_windows"][window];
        assert_eq!(bucket, &quota["windows"][window]);
        assert_eq!(bucket["requests"], 8_300);
        assert_eq!(bucket["input_tokens"], 91_300);
        assert_eq!(bucket["output_tokens"], 58_100);
        for field in ["requests", "input_tokens", "output_tokens"] {
            assert_eq!(bucket[field], quota["totals"][field], "{window} {field}");
        }
    }
    child.kill().await.unwrap();
}

#[cfg(unix)]
#[test]
fn inspect_refuses_a_selected_symlink_ancestor_but_accepts_real_temp_paths() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let real = home.join("real");
    let package = real.join("pkg");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("index.js"), "export default {};").unwrap();
    let alias = home.join("alias");
    symlink(&real, &alias).unwrap();
    for path in [
        PathBuf::from("alias/pkg"),
        alias.join("pkg"),
        alias.join("../real/pkg"),
    ] {
        let result = run(home, &["plugin", "host", "inspect", path.to_str().unwrap()]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("plugin links"));
    }
    success(run(
        home,
        &["plugin", "host", "inspect", package.to_str().unwrap()],
    ));
    #[cfg(target_os = "macos")]
    {
        let tmp = tempfile::tempdir_in("/var/tmp").unwrap();
        let file = tmp.path().join("entry.js");
        fs::write(&file, "export default {};").unwrap();
        success(run(
            home,
            &["plugin", "host", "inspect", file.to_str().unwrap()],
        ));
    }
}

struct DownGuard(PathBuf);

impl Drop for DownGuard {
    fn drop(&mut self) {
        let _ = run(&self.0, &["down"]);
    }
}

#[tokio::test]
async fn down_closes_dashboard_event_stream_and_releases_port_across_restarts() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    verify_client_paths(home);
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr: SocketAddr = reservation.local_addr().unwrap();
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", upstream.local_addr().unwrap());
    let upstream_task = tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                axum::Json(serde_json::json!({"choices":[{"message":{"content":"tracked"}}]}))
            }),
        );
        axum::serve(upstream, app).await.unwrap();
    });
    let listen = addr.to_string();
    success(run(
        home,
        &["init", "--listen", &listen, "--upstream", &upstream_url],
    ));
    let config = home.join(".config/magpie-rust");
    // A surviving non-gateway process can own a reused PID. Recovery uses the lease lock.
    fs::write(
        config.join("magpie-rust.pid"),
        std::process::id().to_string(),
    )
    .unwrap();
    let _stop = DownGuard(home.to_owned());
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    drop(reservation);
    for _ in 0..3 {
        success(run(home, &["up", "--listen", &listen]));
        let base = format!("http://{addr}");
        let tracked = client
            .post(format!("{base}/v1/chat/completions"))
            .json(&serde_json::json!({"model":"gpt-4o","messages":[{"role":"user","content":"probe"}]}))
            .send()
            .await
            .unwrap();
        assert!(tracked.status().is_success());
        let _ = tracked.bytes().await.unwrap();
        let mut events = client
            .get(format!("{base}/api/events?stream=true"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let initial = events.chunk().await.unwrap().unwrap();
        assert!(
            std::str::from_utf8(&initial)
                .unwrap()
                .contains("event: request")
        );
        let home = home.to_owned();
        let output = tokio::task::spawn_blocking(move || run(&home, &["down"]))
            .await
            .unwrap();
        assert!(success(output).contains("Released gateway"));
        assert!(events.chunk().await.unwrap().is_none());
        assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_err());
        for suffix in ["pid", "listen", "version"] {
            assert!(!config.join(format!("magpie-rust.{suffix}")).exists());
        }
    }
    upstream_task.abort();
    assert!(upstream_task.await.unwrap_err().is_cancelled());
}

#[test]
fn down_does_not_claim_success_when_running_lock_survives_pid_removal() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&config).unwrap();
    let running = fs::File::create(config.join("magpie-rust.running")).unwrap();
    fs2::FileExt::try_lock_exclusive(&running).unwrap();
    let output = run(home.path(), &["down"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("active or draining"));
    drop(running);
    assert!(success(run(home.path(), &["down"])).contains("No managed gateway"));
}

#[test]
fn plugin_check_bounds_manifests_and_page_assets_and_continues() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let manifest = home.join("oversized");
    fs::create_dir(&manifest).unwrap();
    let mut bytes = br#"{"main":"index.js"}"#.to_vec();
    bytes.resize(1024 * 1024 + 1, b' ');
    fs::write(manifest.join("package.json"), bytes).unwrap();
    fs::write(manifest.join("index.js"), "").unwrap();

    let page = home.join("page");
    fs::create_dir(&page).unwrap();
    fs::write(
        page.join("package.json"),
        r#"{"magpie":{"page":{"file":"index.html"}}}"#,
    )
    .unwrap();
    fs::write(
        page.join("index.html"),
        r#"<script src="asset.js"></script>"#,
    )
    .unwrap();
    fs::File::create(page.join("asset.js"))
        .unwrap()
        .set_len(6 * 1024 * 1024)
        .unwrap();
    fs::write(home.join("valid.js"), "export default {};").unwrap();
    let out = run(
        home,
        &[
            "plugin",
            "check",
            "./oversized",
            "./page",
            "./valid.js",
            "--json",
        ],
    );
    assert!(!out.status.success());
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["items"][0]["status"], "error");
    assert_eq!(
        report["items"][0]["next"],
        "plugin package.json exceeds 1 MiB"
    );
    assert_eq!(report["items"][1]["status"], "unsupported_page");
    assert_eq!(report["items"][2]["status"], "bun_entry");
    assert_eq!(report["failed"], 2);
    assert!(!home.join(".config").exists());
}

#[cfg(unix)]
#[test]
fn day_snapshot_refuses_linked_source_assets_and_usage() {
    use std::os::unix::fs::symlink;

    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let config = home.join(".config/magpie-rust");
    let store = config.join("plugin-packages");
    let page = store.join("review");
    fs::create_dir_all(&page).unwrap();
    fs::write(
        page.join("package.json"),
        r#"{"magpie":{"page":{"file":"index.html"},"permissions":["usage:day"]}}"#,
    )
    .unwrap();
    fs::write(
        page.join("index.html"),
        r#"<script src="asset.js"></script>"#,
    )
    .unwrap();
    let outside = home.join("outside.js");
    fs::write(&outside, "/* isolated fixture */").unwrap();
    let asset = page.join("asset.js");
    symlink(&outside, &asset).unwrap();
    let inspect = [
        "plugin",
        "host",
        "--json",
        "inspect",
        page.to_str().unwrap(),
    ];
    let output = run(home, &inspect);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("plugin links"));
    fs::remove_file(&asset).unwrap();
    fs::copy(outside, asset).unwrap();
    let report: Value = serde_json::from_str(&success(run(home, &inspect))).unwrap();
    let sha = report["sha256"].as_str().unwrap();
    fs::rename(&page, store.join(sha)).unwrap();

    let outside_usage = home.join("outside.jsonl");
    fs::write(&outside_usage, "").unwrap();
    symlink(outside_usage, config.join("usage.jsonl")).unwrap();
    let export = home.join("snapshot.html");
    let output = run(
        home,
        &[
            "plugin",
            "host",
            "page",
            "--sha256",
            sha,
            "--output",
            export.to_str().unwrap(),
            "--allow-usage-day",
        ],
    );
    assert!(!output.status.success());
    assert!(!export.exists());
}

#[cfg(unix)]
#[test]
fn bun_version_probe_releases_inherited_stdout_after_runtime_exits() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let bun = home.join("bun");
    fs::write(&bun, "#!/bin/sh\n/bin/sleep 20 &\nprintf '1.5.0\\n'\n").unwrap();
    fs::set_permissions(&bun, fs::Permissions::from_mode(0o700)).unwrap();
    let out = cli(home)
        .env("PATH", home)
        .args(["plugin", "host", "--json", "bun"])
        .output()
        .unwrap();
    let report: Value = serde_json::from_str(&success(out)).unwrap();
    assert_eq!(report["version"], "1.5.0");
    assert_eq!(report["compatible"], true);
    assert_eq!(report["source"], "path");
}
