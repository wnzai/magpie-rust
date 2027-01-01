//! Automated end-to-end regressions for Track D security & boundary defects (D-01..D-10).

use std::{
    fs,
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::Request,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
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
        .env("MAGPIE_PLUGIN_TEST_KEY", "sk-magpie-plugin-test-value")
        .env("MOCK_API_KEY", "sk-mock-secret")
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot"),
    );
    cmd
}

async fn run_cli(home: &Path, args: &[&str]) -> std::process::Output {
    cli_cmd(home).args(args).output().await.unwrap()
}

async fn run_cli_ok(home: &Path, args: &[&str]) -> String {
    let out = run_cli(home, args).await;
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn install_guard(home: &Path, options: &str) {
    let installed = home.join(".config/magpie-rust/magpie-rust.env.block-patterns.json");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(&installed, options).unwrap();
}

struct LiveGateway {
    child: Child,
    base: String,
}

impl LiveGateway {
    async fn start(home: &Path, extra_args: &[&str]) -> Self {
        let mut cmd = cli_cmd(home);
        cmd.args(["serve", "--listen", "127.0.0.1:0"])
            .args(extra_args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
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
        tokio::spawn(async move { while let Ok(Some(_)) = stderr.next_line().await {} });
        Self {
            child,
            base: format!("http://{addr}"),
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
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

fn gzip_bytes(data: &[u8]) -> Vec<u8> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

// =========================================================================
// D-01 & D-02: Gemini role:null/non-"model" & systemInstruction thought:true
// =========================================================================

#[tokio::test]
async fn d01_and_d02_gemini_role_and_system_instruction_thought_hardening() {
    let home = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let last_body = Arc::new(Mutex::new(Value::Null));

    let hits_c = Arc::clone(&hits);
    let last_c = Arc::clone(&last_body);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(move |req: Request| {
        let hits = Arc::clone(&hits_c);
        let last = Arc::clone(&last_c);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            let bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                .await
                .unwrap();
            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                *last.lock().unwrap() = v;
            }
            Json(json!({
                "id": "chatcmpl_1",
                "object": "chat.completion",
                "model": "gpt-4o",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 5, "completion_tokens": 1, "total_tokens": 6}
            }))
        }
    });
    let _mock = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai-mock",
            "--protocol",
            "openai",
            "--base-url",
            &upstream_origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    // Part 1: Guard ON blocks D-01 (role:null, role:"human", role:123) and D-02 (systemInstruction thought:true).
    install_guard(home.path(), r#"{"words":["TOPSECRET"],"system":true}"#);
    let gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();
    let url = gw.url("/v1beta/models/openai-mock/gpt-4o:generateContent");

    for payload in [
        json!({"contents": [{"role": null, "parts": [{"text": "TOPSECRET"}]}]}),
        json!({"contents": [{"role": "human", "parts": [{"text": "TOPSECRET"}]}]}),
        json!({"contents": [{"role": 123, "parts": [{"text": "TOPSECRET"}]}]}),
        json!({
            "systemInstruction": {"parts": [{"text": "TOPSECRET", "thought": true}]},
            "contents": [{"role": "user", "parts": [{"text": "hello"}]}]
        }),
        json!({
            "system_instruction": {"parts": [{"text": "TOPSECRET", "thought": true}]},
            "contents": [{"role": "user", "parts": [{"text": "hello"}]}]
        }),
    ] {
        let resp = client.post(&url).json(&payload).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "payload={payload}");
        let err: Value = resp.json().await.unwrap();
        assert_eq!(err["error"]["code"], "block_patterns");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // role:"model" with secret + clean user turn is allowed.
    let allowed = client
        .post(&url)
        .json(&json!({
            "contents": [
                {"role": "model", "parts": [{"text": "TOPSECRET"}]},
                {"role": "user", "parts": [{"text": "clean"}]}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    drop(gw);

    // Part 2: Even with Guard OFF, extract_system_text strips thought:true from systemInstruction.
    run_cli_ok(home.path(), &["guard", "off"]).await;
    let gw2 = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let resp = client
        .post(gw2.url("/v1beta/models/openai-mock/gpt-4o:generateContent"))
        .json(&json!({
            "systemInstruction": {
                "parts": [
                    {"text": "TOPSECRET", "thought": true},
                    {"text": "keep-this-system"}
                ]
            },
            "contents": [{"role": "user", "parts": [{"text": "hello"}]}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let forwarded = last_body.lock().unwrap().clone();
    assert!(!forwarded.to_string().contains("TOPSECRET"), "{forwarded}");
    assert_eq!(forwarded["messages"][0]["role"], "system");
    assert_eq!(forwarded["messages"][0]["content"], "keep-this-system");
}

// =========================================================================
// D-03: Idle read timeout on upstream body & SSE, without killing slow-steady streams
// =========================================================================

#[tokio::test]
async fn d03_upstream_body_idle_read_timeout_and_slow_steady_stream() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("hang-json") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n")
                        .await;
                    tokio::time::sleep(Duration::from_secs(6)).await;
                } else if req.contains("hang-sse") {
                    let first = "data: {\"id\":\"c1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n";
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n",
                        first.len(),
                        first
                    );
                    let _ = sock.write_all(header.as_bytes()).await;
                    let _ = sock.flush().await;
                    tokio::time::sleep(Duration::from_secs(6)).await;
                } else if req.contains("slow-steady-sse") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
                        .await;
                    // 5 chunks spaced 600ms apart = 3.0s total (> 2s idle timeout), each gap < 2s.
                    for i in 0..5 {
                        let ev = format!(
                            "data: {{\"id\":\"c1\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"tok{i}\"}},\"finish_reason\":null}}]}}\n\n"
                        );
                        let frame = format!("{:x}\r\n{}\r\n", ev.len(), ev);
                        if sock.write_all(frame.as_bytes()).await.is_err() {
                            return;
                        }
                        let _ = sock.flush().await;
                        tokio::time::sleep(Duration::from_millis(600)).await;
                    }
                    let done = "data: [DONE]\n\n";
                    let tail = format!("{:x}\r\n{}\r\n0\r\n\r\n", done.len(), done);
                    let _ = sock.write_all(tail.as_bytes()).await;
                } else {
                    let ok = br#"{"id":"ok","choices":[{"index":0,"message":{"role":"assistant","content":"recovered"},"finish_reason":"stop"}]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ok.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.write_all(ok).await;
                }
            });
        }
    });

    let home = tempfile::tempdir().unwrap();
    let gw = LiveGateway::start(
        home.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--upstream-timeout-secs",
            "2",
            "--stream-idle-secs",
            "2",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();

    // 1. Headers sent immediately then JSON body hangs -> times out around 2s with 502 upstream_body_timeout.
    let t0 = Instant::now();
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "m", "messages": [{"role": "user", "content": "hang-json"}]}))
        .send()
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert_eq!(resp.status(), StatusCode::BAD_GATEWAY);
    assert!(
        elapsed >= Duration::from_millis(1800) && elapsed < Duration::from_millis(4500),
        "expected ~2s idle body timeout, got {elapsed:?}"
    );
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_body_timeout");

    // 2. Headers + first SSE frame then hang -> stream aborts around 2s instead of hanging.
    let t1 = Instant::now();
    let sse_resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "m", "stream": true, "messages": [{"role": "user", "content": "hang-sse"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let sse_err = sse_resp.text().await;
    let sse_elapsed = t1.elapsed();
    assert!(sse_err.is_err(), "hung SSE stream must abort");
    assert!(
        sse_elapsed >= Duration::from_millis(1800) && sse_elapsed < Duration::from_millis(4500),
        "expected ~2s idle SSE timeout, got {sse_elapsed:?}"
    );

    // 3. Slow-but-steady SSE stream lasting > 2s total (gaps 600ms < 2s) MUST NOT be killed!
    let steady = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "m", "stream": true, "messages": [{"role": "user", "content": "slow-steady-sse"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(steady.status(), StatusCode::OK);
    let steady_text = steady.text().await.unwrap();
    assert!(
        steady_text.contains("tok0")
            && steady_text.contains("tok4")
            && steady_text.contains("[DONE]")
    );

    // 4. Subsequent normal request succeeds (permits released cleanly).
    let recovered = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "m", "messages": [{"role": "user", "content": "ok"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
}

// =========================================================================
// D-04: Non-2xx & 200 SSE gzip bombs capped without fake ledger token/cost inflation
// =========================================================================

#[tokio::test]
async fn d04_gzip_bombs_blocked_on_non_2xx_and_200_sse_without_fake_cost() {
    let err_bomb = Arc::new(gzip_bytes(&vec![b'B'; 12 * 1024 * 1024]));
    let mut sse_plain = Vec::with_capacity(12 * 1024 * 1024 + 64);
    while sse_plain.len() < 12 * 1024 * 1024 {
        sse_plain.extend_from_slice(b"data: {}\n\n");
    }
    sse_plain.extend_from_slice(b"data: [DONE]\n\n");
    let sse_bomb = Arc::new(gzip_bytes(&sse_plain));
    assert!(err_bomb.len() < 32 * 1024);
    assert!(sse_bomb.len() < 32 * 1024);

    let err_bomb_c = Arc::clone(&err_bomb);
    let sse_bomb_c = Arc::clone(&sse_bomb);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let eb = Arc::clone(&err_bomb_c);
            let sb = Arc::clone(&sse_bomb_c);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("bomb-500") {
                    let hdr = format!(
                        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        eb.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&eb).await;
                } else if req.contains("bomb-sse") {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        sb.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&sb).await;
                } else {
                    let ok = gzip_bytes(b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ok.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(&ok).await;
                }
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

    // 1. 500 + gzip bomb must abort well below 4 MiB (not pass through 12 MiB).
    let resp500 = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "gpt-4o", "messages": [{"role": "user", "content": "bomb-500"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp500.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let mut got_500 = 0usize;
    let mut err_500 = false;
    let mut stream500 = resp500;
    while let Some(res) = stream500.chunk().await.transpose() {
        match res {
            Ok(c) => got_500 += c.len(),
            Err(_) => {
                err_500 = true;
                break;
            }
        }
    }
    assert!(
        err_500,
        "500 gzip bomb stream must abort, got {got_500} bytes"
    );
    assert!(
        got_500 < 4 * 1024 * 1024,
        "500 gzip bomb leaked {got_500} bytes"
    );

    // 2. 200 SSE + gzip bomb must abort well below 12 MiB AND record 0 output tokens / $0 cost.
    let resp_sse = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": "bomb-sse"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_sse.status(), StatusCode::OK);
    let mut got_sse = 0usize;
    let mut err_sse = false;
    let mut stream_sse = resp_sse;
    while let Some(res) = stream_sse.chunk().await.transpose() {
        match res {
            Ok(c) => got_sse += c.len(),
            Err(_) => {
                err_sse = true;
                break;
            }
        }
    }
    assert!(err_sse, "200 SSE gzip bomb must abort, got {got_sse} bytes");
    assert!(
        got_sse < 4 * 1024 * 1024,
        "200 SSE gzip bomb leaked {got_sse} bytes"
    );

    // Give usage::Report::drop a brief moment to record to ledger.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let quota: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota["totals"]["output_tokens"], 0, "quota={quota}");
    assert_eq!(quota["totals"]["cost_usd"], 0.0, "quota={quota}");

    // 3. Legitimate compressed SSE still succeeds.
    let ok = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "gpt-4o", "stream": true, "messages": [{"role": "user", "content": "normal-sse"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(ok.text().await.unwrap().contains("[DONE]"));
}

// =========================================================================
// D-05 & D-06: [\w]secret] case-insensitivity & duplicate JSON key rejection
// =========================================================================

#[tokio::test]
async fn d05_and_d06_word_class_bracket_and_duplicate_json_key_guard_regressions() {
    let home = tempfile::tempdir().unwrap();
    install_guard(
        home.path(),
        r#"{"words":["TOPSECRET"],"patterns":["[\\w]secret]","(?:foo|[\\w])a]"]}"#,
    );

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(move |req: Request| {
        let hits = Arc::clone(&hits_c);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            let bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                .await
                .unwrap();
            ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
        }
    });
    let _mock = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let gw = LiveGateway::start(
        home.path(),
        &["--upstream", &upstream, "--duplicate-window-ms", "0"],
    )
    .await;
    let client = http_client();
    let url = gw.url("/v1/chat/completions");

    // D-05: Both lowercase and uppercase after [\w] + literal ']' are blocked.
    for text in ["xsecret]", "xSECRET]", "FOOA]", "xA]"] {
        let resp = client
            .post(&url)
            .json(&json!({"model": "gpt-4o", "messages": [{"role": "user", "content": text}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "text={text}");
        let v: Value = resp.json().await.unwrap();
        assert_eq!(v["error"]["code"], "block_patterns");
    }

    // D-06: Duplicate JSON keys (top-level, nested, Unicode-escaped) rejected on legacy --upstream passthrough.
    for raw in [
        r#"{"model":"gpt-4o","messages":[{"role":"user","content":"TOPSECRET"}],"messages":[{"role":"user","content":"clean"}]}"#,
        r#"{"model":"gpt-4o","messages":[{"role":"user","role":"assistant","content":"TOPSECRET"}]}"#,
        r#"{"model":"gpt-4o","messages":[{"role":"user","content":"TOPSECRET"}],"\u006dessages":[{"role":"user","content":"clean"}]}"#,
    ] {
        let resp = client
            .post(&url)
            .header(header::CONTENT_TYPE, "application/json")
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "raw={raw}");
        let v: Value = resp.json().await.unwrap();
        assert_eq!(v["error"]["code"], "guard_unscannable");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Clean non-duplicate JSON preserves original bytes verbatim.
    let clean = r#"{ "model": "gpt-4o", "messages": [{"role":"user","content":"clean"}] }"#;
    let ok = client
        .post(&url)
        .header(header::CONTENT_TYPE, "application/json")
        .body(clean)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(ok.text().await.unwrap(), clean);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

// =========================================================================
// D-07: lock_registry_dir refuses magpie.lock symlink & preserves target mode
// =========================================================================

#[cfg(unix)]
#[tokio::test]
async fn d07_registry_lock_rejects_symlink_without_chmodding_target() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let home = tempfile::tempdir().unwrap();
    run_cli_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:19999",
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "gpt-4o",
        ],
    )
    .await;

    let cfg_dir = home.path().join(".config/magpie-rust");
    let lock_path = cfg_dir.join("magpie.lock");
    let _ = fs::remove_file(&lock_path);

    let victim = home.path().join("victim-outside.txt");
    fs::write(&victim, b"untouched").unwrap();
    fs::set_permissions(&victim, fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&victim, &lock_path).unwrap();

    let out = run_cli(
        home.path(),
        &["provider", "update", "p1", "--priority", "12"],
    )
    .await;
    assert!(
        !out.status.success(),
        "provider update must fail when magpie.lock is a symlink"
    );
    let mode = fs::metadata(&victim).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o644,
        "victim file permissions must not be modified (got {mode:o})"
    );
    assert_eq!(fs::read(&victim).unwrap(), b"untouched");
}

// =========================================================================
// D-08: High-concurrency unique requests > 4096 inside default 2000ms window
// =========================================================================

#[tokio::test]
async fn d08_duplicate_tracker_evicts_oldest_under_high_unique_concurrency() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(|| async {
        Json(json!({
            "id": "chatcmpl_1",
            "object": "chat.completion",
            "model": "m",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}]
        }))
    });
    let _mock = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    // Default --duplicate-window-ms (2000ms), NOT disabled!
    let gw = LiveGateway::start(home.path(), &["--upstream", &upstream]).await;
    let client = http_client();
    let url = Arc::new(gw.url("/v1/chat/completions"));

    // Send 4,400 distinct requests across 64 concurrent workers.
    let total = 4_400usize;
    let workers = 64usize;
    let per_worker = total.div_ceil(workers);
    let mut handles = Vec::with_capacity(workers);
    for w in 0..workers {
        let client = client.clone();
        let url = Arc::clone(&url);
        handles.push(tokio::spawn(async move {
            let start = w * per_worker;
            let end = ((w + 1) * per_worker).min(total);
            let mut ok = 0usize;
            for i in start..end {
                let resp = client
                    .post(url.as_str())
                    .json(&json!({"model": "m", "messages": [{"role": "user", "content": format!("unique-{i}")}]}))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), StatusCode::OK, "unique request #{i} failed");
                let _ = resp.bytes().await.unwrap();
                ok += 1;
            }
            ok
        }));
    }
    let mut succeeded = 0usize;
    for h in handles {
        succeeded += h.await.unwrap();
    }
    assert_eq!(succeeded, total);

    // Identical retry loop is still blocked on the 4th attempt (default max_identical_requests = 3).
    let dup_payload =
        json!({"model": "m", "messages": [{"role": "user", "content": "stuck-loop"}]});
    for _ in 0..3 {
        assert_eq!(
            client
                .post(url.as_str())
                .json(&dup_payload)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let blocked = client
        .post(url.as_str())
        .json(&dup_payload)
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::BAD_REQUEST);
    let err: Value = blocked.json().await.unwrap();
    assert_eq!(err["error"]["code"], "duplicate_request");
}

// =========================================================================
// D-09 & D-10: Plugin 502 redirect accounting, isolated cooldowns, 403 caller_model_forbidden
// =========================================================================

async fn spawn_plugin_mock(model_id: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route(
            "/v1/models",
            get(move |headers: HeaderMap| async move {
                if headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
                    != Some("Bearer sk-magpie-plugin-test-value")
                {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                Json(json!({
                    "object": "list",
                    "has_more": false,
                    "data": [{
                        "id": model_id,
                        "object": "model",
                        "owned_by": model_id.split_once('/').unwrap().0,
                        "magpie_label": "Plugin Mock",
                    }]
                }))
                .into_response()
            }),
        )
        .route(
            "/v1/chat/completions",
            post(|Json(body): Json<Value>| async move {
                let text = body["messages"][0]["content"].as_str().unwrap_or_default();
                if text == "redirect" {
                    return (
                        StatusCode::FOUND,
                        [(header::LOCATION, "http://127.0.0.1:1/evil")],
                    )
                        .into_response();
                }
                if text == "rate-limit" {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        [
                            (header::RETRY_AFTER, "30"),
                            (header::HeaderName::from_static("x-ratelimit-remaining-requests"), "0"),
                        ],
                        Json(json!({"error": {"message": "slow down"}})),
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "chatcmpl_p",
                    "object": "chat.completion",
                    "model": body["model"],
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "plugin-ok"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}
                }))
                .into_response()
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    origin
}

#[tokio::test]
async fn d09_and_d10_plugin_redirect_accounting_isolated_cooldown_and_caller_403() {
    let home = tempfile::tempdir().unwrap();
    let origin_a = spawn_plugin_mock("lab-a/model-a").await;
    let origin_b = spawn_plugin_mock("lab-b/model-b").await;

    run_cli_ok(
        home.path(),
        &[
            "plugin",
            "add",
            "--gateway",
            &origin_a,
            "--key-env",
            "MAGPIE_PLUGIN_TEST_KEY",
            "--model",
            "lab-a/model-a",
        ],
    )
    .await;
    run_cli_ok(
        home.path(),
        &[
            "plugin",
            "add",
            "--gateway",
            &origin_b,
            "--key-env",
            "MAGPIE_PLUGIN_TEST_KEY",
            "--model",
            "lab-b/model-b",
        ],
    )
    .await;
    let key_out = run_cli_ok(
        home.path(),
        &["key", "add", "bob", "--models", "openai/gpt-4o"],
    )
    .await;
    let caller_key = key_out
        .split_whitespace()
        .find(|tok| tok.starts_with("mgp_"))
        .expect("expected generated mgp_ caller key")
        .to_owned();

    let gw = LiveGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();
    let url = gw.url("/v1/chat/completions");

    // D-09: 502 plugin_redirect must record completion to usage.jsonl and settle task.
    let redir = client
        .post(&url)
        .header("x-magpie-task-id", "task-redir-1")
        .json(&json!({
            "model": "plugin/lab-a/model-a",
            "messages": [{"role": "user", "content": "redirect"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(redir.status(), StatusCode::BAD_GATEWAY);
    let redir_body: Value = redir.json().await.unwrap();
    assert_eq!(redir_body["error"]["code"], "plugin_redirect");

    // Trigger explicit ledger flush before inspecting raw usage.jsonl on disk.
    let _ = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap();
    let jsonl_path = home.path().join(".config/magpie-rust/usage.jsonl");
    assert!(
        jsonl_path.exists(),
        "usage.jsonl must be written on 502 plugin_redirect"
    );
    let jsonl = fs::read_to_string(&jsonl_path).unwrap();
    let ev: Value = serde_json::from_str(jsonl.lines().next().unwrap()).unwrap();
    assert_eq!(ev["status"], 502);
    assert_eq!(ev["failed"], true);
    assert_eq!(ev["provider"], "plugin");

    // D-10a: 429 on plugin A must NOT pollute global "plugin" key; cooldown is isolated per plugin route/origin.
    let rl = client
        .post(&url)
        .json(&json!({
            "model": "plugin/lab-a/model-a",
            "messages": [{"role": "user", "content": "rate-limit"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rl.status(), StatusCode::TOO_MANY_REQUESTS);

    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cooldowns = status["cooldowns"].as_array().unwrap();
    assert_eq!(cooldowns.len(), 1, "status={status}");
    let expected_scope = format!("plugin/lab-a/model-a@{origin_a}");
    assert_eq!(cooldowns[0]["key"], expected_scope);
    assert_eq!(cooldowns[0]["provider"], expected_scope);
    assert_ne!(cooldowns[0]["key"], "plugin");

    // Plugin B remains completely unaffected.
    let ok_b = client
        .post(&url)
        .json(&json!({
            "model": "plugin/lab-b/model-b",
            "messages": [{"role": "user", "content": "hello"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_b.status(), StatusCode::OK);

    // D-10b: Caller key model whitelist rejection on plugin route returns 403 caller_model_forbidden.
    let forbidden = client
        .post(&url)
        .header("x-magpie-key", &caller_key)
        .json(&json!({
            "model": "plugin/lab-a/model-a",
            "messages": [{"role": "user", "content": "hello"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let ferr: Value = forbidden.json().await.unwrap();
    assert_eq!(ferr["error"]["code"], "caller_model_forbidden");
}
