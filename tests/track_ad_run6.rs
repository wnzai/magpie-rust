//! Permanent Track A & Track D hardening tests for eng-design-sprint Run 6:
//! - Track A: 2xx gzip/brotli SSE expansion guard precision (10k-token repetitive SSE passes,
//!   12 KiB -> 100+ MiB gzip/brotli bombs strictly blocked, zero semaphore leaks).
//! - Track D1: Multi-process concurrent ledger writes + abrupt SIGKILL truncated trailing JSONL
//!   recovery without losing prior valid lines or corrupting totals.
//! - Track D2: Read-only config/ledger directory graceful degradation & full recovery once writable.
//! - Track D3: Client takeover & byte-for-byte restore across JSON/TOML/.env, CRLF line endings,
//!   symlinks, permission modes (0600/0644), and non-ASCII HOME paths.
//! - Track D4: High-concurrency 429/5xx/mid-stream-truncated-SSE failover storm with simultaneous
//!   /api/status polling (exact ledger/task accounting, zero hangs, zero semaphore leaks).

use std::{
    fs,
    io::Write,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    response::IntoResponse,
};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
};

fn cli_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env("MOCK_API_KEY", "sk-run6-secret")
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot"),
    );
    cmd
}

async fn run_cli_ok(home: &Path, args: &[&str]) -> String {
    let out = cli_cmd(home).args(args).output().await.unwrap();
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

struct LiveGateway {
    child: Child,
    base: String,
    stderr_lines: tokio::sync::mpsc::UnboundedReceiver<String>,
}

impl LiveGateway {
    async fn start(home: &Path, extra_args: &[&str]) -> Self {
        let mut cmd = cli_cmd(home);
        cmd.args(["serve", "--listen", "127.0.0.1:0"])
            .args(extra_args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = stderr.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().to_owned();
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok(Some(line)) = stderr.next_line().await {
                let _ = tx.send(line);
            }
        });
        Self {
            child,
            base: format!("http://{addr}"),
            stderr_lines: rx,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }
}

impl Drop for LiveGateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .no_deflate()
        .no_brotli()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap()
}

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn brotli_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = brotli::CompressorWriter::new(&mut out, 4096, 6, 22);
        enc.write_all(data).unwrap();
    }
    out
}

// =========================================================================
// Track A: Compression / SSE guard precision (10k-token SSE vs 100+ MiB bombs)
// =========================================================================

#[tokio::test]
async fn track_a_sse_compression_guard_allows_10k_repetitive_sse_and_blocks_bombs() {
    // 1. Legitimate 10,000-token repetitive OpenAI SSE stream (~1.77 MiB raw).
    let words = [
        "fn ",
        "main",
        "()",
        " {\\n",
        "    ",
        "let ",
        "x",
        " = ",
        "42",
        ";\\n",
        "    ",
        "println!",
        "(\\\"{}\\\", ",
        "x",
        ")",
        ";\\n",
        "}\\n",
        "// ",
        "comment ",
        "line\\n",
    ];
    let mut oai_10k = String::with_capacity(2 * 1024 * 1024);
    for i in 0..10_000usize {
        oai_10k.push_str("data: {\"id\":\"chatcmpl-10k\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"");
        oai_10k.push_str(words[i % words.len()]);
        oai_10k.push_str("\"},\"finish_reason\":null}]}\n\n");
    }
    oai_10k.push_str("data: {\"id\":\"chatcmpl-10k\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":10000,\"total_tokens\":10100}}\n\n");
    oai_10k.push_str("data: [DONE]\n\n");

    let oai_10k_gz = Arc::new(gzip_bytes(oai_10k.as_bytes()));
    let oai_10k_br = Arc::new(brotli_bytes(oai_10k.as_bytes()));
    // Verify both genuinely achieve > 100x compression ratio (which previously tripped the 1 MiB / 100x guard!).
    assert!(
        oai_10k.len() / oai_10k_gz.len() > 100,
        "expected >100x gzip ratio on 10k SSE, got {} / {}",
        oai_10k.len(),
        oai_10k_gz.len()
    );
    assert!(
        oai_10k.len() / oai_10k_br.len() > 100,
        "expected >100x brotli ratio on 10k SSE, got {} / {}",
        oai_10k.len(),
        oai_10k_br.len()
    );

    // 2. Adversarial 100+ MiB bombs (compressed wire size <= ~105 KiB gzip, <= 4 KiB brotli).
    // Build a 104 MiB repetitive SSE stream: ~100 KiB gzip, ~1 KiB brotli!
    let mut bomb_plain = Vec::with_capacity(104 * 1024 * 1024 + 32);
    let unit = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"},\"finish_reason\":null}]}\n\n";
    while bomb_plain.len() < 104 * 1024 * 1024 {
        bomb_plain.extend_from_slice(unit);
    }
    bomb_plain.extend_from_slice(b"data: [DONE]\n\n");
    let bomb_gz = Arc::new(gzip_bytes(&bomb_plain));
    let bomb_br = Arc::new(brotli_bytes(&bomb_plain));
    drop(bomb_plain);
    assert!(
        bomb_br.len() < 16 * 1024,
        "expected compact brotli bomb (<16 KiB -> 104 MiB), got {} bytes",
        bomb_br.len()
    );

    let oai_gz_c = Arc::clone(&oai_10k_gz);
    let oai_br_c = Arc::clone(&oai_10k_br);
    let bomb_gz_c = Arc::clone(&bomb_gz);
    let bomb_br_c = Arc::clone(&bomb_br);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let oai_gz = Arc::clone(&oai_gz_c);
            let oai_br = Arc::clone(&oai_br_c);
            let bgz = Arc::clone(&bomb_gz_c);
            let bbr = Arc::clone(&bomb_br_c);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let (enc, payload): (&str, &[u8]) = if req.contains("legit-10k-gz") {
                    ("gzip", &oai_gz)
                } else if req.contains("legit-10k-br") {
                    ("br", &oai_br)
                } else if req.contains("bomb-100m-gz") {
                    ("gzip", &bgz)
                } else if req.contains("bomb-100m-br") {
                    ("br", &bbr)
                } else {
                    ("gzip", &oai_gz)
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: {enc}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = sock.write_all(hdr.as_bytes()).await;
                let _ = sock.write_all(payload).await;
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();

    // Legitimate 10k-token gzip SSE MUST complete cleanly.
    for tag in ["legit-10k-gz", "legit-10k-br"] {
        let resp = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "gpt-4o",
                "stream": true,
                "messages": [{"role": "user", "content": tag}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{tag}");
        let body = resp
            .text()
            .await
            .unwrap_or_else(|e| panic!("{tag} was falsely aborted: {e}"));
        assert!(body.contains("data: [DONE]"), "{tag} missing [DONE]");
        assert_eq!(body.len(), oai_10k.len(), "{tag} truncated");
    }

    // 104 MiB gzip & brotli bombs MUST be strictly blocked well below 4 MiB.
    for tag in ["bomb-100m-gz", "bomb-100m-br"] {
        let mut resp = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "gpt-4o",
                "stream": true,
                "messages": [{"role": "user", "content": tag}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{tag}");
        let mut got = 0usize;
        let mut aborted = false;
        while let Some(res) = resp.chunk().await.transpose() {
            match res {
                Ok(c) => got += c.len(),
                Err(_) => {
                    aborted = true;
                    break;
                }
            }
        }
        assert!(aborted, "{tag} bomb must abort, got {got} bytes");
        assert!(
            got < 4 * 1024 * 1024,
            "{tag} bomb leaked {got} bytes (>= 4 MiB)"
        );
    }

    // Follow-up legitimate 10k brotli stream succeeds (proves zero decoder semaphore leaks).
    let after = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "gpt-4o",
            "stream": true,
            "messages": [{"role": "user", "content": "legit-10k-br"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::OK);
    assert_eq!(after.text().await.unwrap().len(), oai_10k.len());

    // Ledger must count exactly 3 successes (30,000 output tokens) and 2 errors (0 bomb tokens).
    tokio::time::sleep(Duration::from_millis(80)).await;
    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["usage_ledger"]["totals"]["success"], 3);
    assert_eq!(st["usage_ledger"]["totals"]["errors"], 2);
    assert_eq!(st["usage_ledger"]["totals"]["output_tokens"], 30_000);
}

// =========================================================================
// Track D1: Multi-process concurrent ledger writes + SIGKILL truncated tail
// =========================================================================

#[cfg(unix)]
#[tokio::test]
async fn track_d1_multiprocess_concurrent_ledger_and_sigkill_truncated_jsonl_recovery() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _mock = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_mp",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 13, "completion_tokens": 7, "total_tokens": 20}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "mp-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-mp",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    // Launch TWO separate gateway processes sharing the exact same HOME / ledger dir.
    let mut gw1 = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let mut gw2 = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    // Concurrently hammer BOTH gateway processes (30 requests each = 60 total).
    let mut handles = Vec::new();
    for (tag, base) in [("g1", gw1.base.clone()), ("g2", gw2.base.clone())] {
        for i in 0..30usize {
            let c = client.clone();
            let url = format!("{base}/v1/chat/completions");
            handles.push(tokio::spawn(async move {
                let r = c
                    .post(&url)
                    .json(&json!({
                        "model": "mp-openai/gpt-4o",
                        "messages": [{"role": "user", "content": format!("{tag}-{i}")}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                let _ = r.bytes().await.unwrap();
            }));
        }
    }
    for h in handles {
        h.await.unwrap();
    }

    // Explicit completion barrier: flush both gateways' async group-commit ledgers
    // so all 30+30 committed requests are durably persisted before abruptly SIGKILLing gw2.
    for (name, url) in [
        ("gw1", gw1.url("/api/status?flush=true")),
        ("gw2", gw2.url("/api/status?flush=true")),
    ] {
        let st: Value = client
            .get(&url)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            st["usage_ledger"]["totals"]["requests"], 30,
            "{name} must record and flush all 30 baseline requests before SIGKILL: {st}"
        );
        assert_eq!(
            st["usage_ledger"]["flush"]["status"], "persisted",
            "{name} flush barrier must confirm durable persistence before SIGKILL: {st}"
        );
    }
    let gw2_pid = gw2.child.id().expect("gw2 pid");
    let kill_status = std::process::Command::new("kill")
        .args(["-KILL", &gw2_pid.to_string()])
        .status()
        .unwrap();
    assert!(kill_status.success());
    let _ = gw2.child.wait().await;

    // Only gw1 is still live. Its local counters cover half the shared log.
    let live_quota: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(live_quota["totals"]["requests"], 60);
    assert_eq!(live_quota["totals"]["input_tokens"], 60 * 13);
    assert_eq!(live_quota["by_provider"]["mp-openai"]["requests"], 60);

    // Simulate a mid-write crash tail with NO trailing newline left behind by the killed process.
    let cfg_dir = home.path().join(".config/magpie-rust");
    let jsonl_path = cfg_dir.join("usage.jsonl");
    let state_path = cfg_dir.join("usage-state.json");
    {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&jsonl_path)
            .unwrap();
        f.write_all(br#"{"time_unix_ms":1735000000000,"provider":"sigkill-truncated-line"#)
            .unwrap();
        f.sync_all().unwrap();
    }

    // Send 15 more requests through gw1 AFTER the truncated tail was injected.
    for i in 0..15usize {
        let r = client
            .post(gw1.url("/v1/chat/completions"))
            .json(&json!({
                "model": "mp-openai/gpt-4o",
                "messages": [{"role": "user", "content": format!("post-kill-{i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let _ = r.bytes().await.unwrap();
    }

    // Gracefully stop gw1 with SIGTERM so its group-commit flusher drains cleanly.
    let gw1_pid = gw1.child.id().expect("gw1 pid");
    let term_status = std::process::Command::new("kill")
        .args(["-TERM", &gw1_pid.to_string()])
        .status()
        .unwrap();
    assert!(term_status.success());
    let exit = tokio::time::timeout(Duration::from_secs(5), gw1.child.wait())
        .await
        .expect("gw1 must exit cleanly on SIGTERM")
        .unwrap();
    assert!(exit.success(), "gw1 exit status: {exit}");

    // Every single one of the 75 valid requests (30 gw1 + 30 gw2 + 15 post-kill gw1) must survive!
    let q_with_state: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(q_with_state["totals"]["requests"], 75, "{q_with_state}");
    assert_eq!(q_with_state["totals"]["input_tokens"], 75 * 13);
    assert_eq!(q_with_state["totals"]["output_tokens"], 75 * 7);

    // Delete usage-state.json and verify pure JSONL replay agrees identically (proving the
    // truncated tail did NOT swallow or concatenate any post-crash valid event!).
    fs::remove_file(&state_path).unwrap();
    let q_replayed: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(q_replayed["totals"]["requests"], 75, "{q_replayed}");
    assert_eq!(q_replayed["totals"]["input_tokens"], 75 * 13);
    assert_eq!(q_replayed["totals"]["output_tokens"], 75 * 7);
}

// =========================================================================
// Track D2: Read-only config & ledger dir mid-run degradation + recovery
// =========================================================================

#[cfg(unix)]
#[tokio::test]
async fn track_d2_readonly_ledger_dir_mid_run_no_corruption_and_full_recovery() {
    use std::os::unix::fs::PermissionsExt;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _mock = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_ro",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ro-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-ro",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    let mut gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    // Record 2 baseline requests while writable so usage.jsonl and usage-state.json exist.
    for i in 0..2 {
        let r = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({"model": "ro-openai/gpt-4o", "messages": [{"role": "user", "content": format!("pre-{i}")}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let _ = r.bytes().await.unwrap();
    }
    let pre_flush: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        pre_flush["usage_ledger"]["totals"]["requests"], 2,
        "baseline requests must be flushed to usage.jsonl and usage-state.json before chmod: {pre_flush}"
    );
    assert_eq!(
        pre_flush["usage_ledger"]["flush"]["status"], "persisted",
        "baseline flush must confirm durable persistence before chmod: {pre_flush}"
    );

    let cfg_dir = home.path().join(".config/magpie-rust");
    let jsonl_path = cfg_dir.join("usage.jsonl");
    let state_path = cfg_dir.join("usage-state.json");
    let reg_path = cfg_dir.join("magpie.json");
    let jsonl_before = fs::read(&jsonl_path).unwrap();
    let state_before = fs::read(&state_path).unwrap();
    let reg_before = fs::read(&reg_path).unwrap();

    // Flip ledger files & config directory read-only mid-run.
    fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&state_path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();

    // Send 10 concurrent requests under read-only dir: all must return 200 OK with zero panics.
    let mut futs = Vec::new();
    for i in 0..10 {
        let c = client.clone();
        let url = gw.url("/v1/chat/completions");
        futs.push(tokio::spawn(async move {
            let r = c
                .post(&url)
                .json(&json!({"model": "ro-openai/gpt-4o", "messages": [{"role": "user", "content": format!("ro-{i}")}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            let _ = r.bytes().await.unwrap();
        }));
    }
    for f in futs {
        f.await.unwrap();
    }

    // In-memory /api/status must immediately show all 12 requests without blocking or crashing,
    // and `?flush=true` while read-only MUST report `pending_retry` (never `persisted`)!
    let st_ro: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st_ro["usage_ledger"]["totals"]["requests"], 12);
    assert_eq!(
        st_ro["usage_ledger"]["flush"]["status"], "pending_retry",
        "read-only flush must report pending_retry, not persisted: {st_ro}"
    );
    assert_eq!(st_ro["usage_ledger"]["flush"]["persisted"], false);
    assert_eq!(st_ro["usage_ledger"]["flush"]["pending_events"], 10);
    assert_eq!(st_ro["usage_ledger"]["persistence_status"], "pending_retry");

    // The CLI must include the retry buffer exactly once while disk still has two events.
    for window in ["--today", "--7d", "--30d"] {
        let quota: Value = serde_json::from_str(
            &run_cli_ok(home.path(), &["quota", "--json", "--offline", window]).await,
        )
        .unwrap();
        assert_eq!(quota["totals"]["requests"], 12);
        assert_eq!(quota["totals"]["input_tokens"], 120);
    }
    let quota: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(quota["totals"]["requests"], 12);
    assert_eq!(quota["totals"]["input_tokens"], 120);

    // Structured write failure event emitted cleanly without exposing `.tmp*`.
    let mut saw_warn = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(line)) =
            tokio::time::timeout(Duration::from_millis(150), gw.stderr_lines.recv()).await
        {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "usage_ledger_write_failed"
            {
                let err_msg = v["error"].as_str().unwrap_or("");
                assert!(
                    !err_msg.contains(".tmp") && !err_msg.contains("at path"),
                    "must not leak tmp path in error: {line}"
                );
                assert!(
                    !err_msg.contains(&home.path().display().to_string()),
                    "{line}"
                );
                assert!(err_msg.contains("MAGPIE_RUST_HOME"), "{line}");
                saw_warn = true;
                break;
            }
        } else {
            break;
        }
    }
    assert!(saw_warn, "expected usage_ledger_write_failed stderr event");

    // Existing on-disk files must be byte-for-byte untouched (zero corruption).
    assert_eq!(fs::read(&jsonl_path).unwrap(), jsonl_before);
    assert_eq!(fs::read(&state_path).unwrap(), state_before);
    assert_eq!(fs::read(&reg_path).unwrap(), reg_before);

    // Restore write permissions and trigger recovery via /api/status + graceful shutdown.
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();

    let recovered_flush: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        recovered_flush["usage_ledger"]["flush"]["status"], "persisted",
        "flush after restoring write permissions must report persisted: {recovered_flush}"
    );
    assert_eq!(recovered_flush["usage_ledger"]["flush"]["persisted"], true);
    assert_eq!(
        recovered_flush["usage_ledger"]["flush"]["pending_events"],
        0
    );
    assert_eq!(
        recovered_flush["usage_ledger"]["persistence_status"],
        "active"
    );
    let pid = gw.child.id().unwrap();
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
    let exit = tokio::time::timeout(Duration::from_secs(5), gw.child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(exit.success());

    // All 12 requests (2 pre + 10 buffered while read-only) must now be durably persisted!
    assert_eq!(fs::read_to_string(&jsonl_path).unwrap().lines().count(), 12);
    let q_healed: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(q_healed["totals"]["requests"], 12);
    assert_eq!(q_healed["totals"]["input_tokens"], 120);
    assert_eq!(q_healed["totals"]["output_tokens"], 60);
}

#[cfg(unix)]
#[tokio::test]
async fn sigterm_reports_pending_usage_after_final_retry() {
    use std::os::unix::fs::PermissionsExt;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_shutdown",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });
    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "shutdown-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-shutdown",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    let mut gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();
    let path = home.path().join(".config/magpie-rust/usage.jsonl");
    for seq in 1..=2 {
        client.post(gw.url("/v1/chat/completions"))
            .json(&json!({"model":"shutdown-openai/gpt-4o","messages":[{"role":"user","content":seq.to_string()}]}))
            .send().await.unwrap().error_for_status().unwrap().bytes().await.unwrap();
        let status: Value = client
            .get(gw.url("/api/status?flush=true"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if seq == 1 {
            assert_eq!(status["usage_ledger"]["flush"]["status"], "persisted");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        } else {
            assert_eq!(status["usage_ledger"]["flush"]["pending_events"], 1);
        }
    }
    let pid = gw.child.id().unwrap();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .await
            .unwrap()
            .success()
    );
    let exit = tokio::time::timeout(Duration::from_secs(5), gw.child.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(exit.code(), Some(1));
    let mut stderr = String::new();
    while let Some(line) = gw.stderr_lines.recv().await {
        stderr.push_str(&line);
    }
    assert!(
        stderr.contains("usage ledger shutdown failed after retry"),
        "{stderr}"
    );
    assert!(stderr.contains("pending_events=1"), "{stderr}");
    assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 1);
}

// =========================================================================
// Track D3: Client takeover & byte-for-byte restore (JSON/TOML/.env/YAML,
//           CRLF, symlinks, 0600/0644 modes, non-ASCII HOME)
// =========================================================================

#[cfg(unix)]
#[tokio::test]
async fn track_d3_client_takeover_and_byte_for_byte_restore_matrix() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let tmp = tempfile::tempdir().unwrap();
    // Non-ASCII HOME with spaces, CJK, accented characters, and emoji.
    let home = tmp.path().join("用户 café 🏠 home");
    fs::create_dir_all(&home).unwrap();

    let real_dir = home.join("真实-dotfiles");
    fs::create_dir_all(&real_dir).unwrap();

    // 1. Claude settings.json: CRLF + symlink + 0600 + apiKeyHelper + NO_PROXY
    let claude_real = real_dir.join("claude-settings.json");
    let claude_orig = b"{\r\n  \"apiKeyHelper\": \"/usr/local/bin/my-key-helper\",\r\n  \"env\": {\r\n    \"NO_PROXY\": \"corp.internal\"\r\n  },\r\n  \"theme\": \"dark\"\r\n}\r\n";
    fs::write(&claude_real, claude_orig).unwrap();
    fs::set_permissions(&claude_real, fs::Permissions::from_mode(0o600)).unwrap();
    let claude_link = home.join(".claude/settings.json");
    fs::create_dir_all(claude_link.parent().unwrap()).unwrap();
    symlink(&claude_real, &claude_link).unwrap();

    // 2. Codex config.toml: CRLF + symlink + 0600 + TOML comments
    let codex_real = real_dir.join("codex-config.toml");
    let codex_orig =
        b"# User Codex settings\r\nmodel = \"o3\"\r\n\r\n[analytics]\r\nenabled = false\r\n";
    fs::write(&codex_real, codex_orig).unwrap();
    fs::set_permissions(&codex_real, fs::Permissions::from_mode(0o600)).unwrap();
    let codex_link = home.join(".codex/config.toml");
    fs::create_dir_all(codex_link.parent().unwrap()).unwrap();
    symlink(&codex_real, &codex_link).unwrap();

    // 3. OpenCode opencode.json: CRLF + regular file + 0644
    let opencode_path = home.join(".config/opencode/opencode.json");
    fs::create_dir_all(opencode_path.parent().unwrap()).unwrap();
    let opencode_orig = b"{\r\n  \"$schema\": \"https://opencode.ai/config.json\",\r\n  \"model\": \"anthropic/claude-sonnet-4-5\"\r\n}\r\n";
    fs::write(&opencode_path, opencode_orig).unwrap();
    fs::set_permissions(&opencode_path, fs::Permissions::from_mode(0o644)).unwrap();

    // 4. Gemini settings.json (CRLF + 0644) & .env (CRLF + symlink + 0600)
    let gemini_dir = home.join(".gemini");
    fs::create_dir_all(&gemini_dir).unwrap();
    let gemini_json = gemini_dir.join("settings.json");
    let gemini_json_orig = b"{\r\n  \"theme\": \"Default\",\r\n  \"security\": {\r\n    \"auth\": {\r\n      \"selectedType\": \"oauth-personal\"\r\n    }\r\n  }\r\n}\r\n";
    fs::write(&gemini_json, gemini_json_orig).unwrap();
    fs::set_permissions(&gemini_json, fs::Permissions::from_mode(0o644)).unwrap();

    let gemini_env_real = real_dir.join("gemini.env");
    let gemini_env_orig = b"CUSTOM_FLAG=1\r\nGEMINI_API_KEY=sk-gemini-user\r\n";
    fs::write(&gemini_env_real, gemini_env_orig).unwrap();
    fs::set_permissions(&gemini_env_real, fs::Permissions::from_mode(0o600)).unwrap();
    let gemini_env_link = gemini_dir.join(".env");
    symlink(&gemini_env_real, &gemini_env_link).unwrap();

    // 5. Sibling YAML file with CRLF & 0640 to ensure takeover/disconnect never touches YAML files.
    let yaml_path = home.join(".claude/preferences.yaml");
    let yaml_orig = b"editor:\r\n  theme: solarized\r\n  encoding: utf-8\r\n";
    fs::write(&yaml_path, yaml_orig).unwrap();
    fs::set_permissions(&yaml_path, fs::Permissions::from_mode(0o640)).unwrap();

    // Register two providers so we can test both initial takeover and re-wiring.
    run_cli_ok(
        &home,
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:19991",
            "--api-key",
            "sk-p1",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        &home,
        &[
            "provider",
            "add",
            "p2",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:19992",
            "--api-key",
            "sk-p2",
            "--models",
            "claude-sonnet-4-6",
        ],
    )
    .await;

    // Takeover all 4 clients (and re-wire claude + codex to p2 to verify double-takeover idempotency).
    run_cli_ok(&home, &["claude", "p1/gpt-4o"]).await;
    run_cli_ok(&home, &["claude", "p2/claude-sonnet-4-6"]).await;
    run_cli_ok(&home, &["codex", "p1/gpt-4o"]).await;
    run_cli_ok(&home, &["codex", "p2/claude-sonnet-4-6"]).await;
    run_cli_ok(&home, &["opencode", "p1/gpt-4o"]).await;
    run_cli_ok(&home, &["gemini", "p1/gpt-4o"]).await;

    // Verify symlinks, CRLF preservation during takeover, and permission modes during takeover.
    assert!(claude_link.is_symlink());
    assert!(codex_link.is_symlink());
    assert!(gemini_env_link.is_symlink());
    for (label, path) in [
        ("claude", &claude_real),
        ("codex", &codex_real),
        ("opencode", &opencode_path),
        ("gemini-json", &gemini_json),
        ("gemini-env", &gemini_env_real),
    ] {
        let patched = fs::read_to_string(path).unwrap();
        assert!(
            patched.contains("\r\n"),
            "{label} lost CRLF line endings during takeover: {patched:?}"
        );
    }
    assert_eq!(
        fs::metadata(&claude_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&codex_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&opencode_path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&gemini_json).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&gemini_env_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Sidecar backups for 0600 & 0644 files must stay 0600.
    assert_eq!(
        fs::metadata(home.join(".claude/settings.json.magpie-rust.bak"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(home.join(".config/opencode/opencode.json.magpie-rust.bak"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );

    // Disconnect all clients and verify exact byte-for-byte restore!
    run_cli_ok(&home, &["disconnect", "all"]).await;

    assert!(claude_link.is_symlink());
    assert!(codex_link.is_symlink());
    assert!(gemini_env_link.is_symlink());
    assert_eq!(fs::read(&claude_real).unwrap(), claude_orig);
    assert_eq!(fs::read(&codex_real).unwrap(), codex_orig);
    assert_eq!(fs::read(&opencode_path).unwrap(), opencode_orig);
    assert_eq!(fs::read(&gemini_json).unwrap(), gemini_json_orig);
    assert_eq!(fs::read(&gemini_env_real).unwrap(), gemini_env_orig);
    assert_eq!(fs::read(&yaml_path).unwrap(), yaml_orig);

    assert_eq!(
        fs::metadata(&claude_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&codex_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&opencode_path).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&gemini_json).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&gemini_env_real).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&yaml_path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    // All sidecar backups & markers must be cleaned up.
    for sidecar in [
        home.join(".claude/settings.json.magpie-rust.bak"),
        home.join(".claude/settings.json.magpie-rust.json"),
        home.join(".codex/config.toml.magpie-rust.bak"),
        home.join(".codex/config.toml.magpie-rust.json"),
        home.join(".config/opencode/opencode.json.magpie-rust.bak"),
        home.join(".config/opencode/opencode.json.magpie-rust.json"),
        home.join(".gemini/settings.json.magpie-rust.bak"),
        home.join(".gemini/settings.json.magpie-rust.json"),
        home.join(".gemini/.env.magpie-rust.bak"),
        home.join(".gemini/.env.magpie-rust.json"),
    ] {
        assert!(!sidecar.exists(), "sidecar leaked: {}", sidecar.display());
    }
}

// =========================================================================
// Track D4: High-concurrency 429/5xx/truncated-SSE failover storm + /api/status
// =========================================================================

#[tokio::test]
async fn track_d4_high_concurrency_failover_storm_truncated_sse_and_status_polling() {
    let pri_counter = Arc::new(AtomicUsize::new(0));
    let pri_counter_c = Arc::clone(&pri_counter);

    let pri_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pri_addr = pri_listener.local_addr().unwrap();
    let _pri_srv = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let ctr = Arc::clone(&pri_counter_c);
            async move {
                let raw = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let s = String::from_utf8_lossy(&raw);
                if s.contains("storm-trunc") {
                    let truncated = b"data: {\"id\":\"c_trunc\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"half\"},\"finish_reason\":null}],\"usage\":{\"prompt_tokens\":999,\"completion_tokens\":5}}\n\n";
                    if s.contains("gzip") {
                        let gz = gzip_bytes(truncated);
                        return (
                            [
                                (header::CONTENT_TYPE, "text/event-stream"),
                                (header::CONTENT_ENCODING, "gzip"),
                            ],
                            Body::from(gz),
                        )
                            .into_response();
                    }
                    return (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        Body::from(&truncated[..]),
                    )
                        .into_response();
                }
                // Rotate across 429, 500, 502, 503.
                match ctr.fetch_add(1, Ordering::Relaxed) % 4 {
                    0 => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": {"message": "rate limited"}})),
                    )
                        .into_response(),
                    1 => (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        Json(json!({"error": {"message": "internal error"}})),
                    )
                        .into_response(),
                    2 => (
                        StatusCode::BAD_GATEWAY,
                        Json(json!({"error": {"message": "bad gateway"}})),
                    )
                        .into_response(),
                    _ => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({"error": {"message": "overloaded"}})),
                    )
                        .into_response(),
                }
            }
        });
        axum::serve(pri_listener, app).await.unwrap();
    });

    let bak_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bak_addr = bak_listener.local_addr().unwrap();
    let _bak_srv = tokio::spawn(async move {
        let sse = concat!(
            "data: {\"id\":\"c_ok\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
            "data: {\"id\":\"c_ok\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":19,\"completion_tokens\":11,\"total_tokens\":30}}\n\n",
            "data: [DONE]\n\n"
        );
        let sse_gz = Arc::new(gzip_bytes(sse.as_bytes()));
        let sse_br = Arc::new(brotli_bytes(sse.as_bytes()));
        let app = Router::new().fallback(move |req: Request| {
            let gz = Arc::clone(&sse_gz);
            let br = Arc::clone(&sse_br);
            async move {
                let raw = axum::body::to_bytes(req.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let s = String::from_utf8_lossy(&raw);
                if s.contains("post-check-br") {
                    return (
                        [
                            (header::CONTENT_TYPE, "text/event-stream"),
                            (header::CONTENT_ENCODING, "br"),
                        ],
                        Body::from((*br).clone()),
                    )
                        .into_response();
                }
                if s.contains("gz") {
                    return (
                        [
                            (header::CONTENT_TYPE, "text/event-stream"),
                            (header::CONTENT_ENCODING, "gzip"),
                        ],
                        Body::from((*gz).clone()),
                    )
                        .into_response();
                }
                ([(header::CONTENT_TYPE, "text/event-stream")], sse).into_response()
            }
        });
        axum::serve(bak_listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "storm-pri",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{pri_addr}"),
            "--api-key",
            "sk-pri",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "storm-bak",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{bak_addr}"),
            "--api-key",
            "sk-bak",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "group",
            "add",
            "storm-pool",
            "models=storm-pri/gpt-4o,storm-bak/gpt-4o",
            "routing=failover",
        ],
    )
    .await;

    let gw = LiveGateway::start(
        home.path(),
        &[
            "--failover-on-5xx",
            "--duplicate-window-ms",
            "0",
            "--max-task-requests",
            "500",
        ],
    )
    .await;
    let client = http_client();

    // Concurrent /api/status poller hammering at ~40 req/s throughout the storm.
    let stop_poll = Arc::new(AtomicBool::new(false));
    let stop_poll_c = Arc::clone(&stop_poll);
    let poll_client = client.clone();
    let status_url = gw.url("/api/status");
    let poll_task = tokio::spawn(async move {
        let mut polls = 0usize;
        let mut last_reqs = 0u64;
        while !stop_poll_c.load(Ordering::Relaxed) {
            let r = poll_client.get(&status_url).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            let v: Value = r.json().await.unwrap();
            let reqs = v["usage_ledger"]["totals"]["requests"].as_u64().unwrap();
            assert!(
                reqs >= last_reqs,
                "status totals went backwards: {reqs} < {last_reqs}"
            );
            last_reqs = reqs;
            polls += 1;
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        polls
    });

    // Launch 80 concurrent failover requests (40 plain, 40 gzip) + 20 truncated SSE requests
    // (10 plain, 10 gzip) all inside a strict 25s timeout (zero hangs!).
    const FAILOVER_REQS: usize = 80;
    const TRUNC_REQS: usize = 20;

    let storm = async {
        let mut handles = Vec::with_capacity(FAILOVER_REQS + TRUNC_REQS);
        for i in 0..FAILOVER_REQS {
            let c = client.clone();
            let url = gw.url("/v1/chat/completions");
            let tag = if i % 2 == 0 {
                format!("failover-gz-{i}")
            } else {
                format!("failover-plain-{i}")
            };
            handles.push(tokio::spawn(async move {
                let r = c
                    .post(&url)
                    .header("x-magpie-task-id", "storm-ok-task")
                    .json(&json!({
                        "model": "group/storm-pool",
                        "stream": true,
                        "messages": [{"role": "user", "content": tag}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                assert_eq!(r.headers()["x-magpie-provider"], "storm-bak");
                let text = r.text().await.unwrap();
                assert!(text.contains("[DONE]"), "missing [DONE]: {text}");
            }));
        }
        for i in 0..TRUNC_REQS {
            let c = client.clone();
            let url = gw.url("/v1/chat/completions");
            let tag = if i % 2 == 0 {
                format!("storm-trunc-gzip-{i}")
            } else {
                format!("storm-trunc-plain-{i}")
            };
            handles.push(tokio::spawn(async move {
                let r = c
                    .post(&url)
                    .header("x-magpie-task-id", "storm-trunc-task")
                    .json(&json!({
                        "model": "storm-pri/gpt-4o",
                        "stream": true,
                        "messages": [{"role": "user", "content": tag}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                assert!(
                    r.text().await.is_err(),
                    "truncated SSE #{i} must abort with error"
                );
            }));
        }
        for h in handles {
            h.await.unwrap();
        }
    };

    tokio::time::timeout(Duration::from_secs(25), storm)
        .await
        .expect("failover storm must complete without hanging");

    stop_poll.store(true, Ordering::Relaxed);
    let status_polls = poll_task.await.unwrap();
    assert!(status_polls >= 1, "expected concurrent /api/status polls");

    // Allow stream Drop handlers to finish reporting.
    tokio::time::sleep(Duration::from_millis(120)).await;

    // Verify exact ledger & task accounting.
    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let by_prov = &st["usage_ledger"]["by_provider"];
    assert_eq!(by_prov["storm-bak"]["success"], FAILOVER_REQS as u64);
    assert_eq!(by_prov["storm-bak"]["errors"], 0);
    assert_eq!(
        by_prov["storm-bak"]["input_tokens"],
        (FAILOVER_REQS * 19) as u64
    );
    assert_eq!(
        by_prov["storm-bak"]["output_tokens"],
        (FAILOVER_REQS * 11) as u64
    );

    // Primary saw 0 successes, 0 phantom tokens, 0 cost, and exact truncated errors (+ any failovers before 429 cooldown).
    assert_eq!(by_prov["storm-pri"]["success"], 0);
    assert_eq!(by_prov["storm-pri"]["input_tokens"], 0);
    assert_eq!(by_prov["storm-pri"]["output_tokens"], 0);
    assert_eq!(by_prov["storm-pri"]["cost_usd"], 0.0);
    let pri_failovers = by_prov["storm-pri"]["failovers"].as_u64().unwrap();
    assert!(
        pri_failovers >= 1,
        "expected at least 1 failover off storm-pri"
    );
    assert_eq!(
        by_prov["storm-pri"]["errors"].as_u64().unwrap(),
        pri_failovers + TRUNC_REQS as u64
    );

    // Exact task ledger accounting for both tasks!
    let tasks = st["tasks"].as_array().unwrap();
    let ok_task = tasks.iter().find(|t| t["id"] == "storm-ok-task").unwrap();
    assert_eq!(ok_task["requests"]["used"], FAILOVER_REQS as u64);
    assert_eq!(
        ok_task["model_tokens"]["input"],
        (FAILOVER_REQS * 19) as u64
    );
    assert_eq!(
        ok_task["model_tokens"]["output"],
        (FAILOVER_REQS * 11) as u64
    );

    let trunc_task = tasks
        .iter()
        .find(|t| t["id"] == "storm-trunc-task")
        .unwrap();
    assert_eq!(trunc_task["requests"]["used"], TRUNC_REQS as u64);
    assert!(
        trunc_task["model_tokens"]["input"].is_null(),
        "truncated storm leaked input tokens: {trunc_task}"
    );
    assert!(
        trunc_task["model_tokens"]["output"].is_null(),
        "truncated storm leaked output tokens: {trunc_task}"
    );

    // Verify zero semaphore leaks in DECODERS/BUFFERS by issuing compressed brotli + gzip requests.
    for tag in ["post-check-br", "post-check-gz"] {
        let r = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "storm-bak/gpt-4o",
                "stream": true,
                "messages": [{"role": "user", "content": tag}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{tag}");
        assert!(r.text().await.unwrap().contains("[DONE]"));
    }
}

// =========================================================================
// HIGH-1a: Foreground `serve --listen 127.0.0.1:0` -> immediate `quota --json`
//          across 20 sequential trials with 0 stale reads
// =========================================================================

#[tokio::test]
async fn high1a_foreground_serve_ephemeral_port_quota_zero_stale_20_trials() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _mock = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_h1a",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 25, "completion_tokens": 10, "total_tokens": 35}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "h1a-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-h1a",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    // Foreground `serve --listen 127.0.0.1:0` (ephemeral port, no `up` lease, no MAGPIE_RUST_LISTEN).
    let gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    for trial in 1..=20u64 {
        let r = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "h1a-openai/gpt-4o",
                "messages": [{"role": "user", "content": format!("trial-{trial}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let _ = r.bytes().await.unwrap();

        // Immediately invoke `magpie-rust quota --json --offline` with ZERO sleep!
        let q: Value =
            serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
                .unwrap();
        assert_eq!(
            q["totals"]["requests"].as_u64(),
            Some(trial),
            "stale quota read on trial {trial}: {q}"
        );
        assert_eq!(q["totals"]["input_tokens"].as_u64(), Some(trial * 25));
        assert_eq!(q["totals"]["output_tokens"].as_u64(), Some(trial * 10));
    }
}

// =========================================================================
// HIGH-1b: `share on --require-key-local` -> local `quota --json` flushes
//          while unauthenticated HTTP `/api/status?flush=true` still gets 401
// =========================================================================

#[tokio::test]
async fn high1b_share_require_key_local_quota_flushes_while_unauth_http_401() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _mock = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_h1b",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 40, "completion_tokens": 15, "total_tokens": 55}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "h1b-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-h1b",
            "--models",
            "gpt-4o",
        ],
    )
    .await;
    run_cli_ok(home.path(), &["share", "on", "--require-key-local"]).await;
    let key_out = run_cli_ok(home.path(), &["key", "add", "local-caller"]).await;
    let caller_key = key_out
        .split_whitespace()
        .find(|t| t.starts_with("mgp_"))
        .expect("caller key")
        .to_owned();

    let gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    // Unauthenticated HTTP `/api/status` and `/api/status?flush=true` MUST still return 401!
    for path in ["/api/status", "/api/status?flush=true"] {
        let unauth = client.get(gw.url(path)).send().await.unwrap();
        assert_eq!(
            unauth.status(),
            StatusCode::UNAUTHORIZED,
            "unauthenticated {path} must return 401 under --require-key-local"
        );
    }
    // A malformed compressed upload must not reach a decoder before authentication.
    let unauth = client
        .post(gw.url("/v1/responses"))
        .header("content-encoding", "zstd")
        .body("corrupt")
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Wrong local control token MUST also return 401!
    let bad_tok = client
        .get(gw.url("/api/status?flush=true"))
        .header("x-magpie-local-token", "wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_tok.status(), StatusCode::UNAUTHORIZED);

    // Send 5 authenticated requests, then immediately run `magpie-rust quota --json --offline`.
    for i in 0..5 {
        let r = client
            .post(gw.url("/v1/chat/completions"))
            .header("x-magpie-key", &caller_key)
            .json(&json!({
                "model": "h1b-openai/gpt-4o",
                "messages": [{"role": "user", "content": format!("req-{i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let _ = r.bytes().await.unwrap();
    }

    let q: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    assert_eq!(q["totals"]["requests"], 5, "quota={q}");
    assert_eq!(q["totals"]["input_tokens"], 200);
    assert_eq!(q["totals"]["output_tokens"], 75);

    // Verify disk usage.jsonl was actually flushed by the local authenticated flush probe!
    let jsonl = fs::read_to_string(home.path().join(".config/magpie-rust/usage.jsonl")).unwrap();
    assert_eq!(jsonl.lines().count(), 5);
}

// =========================================================================
// HIGH-2 (e2e): High-volume burst under temporary `usage.lock` stall + SIGTERM
//               verifies 0 dropped events and exact CLI quota agreement
// =========================================================================

#[cfg(unix)]
#[tokio::test]
async fn high2_e2e_burst_under_usage_lock_stall_and_sigterm_zero_drops() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let _mock = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            Json(json!({
                "id": "chatcmpl_h2",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 11, "completion_tokens": 3, "total_tokens": 14}
            }))
        });
        axum::serve(listener, app).await.unwrap();
    });

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "h2-openai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-h2",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    let mut gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let cfg_dir = home.path().join(".config/magpie-rust");
    let lock_path = cfg_dir.join("usage.lock");
    let jsonl_path = cfg_dir.join("usage.jsonl");
    let state_path = cfg_dir.join("usage-state.json");

    // Hold `usage.lock` externally to stall background disk commits during a concurrent burst.
    let ext_lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    fs2::FileExt::lock_exclusive(&ext_lock).unwrap();

    let client = http_client();
    const TOTAL: usize = 300;
    let mut handles = Vec::with_capacity(20);
    for w in 0..20usize {
        let c = client.clone();
        let url = gw.url("/v1/chat/completions");
        handles.push(tokio::spawn(async move {
            for i in 0..(TOTAL / 20) {
                let r = c
                    .post(&url)
                    .json(&json!({
                        "model": "h2-openai/gpt-4o",
                        "messages": [{"role": "user", "content": format!("w{w}-{i}")}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(r.status(), StatusCode::OK);
                let _ = r.bytes().await.unwrap();
            }
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    // Release external `usage.lock` and cleanly stop gateway with SIGTERM.
    fs2::FileExt::unlock(&ext_lock).unwrap();
    drop(ext_lock);

    let pid = gw.child.id().unwrap();
    assert!(
        std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
    let exit = tokio::time::timeout(Duration::from_secs(10), gw.child.wait())
        .await
        .expect("gateway must drain and exit cleanly on SIGTERM")
        .unwrap();
    assert!(exit.success());

    // Exact match across usage.jsonl, usage-state.json, `quota --offline`, and `quota --today --offline`!
    let jsonl_lines = fs::read_to_string(&jsonl_path).unwrap().lines().count();
    assert_eq!(jsonl_lines, TOTAL);

    let state_disk: Value =
        serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(state_disk["totals"]["requests"], TOTAL as u64);
    assert_eq!(state_disk["totals"]["input_tokens"], (TOTAL * 11) as u64);
    assert_eq!(state_disk["totals"]["output_tokens"], (TOTAL * 3) as u64);

    let q_all: Value =
        serde_json::from_str(&run_cli_ok(home.path(), &["quota", "--json", "--offline"]).await)
            .unwrap();
    let q_today: Value = serde_json::from_str(
        &run_cli_ok(home.path(), &["quota", "--today", "--json", "--offline"]).await,
    )
    .unwrap();
    assert_eq!(q_all["totals"]["requests"], TOTAL as u64);
    assert_eq!(q_today["totals"]["requests"], TOTAL as u64);
    assert_eq!(q_all["totals"]["input_tokens"], (TOTAL * 11) as u64);
    assert_eq!(q_today["totals"]["input_tokens"], (TOTAL * 11) as u64);
}
