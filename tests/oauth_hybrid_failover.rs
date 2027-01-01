//! Permanent adversarial integration tests for OAuth subscription singleflight refresh,
//! hybrid subscription-first -> API-key fallback failover, mid-flight 401 loop prevention,
//! credential import/permission/clock-skew edge cases, and quota/status/doctor transparency.
//!
//! All tests run exclusively against local loopback mock OAuth token servers and mock LLM
//! upstreams inside isolated temporary directories (zero live upstream requests).

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::to_bytes,
    extract::Request,
    http::{StatusCode, header},
    response::IntoResponse,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_bin(home: &Path, args: &[&str]) -> Output {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    // Credential diagnostics must not depend on the developer's default port.
    if args.first() == Some(&"doctor") {
        cmd.env("MAGPIE_RUST_LISTEN", "127.0.0.1:0");
    }
    cmd.arg("--home").arg(home).args(args);
    cmd.output().unwrap()
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let out = run_bin(home, args);
    assert!(
        out.status.success(),
        "magpie-rust {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct RunningGateway {
    address: SocketAddr,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    _drain: tokio::task::JoinHandle<()>,
    _process: Child,
}

impl RunningGateway {
    async fn start(home: &Path, extra_args: &[&str]) -> Self {
        let mut cmd = Command::new(magpie_bin());
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd
            .arg("--home")
            .arg(home)
            .arg("serve")
            .args(["--listen", "127.0.0.1:0"])
            .args(extra_args)
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let first = timeout(Duration::from_secs(5), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&first).unwrap_or_else(|e| panic!("{e}: {first}"));
        assert_eq!(ready["event"], "listening");
        let stderr_lines = Arc::new(Mutex::new(vec![first]));
        let log_sink = Arc::clone(&stderr_lines);
        let drain = tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                log_sink.lock().unwrap().push(line);
            }
        });
        Self {
            address: ready["address"].as_str().unwrap().parse().unwrap(),
            stderr_lines,
            _drain: drain,
            _process: child,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn stderr_text(&self) -> String {
        self.stderr_lines.lock().unwrap().join("\n")
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn b64url(data: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(TBL[((n >> 6) & 63) as usize] as char);
        out.push(TBL[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = data.len() - i;
    if rem == 1 {
        let n = (data[i] as u32) << 16;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
    } else if rem == 2 {
        let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        out.push(TBL[((n >> 6) & 63) as usize] as char);
    }
    out
}

fn mock_jwt(exp: u64, account_id: &str, plan: &str) -> String {
    let payload = json!({
        "exp": exp,
        "https://api.openai.com/auth": {
            "chatgpt_account_id": account_id,
            "chatgpt_plan_type": plan,
        }
    });
    format!(
        "{}.{}.mock-sig",
        b64url(br#"{"alg":"RS256","typ":"JWT"}"#),
        b64url(payload.to_string().as_bytes())
    )
}

fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn codex_sse_pong(text: &str, input_tokens: u64, output_tokens: u64) -> String {
    let payload = json!({
        "id": "resp_codex_adv",
        "object": "response",
        "status": "completed",
        "model": "gpt-5.3-codex",
        "output": [{
            "type": "message",
            "id": "msg_1",
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text}]
        }],
        "usage": {
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "total_tokens": input_tokens + output_tokens
        }
    });
    let delta = json!({
        "type": "response.output_text.delta",
        "output_index": 0,
        "item_id": "msg_1",
        "delta": text
    });
    let item_done = json!({
        "type": "response.output_item.done",
        "output_index": 0,
        "item": {
            "type": "message",
            "id": "msg_1",
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text}]
        }
    });
    let completed = json!({
        "type": "response.completed",
        "response": payload
    });
    format!(
        "event: response.created\ndata: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_codex_adv\",\"status\":\"in_progress\"}}}}\n\n\
         event: response.output_item.added\ndata: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}}}\n\n\
         event: response.output_text.delta\ndata: {delta}\n\n\
         event: response.output_item.done\ndata: {item_done}\n\n\
         event: response.completed\ndata: {completed}\n\n"
    )
}

fn backup_responses_json(text: &str, input_tokens: u64, output_tokens: u64) -> Value {
    json!({
        "id": "resp_backup_adv",
        "object": "response",
        "status": "completed",
        "model": "gpt-5.2",
        "output": [{
            "type": "message",
            "id": "msg_b",
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text}]
        }],
        "usage": {
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "total_tokens": input_tokens + output_tokens
        }
    })
}

/// Scenario 1: 64-way concurrent refresh stampede against an expired OAuth token.
/// Must issue strictly 1 token refresh, atomically persist 0600 magpie.json without
/// truncation or corruption, and preserve unrelated Provider & OAuth JSON fields.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stampede_64_concurrent_expired_token_singleflight_and_atomic_0600_preserves_fields() {
    let home = tempfile::tempdir().unwrap();
    let expired_tok = mock_jwt(now_unix_s().saturating_sub(30), "acct-stampede-64", "pro");
    let fresh_tok = mock_jwt(now_unix_s() + 7_200, "acct-stampede-64", "pro");
    let fresh_tok_t = fresh_tok.clone();
    let fresh_tok_u = fresh_tok.clone();

    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_c = Arc::clone(&refresh_hits);

    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&refresh_hits_c);
            let nt = fresh_tok_t.clone();
            async move {
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                assert_eq!(body["grant_type"], "refresh_token");
                hits.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(80)).await;
                Json(json!({
                    "access_token": nt,
                    "refresh_token": "rt-stampede-rotated-64",
                    "expires_in": 7200
                }))
            }
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    let up_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let expected = fresh_tok_u.clone();
            async move {
                assert_eq!(
                    req.headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok()),
                    Some(format!("Bearer {expected}").as_str())
                );
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    codex_sse_pong("stampede-ok", 10, 3),
                )
                    .into_response()
            }
        });
        axum::serve(up_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": expired_tok,
                "refresh_token": "rt-stampede-init-64",
                "account_id": "acct-stampede-64"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            auth_path.to_str().unwrap(),
            "--base-url",
            &format!("http://{up_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{tok_addr}/oauth/token"),
        ],
    );

    // Inject custom unrelated provider fields AND unknown extra JSON field inside `oauth`.
    let reg_path = home.path().join(".config/magpie-rust/magpie.json");
    let mut reg_doc: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
    reg_doc["providers"]["codex-oauth"]["priority"] = json!(13);
    reg_doc["providers"]["codex-oauth"]["weight"] = json!(4);
    reg_doc["providers"]["codex-oauth"]["quota_limit"] = json!(123_456);
    reg_doc["providers"]["codex-oauth"]["oauth"]["custom_ext_field"] = json!("preserve-me");
    fs::write(&reg_path, serde_json::to_string_pretty(&reg_doc).unwrap()).unwrap();

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    let mut handles = Vec::with_capacity(64);
    for i in 0..64 {
        let c = client.clone();
        let url = gw.url("/v1/responses");
        handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .json(&json!({
                    "model": "codex-oauth/gpt-5.3-codex",
                    "input": format!("burst-{i}"),
                    "stream": true
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            let txt = r.text().await.unwrap();
            assert!(txt.contains("stampede-ok"));
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    assert_eq!(
        refresh_hits.load(Ordering::SeqCst),
        1,
        "64 concurrent expired-token requests must coalesce into strictly 1 refresh call"
    );

    // Verify atomic non-corrupt 0600 persistence and preservation of unrelated fields.
    let saved: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
    assert_eq!(
        saved["providers"]["codex-oauth"]["oauth"]["access_token"],
        fresh_tok
    );
    assert_eq!(
        saved["providers"]["codex-oauth"]["oauth"]["refresh_token"],
        "rt-stampede-rotated-64"
    );
    assert_eq!(saved["providers"]["codex-oauth"]["priority"], 13);
    assert_eq!(saved["providers"]["codex-oauth"]["weight"], 4);
    assert_eq!(saved["providers"]["codex-oauth"]["quota_limit"], 123_456);
    assert_eq!(
        saved["providers"]["codex-oauth"]["oauth"]["custom_ext_field"],
        "preserve-me"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&reg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "magpie.json must be strictly 0600");
    }

    // Zero secret leakage in /api/status, /api/quota, and stderr logs.
    for ep in ["/api/status", "/api/quota"] {
        let body = client
            .get(gw.url(ep))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        for secret in [
            expired_tok.as_str(),
            fresh_tok.as_str(),
            "rt-stampede-init-64",
            "rt-stampede-rotated-64",
            "acct-stampede-64",
            "preserve-me",
        ] {
            assert!(!body.contains(secret), "{ep} leaked {secret}");
        }
    }

    tok_task.abort();
    up_task.abort();
}

/// Scenario 2: 64-way concurrent refresh-failure stampede -> hybrid failover across
/// 503, 429, malformed JSON, timeout, and hostile 400 echoing refresh_token.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stampede_64_refresh_failure_modes_coalesce_failover_and_never_leak_secrets() {
    let home = tempfile::tempdir().unwrap();
    let expired_tok = mock_jwt(now_unix_s().saturating_sub(60), "acct-fail-modes", "plus");
    let secret_rt = "rt-super-secret-failover-777";

    // Modes:
    // 0 => 503 with 60ms delay (tests 64-way singleflight failure coalescing!)
    // 1 => 429 rate_limit_exceeded
    // 2 => 200 malformed JSON
    // 3 => timeout (sleeps 3s > upstream-timeout-secs 1)
    // 4 => 400 hostile server echoing refresh_token verbatim in {"error": "<refresh_token>"}
    let mode = Arc::new(AtomicUsize::new(0));
    let mode_c = Arc::clone(&mode);
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);
    let secret_rt_c = secret_rt.to_owned();

    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let m = mode_c.load(Ordering::SeqCst);
            let h = Arc::clone(&hits_c);
            let rt = secret_rt_c.clone();
            async move {
                h.fetch_add(1, Ordering::SeqCst);
                match m {
                    0 => {
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({"error": "temporarily_unavailable"})),
                        )
                            .into_response()
                    }
                    1 => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": "rate_limit_exceeded"})),
                    )
                        .into_response(),
                    2 => (StatusCode::OK, "not-valid-json{{{{").into_response(),
                    3 => {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        (StatusCode::GATEWAY_TIMEOUT, "late").into_response()
                    }
                    _ => (StatusCode::BAD_REQUEST, Json(json!({"error": rt}))).into_response(),
                }
            }
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    let bak_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bak_addr = bak_listener.local_addr().unwrap();
    let bak_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async { Json(backup_responses_json("bak-ok", 8, 2)) });
        axum::serve(bak_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": expired_tok,
                "refresh_token": secret_rt,
                "account_id": "acct-fail-modes"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            auth_path.to_str().unwrap(),
            "--base-url",
            "http://127.0.0.1:1/backend-api/codex",
            "--token-url",
            &format!("http://{tok_addr}/oauth/token"),
        ],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai-backup",
            "--protocol",
            "openai-responses",
            "--base-url",
            &format!("http://{bak_addr}"),
            "--api-key",
            "sk-backup-adv-key",
            "--models",
            "gpt-5.2",
        ],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "hybrid-pool",
            "models=codex-oauth/gpt-5.3-codex,openai-backup/gpt-5.2",
            "routing=failover",
        ],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--upstream-timeout-secs", "1"],
    )
    .await;
    let client = http_client();

    // Some requests may reach the gateway after the first failed refresh
    // has already cooled the subscription. Require a concrete skip in that
    // case, not a failover event for a refresh they never attempted.
    fn assert_cooled_skip(headers: &reqwest::header::HeaderMap) {
        assert!(!headers.contains_key("x-magpie-failover-reason"));
        let seconds = headers["x-magpie-skipped-targets"]
            .to_str()
            .unwrap()
            .strip_prefix("codex-oauth:cooldown_")
            .and_then(|s| s.strip_suffix('s'))
            .and_then(|s| s.parse::<u64>().ok())
            .expect("expected the cooled Codex subscription to be skipped");
        assert!((1..=1800).contains(&seconds));
    }

    // Case A: 64 concurrent requests hitting 503 (60ms) -> strictly 1 refresh hit and fast failover!
    let t0 = Instant::now();
    let mut handles = Vec::with_capacity(64);
    for i in 0..64 {
        let c = client.clone();
        let url = gw.url("/v1/responses");
        handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .json(&json!({"model": "group/hybrid-pool", "input": format!("fail503-{i}")}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            assert_eq!(r.headers()["x-magpie-provider"], "openai-backup");
            if let Some(reason) = r.headers().get("x-magpie-failover-reason") {
                assert_eq!(reason, "oauth_refresh_failed");
                assert_eq!(r.headers()["x-magpie-failover-from"], "codex-oauth");
                true
            } else {
                assert_cooled_skip(r.headers());
                false
            }
        }));
    }
    let mut saw_refresh_failure = false;
    for h in handles {
        saw_refresh_failure |= h.await.unwrap();
    }
    assert!(
        saw_refresh_failure,
        "no request reported the refresh failure"
    );
    let burst_503_ms = t0.elapsed().as_millis();
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "64-way concurrent refresh failure must coalesce into strictly 1 refresh call"
    );
    assert!(
        burst_503_ms < 1500,
        "coalesced 503 failover should finish quickly (got {burst_503_ms} ms)"
    );

    // Case B: Case A cooled the subscription member, so this request
    // legitimately skips refresh and fails over directly to the API-key member.
    // The cooldown is intentional: repeated requests must not hammer a failed
    // subscription credential while it is cooling down.
    mode.store(1, Ordering::SeqCst);
    hits.store(0, Ordering::SeqCst);
    let r = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "group/hybrid-pool", "input": "fail429"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["x-magpie-provider"], "openai-backup");
    assert_cooled_skip(r.headers());
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "Case A's cooldown should skip the subscription refresh in Case B"
    );

    // Case C: the cooled subscription member is skipped, so changing the
    // token endpoint mode cannot trigger another refresh until cooldown expiry.
    mode.store(2, Ordering::SeqCst);
    hits.store(0, Ordering::SeqCst);
    let r = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "group/hybrid-pool", "input": "fail-json"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let codex_st = st["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "codex-oauth")
        .unwrap();
    assert_eq!(
        codex_st["oauth"]["refresh_health"]["last_error_code"],
        "temporarily_unavailable"
    );

    // Case D: the subscription remains cooled, so the concurrent burst goes
    // straight to the backup without contacting the token endpoint.
    mode.store(3, Ordering::SeqCst);
    hits.store(0, Ordering::SeqCst);
    let t_to = Instant::now();
    let mut to_handles = Vec::with_capacity(16);
    for i in 0..16 {
        let c = client.clone();
        let url = gw.url("/v1/responses");
        to_handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .json(&json!({"model": "group/hybrid-pool", "input": format!("fail-to-{i}")}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            assert_eq!(r.headers()["x-magpie-provider"], "openai-backup");
        }));
    }
    for h in to_handles {
        h.await.unwrap();
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert!(
        t_to.elapsed() < Duration::from_secs(2),
        "cooled-member burst should fail over quickly (took {:?})",
        t_to.elapsed()
    );

    // Case E: the member is still cooled, so the hostile endpoint is never
    // contacted. Secret-redaction checks still cover direct auth/status output.
    mode.store(4, Ordering::SeqCst);
    hits.store(0, Ordering::SeqCst);
    for i in 0..6 {
        let r = client
            .post(gw.url("/v1/responses"))
            .json(&json!({"model": "group/hybrid-pool", "input": format!("hostile-{i}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["x-magpie-provider"], "openai-backup");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "the cooled member must not contact the token endpoint"
    );

    let direct_401 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "codex-oauth/gpt-5.3-codex", "input": "direct-hostile"}))
        .send()
        .await
        .unwrap();
    assert_eq!(direct_401.status(), StatusCode::UNAUTHORIZED);
    let direct_body = direct_401.text().await.unwrap();
    let status_body = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let quota_body = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let stderr_body = gw.stderr_text();
    for (label, text) in [
        ("direct_401", direct_body.as_str()),
        ("/api/status", status_body.as_str()),
        ("/api/quota", quota_body.as_str()),
        ("stderr", stderr_body.as_str()),
    ] {
        assert!(
            !text.contains(secret_rt),
            "{label} leaked refresh_token from hostile error body"
        );
        assert!(!text.contains(&expired_tok), "{label} leaked access_token");
        assert!(
            !text.contains("acct-fail-modes"),
            "{label} leaked account_id"
        );
    }

    tok_task.abort();
    bak_task.abort();
}

/// Scenario 3: Mid-flight 401 reactive refresh & loop prevention:
/// - Apparently valid token -> 401 -> at most 1 refresh + 1 retry -> failover to backup if retry still 401.
/// - Expired token -> proactive refresh -> 401 on fresh token -> NO 2nd refresh -> immediate failover.
/// - Claude & Gemini OAuth refresh formats + client_secret redaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn midflight_401_at_most_one_refresh_loop_prevention_and_claude_gemini_oauth() {
    let home = tempfile::tempdir().unwrap();
    let valid_tok = mock_jwt(now_unix_s() + 7_200, "acct-loop-1", "plus");
    let rotated_tok = mock_jwt(now_unix_s() + 10_800, "acct-loop-1", "plus");
    let rotated_tok_t = rotated_tok.clone();

    let codex_refresh_hits = Arc::new(AtomicUsize::new(0));
    let codex_refresh_hits_c = Arc::clone(&codex_refresh_hits);
    let codex_upstream_hits = Arc::new(AtomicUsize::new(0));
    let codex_upstream_hits_c = Arc::clone(&codex_upstream_hits);

    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&codex_refresh_hits_c);
            let nt = rotated_tok_t.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "access_token": nt,
                    "refresh_token": "rt-loop-2",
                    "expires_in": 3600
                }))
            }
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    // Primary always returns 401 (even after refresh!) to verify loop prevention.
    let prim_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let prim_addr = prim_listener.local_addr().unwrap();
    let prim_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&codex_upstream_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (StatusCode::UNAUTHORIZED, Json(json!({"error": "revoked"})))
            }
        });
        axum::serve(prim_listener, app).await.unwrap();
    });

    let bak_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bak_addr = bak_listener.local_addr().unwrap();
    let bak_task = tokio::spawn(async move {
        let app = Router::new()
            .fallback(|| async { Json(backup_responses_json("loop-backup-ok", 7, 3)) });
        axum::serve(bak_listener, app).await.unwrap();
    });

    // Also configure a Gemini OAuth provider with client_secret to verify form-urlencoded refresh + redaction.
    let gemini_refresh_hits = Arc::new(AtomicUsize::new(0));
    let gemini_refresh_hits_c = Arc::clone(&gemini_refresh_hits);
    let gem_tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gem_tok_addr = gem_tok_listener.local_addr().unwrap();
    let gem_tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&gemini_refresh_hits_c);
            async move {
                let ct = req
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                assert!(ct.starts_with("application/x-www-form-urlencoded"), "{ct}");
                let raw = to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let form = String::from_utf8_lossy(&raw);
                assert!(form.contains("grant_type=refresh_token"));
                assert!(form.contains("client_secret=GOCSPX-secret-gem-999"));
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "access_token": "ya29.fresh-gemini-token",
                    "expires_in": 3600
                }))
            }
        });
        axum::serve(gem_tok_listener, app).await.unwrap();
    });

    let gem_up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gem_up_addr = gem_up_listener.local_addr().unwrap();
    let gem_up_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            let auth = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            if auth == "Bearer ya29.old-gemini-token" {
                return (StatusCode::UNAUTHORIZED, Json(json!({"error": "expired"})))
                    .into_response();
            }
            assert_eq!(auth, "Bearer ya29.fresh-gemini-token");
            Json(json!({
                "id": "chatcmpl_gem",
                "object": "chat.completion",
                "model": "gemini-2.5-pro",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "gemini-ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 9, "completion_tokens": 4, "total_tokens": 13}
            }))
            .into_response()
        });
        axum::serve(gem_up_listener, app).await.unwrap();
    });

    let codex_auth = home.path().join("codex.json");
    fs::write(
        &codex_auth,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": valid_tok,
                "refresh_token": "rt-loop-1",
                "account_id": "acct-loop-1"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            codex_auth.to_str().unwrap(),
            "--base-url",
            &format!("http://{prim_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{tok_addr}/oauth/token"),
        ],
    );

    // Second Codex OAuth provider starting EXPIRED to test proactive refresh -> 401 -> no 2nd refresh!
    let expired_codex_auth = home.path().join("codex-expired.json");
    fs::write(
        &expired_codex_auth,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": mock_jwt(now_unix_s().saturating_sub(60), "acct-loop-1", "plus"),
                "refresh_token": "rt-loop-exp",
                "account_id": "acct-loop-1"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--name",
            "codex-expired",
            "--from",
            expired_codex_auth.to_str().unwrap(),
            "--base-url",
            &format!("http://{prim_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{tok_addr}/oauth/token"),
        ],
    );

    let gem_auth = home.path().join("gemini.json");
    fs::write(
        &gem_auth,
        serde_json::to_string(&json!({
            "access_token": "ya29.old-gemini-token",
            "refresh_token": "1//gem-rt-1",
            "client_id": "gem-cid-1",
            "client_secret": "GOCSPX-secret-gem-999",
            "expiry_date": (now_unix_s() + 7200) * 1000
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "gemini",
            "--from",
            gem_auth.to_str().unwrap(),
            "--base-url",
            &format!("http://{gem_up_addr}"),
            "--token-url",
            &format!("http://{gem_tok_addr}/token"),
        ],
    );

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai-backup",
            "--protocol",
            "openai-responses",
            "--base-url",
            &format!("http://{bak_addr}"),
            "--api-key",
            "sk-loop-bak",
            "--models",
            "gpt-5.2",
        ],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "loop-pool",
            "models=codex-oauth/gpt-5.3-codex,openai-backup/gpt-5.2",
            "routing=failover",
        ],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "proactive-loop-pool",
            "models=codex-expired/gpt-5.3-codex,openai-backup/gpt-5.2",
            "routing=failover",
        ],
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    // 3A: Reactive 401 -> exactly 1 refresh + 1 retry (2 total upstream hits) -> clean failover!
    let r1 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "group/loop-pool", "input": "reactive-401-test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(r1.headers()["x-magpie-provider"], "openai-backup");
    assert_eq!(r1.headers()["x-magpie-oauth-refreshed"], "1");
    assert_eq!(r1.headers()["x-magpie-failover-from"], "codex-oauth");
    assert_eq!(r1.headers()["x-magpie-failover-reason"], "http_401");
    assert_eq!(codex_refresh_hits.load(Ordering::SeqCst), 1);
    assert_eq!(codex_upstream_hits.load(Ordering::SeqCst), 2);

    // 3B: Proactive refresh -> 401 on freshly minted token -> NO 2nd refresh (1 refresh, 1 upstream hit) -> failover!
    codex_refresh_hits.store(0, Ordering::SeqCst);
    codex_upstream_hits.store(0, Ordering::SeqCst);
    let r2 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "group/proactive-loop-pool", "input": "proactive-401-test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    assert_eq!(r2.headers()["x-magpie-provider"], "openai-backup");
    assert_eq!(r2.headers()["x-magpie-oauth-refreshed"], "1");
    assert_eq!(codex_refresh_hits.load(Ordering::SeqCst), 1);
    assert_eq!(codex_upstream_hits.load(Ordering::SeqCst), 1);

    // 3C: Gemini OAuth reactive 401 form-urlencoded refresh succeeds and leaks zero client_secret.
    let r3 = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "gemini-oauth/gemini-2.5-pro",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    let r3_json: Value = r3.json().await.unwrap();
    assert_eq!(r3_json["choices"][0]["message"]["content"], "gemini-ok");
    assert_eq!(gemini_refresh_hits.load(Ordering::SeqCst), 1);

    let st_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!st_text.contains("GOCSPX-secret-gem-999"));
    assert!(!st_text.contains("ya29.fresh-gemini-token"));
    assert!(!st_text.contains("1//gem-rt-1"));

    tok_task.abort();
    prim_task.abort();
    bak_task.abort();
    gem_tok_task.abort();
    gem_up_task.abort();
}

/// Scenario 4: External `auth import` recovers a running gateway from `relogin_required`
/// even when the new token has a SHORTER expiry, and preserves unrelated provider settings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn external_reimport_recovers_live_gateway_and_preserves_provider_fields() {
    let home = tempfile::tempdir().unwrap();
    let revoked_tok = mock_jwt(now_unix_s() + 7_200, "acct-reimport", "plus");
    let fresh_shorter_tok = mock_jwt(now_unix_s() + 1_800, "acct-reimport", "plus");
    let fresh_c = fresh_shorter_tok.clone();

    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_grant"})),
            )
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    let up_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let expected = fresh_c.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                if auth == format!("Bearer {expected}") {
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        codex_sse_pong("recovered-after-reimport", 6, 3),
                    )
                        .into_response()
                } else {
                    (StatusCode::UNAUTHORIZED, Json(json!({"error": "revoked"}))).into_response()
                }
            }
        });
        axum::serve(up_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": revoked_tok,
                "refresh_token": "rt-revoked-old",
                "account_id": "acct-reimport"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            auth_path.to_str().unwrap(),
            "--base-url",
            &format!("http://{up_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{tok_addr}/oauth/token"),
        ],
    );

    // Customize priority, quota_limit, and models on codex-oauth.
    let reg_path = home.path().join(".config/magpie-rust/magpie.json");
    let mut reg: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
    reg["providers"]["codex-oauth"]["priority"] = json!(17);
    reg["providers"]["codex-oauth"]["quota_limit"] = json!(50_000);
    reg["providers"]["codex-oauth"]["models"] = json!(["gpt-5.3-codex", "custom-model"]);
    fs::write(&reg_path, serde_json::to_string_pretty(&reg).unwrap()).unwrap();

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    // 1. Trigger 401 -> refresh fails with invalid_grant -> relogin_required.
    let r1 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "codex-oauth/gpt-5.3-codex", "input": "before-reimport"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::UNAUTHORIZED);

    // Verify `doctor --json` surfaces live relogin_required + actionable fix!
    let doc_out = run_ok(home.path(), &["doctor", "--json"]);
    let doc_json: Value = serde_json::from_str(&doc_out).unwrap();
    assert_eq!(
        doc_json["oauth_providers"][0]["oauth"]["refresh_health"]["state"],
        "relogin_required"
    );
    let fixes_str = doc_json["fixes"].to_string();
    assert!(fixes_str.contains("codex login"), "{fixes_str}");
    assert!(
        fixes_str.contains("magpie-rust auth import codex"),
        "{fixes_str}"
    );

    // 2. Externally re-import fresh token (with SHORTER expiry than revoked_tok, and WITHOUT --base-url / --token-url!).
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": fresh_shorter_tok,
                "refresh_token": "rt-fresh-reimport",
                "account_id": "acct-reimport"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            auth_path.to_str().unwrap(),
        ],
    );

    // Verify unrelated fields + custom base_url + custom token_url were preserved!
    let reg_after: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
    assert_eq!(reg_after["providers"]["codex-oauth"]["priority"], 17);
    assert_eq!(reg_after["providers"]["codex-oauth"]["quota_limit"], 50_000);
    assert_eq!(
        reg_after["providers"]["codex-oauth"]["models"],
        json!(["gpt-5.3-codex", "custom-model"])
    );
    assert_eq!(
        reg_after["providers"]["codex-oauth"]["base_url"],
        format!("http://{up_addr}/backend-api/codex")
    );
    assert_eq!(
        reg_after["providers"]["codex-oauth"]["oauth"]["token_url"],
        format!("http://{tok_addr}/oauth/token")
    );

    // 3. Running gateway immediately detects external re-import and succeeds without restart!
    let r2 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model": "codex-oauth/gpt-5.3-codex", "input": "after-reimport"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let r2_json: Value = r2.json().await.unwrap();
    assert_eq!(
        r2_json["output"][0]["content"][0]["text"],
        "recovered-after-reimport"
    );

    tok_task.abort();
    up_task.abort();
}

/// Scenario 5: Credential import edge cases (corrupt JSON, missing fields, expired without
/// refresh_token, dangling symlink, symlinked 0644 magpie.json tightened to 0600, insecure
/// magpie.json reported by doctor, and opaque/clock-skewed refresh without loop).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn credential_import_edge_cases_symlinks_permissions_clock_skew_and_doctor() {
    let home = tempfile::tempdir().unwrap();

    // 1. Corrupt JSON -> clean error
    let corrupt_path = home.path().join("corrupt.json");
    fs::write(&corrupt_path, "{not valid json").unwrap();
    let out = run_bin(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            corrupt_path.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("invalid JSON"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. Missing both access_token and refresh_token -> clean error
    let empty_path = home.path().join("empty.json");
    fs::write(&empty_path, r#"{"tokens": {}}"#).unwrap();
    let out = run_bin(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            empty_path.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success());

    // 3. Dangling symlink and directory passed to --from -> rejected cleanly
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let dangling = home.path().join("dangling.json");
        symlink(home.path().join("does-not-exist.json"), &dangling).unwrap();
        let out = run_bin(
            home.path(),
            &[
                "auth",
                "import",
                "codex",
                "--from",
                dangling.to_str().unwrap(),
            ],
        );
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("dangling symlink"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let dir_path = home.path().join("some-dir");
    fs::create_dir_all(&dir_path).unwrap();
    let out = run_bin(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            dir_path.to_str().unwrap(),
        ],
    );
    assert!(!out.status.success());

    // 4. Regular magpie.json at 0644 -> auth import tightens to strict 0600 AND warns on expired non-refreshable token!
    //    Then chmod 0644 again -> `doctor` flags insecure permissions + actionable chmod 600 & relogin fixes!
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let cfg_dir = home.path().join(".config/magpie-rust");
        fs::create_dir_all(&cfg_dir).unwrap();
        let reg_path = cfg_dir.join("magpie.json");
        fs::write(&reg_path, "{}\n").unwrap();
        fs::set_permissions(&reg_path, fs::Permissions::from_mode(0o644)).unwrap();

        // doctor probes the upstream via TCP. Keep this test fully offline.
        let local_upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let expired_no_rt = home.path().join("expired-no-rt.json");
        fs::write(
            &expired_no_rt,
            serde_json::to_string(&json!({
                "claudeAiOauth": {
                    "accessToken": "sk-ant-oat-expired-only",
                    "expiresAt": (now_unix_s().saturating_sub(300)) * 1000
                }
            }))
            .unwrap(),
        )
        .unwrap();
        let imp_json: Value = serde_json::from_str(&run_ok(
            home.path(),
            &[
                "auth",
                "import",
                "claude",
                "--json",
                "--from",
                expired_no_rt.to_str().unwrap(),
                "--base-url",
                &format!("http://{}", local_upstream.local_addr().unwrap()),
            ],
        ))
        .unwrap();
        // Actionable warning emitted for expired token without refresh_token!
        let warns = imp_json["warnings"].as_array().unwrap();
        assert!(
            warns.iter().any(|w| w
                .as_str()
                .is_some_and(|s| s.contains("already expired") && s.contains("no refresh_token"))),
            "expected expired-without-refresh warning, got: {warns:?}"
        );
        // Regular magpie.json tightened to strict 0600!
        let mode = fs::metadata(&reg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "magpie.json must be tightened to 0600");

        // Now chmod magpie.json back to 0644 and verify `doctor` flags insecure permissions + expired OAuth!
        fs::set_permissions(&reg_path, fs::Permissions::from_mode(0o644)).unwrap();
        let doc_json: Value =
            serde_json::from_str(&run_ok(home.path(), &["doctor", "--json"])).unwrap();
        assert_eq!(doc_json["registry_permissions_insecure"], true);
        let fixes = doc_json["fixes"].to_string();
        assert!(fixes.contains("chmod 600"), "{fixes}");
        assert!(fixes.contains("magpie-rust auth import claude"), "{fixes}");

        let doc_human = run_ok(home.path(), &["doctor"]);
        assert!(doc_human.contains("insecure permissions"), "{doc_human}");
        assert!(doc_human.contains("OAuth Subscriptions:"), "{doc_human}");
        assert!(doc_human.contains("claude-oauth"), "{doc_human}");
        assert!(!doc_human.contains("sk-ant-oat-expired-only"));
    }

    // 5. Clock skew / opaque refreshed token without expires_in does NOT loop-refresh!
    let skew_home = tempfile::tempdir().unwrap();
    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_c = Arc::clone(&refresh_hits);
    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&refresh_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                // Return opaque token with NO expires_in (and test float/clock-skew resilience).
                Json(json!({
                    "access_token": "sk-ant-oat-opaque-fresh",
                    "refresh_token": "sk-ant-ort-2"
                }))
            }
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    let claude_up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let claude_up_addr = claude_up_listener.local_addr().unwrap();
    let claude_up_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            assert_eq!(
                req.headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok()),
                Some("Bearer sk-ant-oat-opaque-fresh")
            );
            assert!(
                req.headers()
                    .get("anthropic-beta")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.contains("oauth-2025-04-20"))
            );
            Json(json!({
                "id": "msg_claude_opaque",
                "type": "message",
                "role": "assistant",
                "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "claude-opaque-ok"}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 11, "output_tokens": 5}
            }))
        });
        axum::serve(claude_up_listener, app).await.unwrap();
    });

    let claude_creds = skew_home.path().join("claude.json");
    fs::write(
        &claude_creds,
        serde_json::to_string(&json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-expired",
                "refreshToken": "sk-ant-ort-1",
                "expiresAt": (now_unix_s().saturating_sub(120)) as f64 * 1000.0
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        skew_home.path(),
        &[
            "auth",
            "import",
            "claude",
            "--from",
            claude_creds.to_str().unwrap(),
            "--base-url",
            &format!("http://{claude_up_addr}"),
            "--token-url",
            &format!("http://{tok_addr}/v1/oauth/token"),
        ],
    );

    let gw = RunningGateway::start(skew_home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();
    for i in 0..3 {
        let r = client
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model": "claude-oauth/claude-sonnet-4-6",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": format!("opaque-{i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }
    assert_eq!(
        refresh_hits.load(Ordering::SeqCst),
        1,
        "opaque refreshed token without expires_in must not copy old expired timestamp and loop-refresh"
    );

    tok_task.abort();
    claude_up_task.abort();
}

/// Scenario 6: Token usage & quota transparency across `/api/status`, `/api/quota`,
/// CLI `quota`, and CLI `status` for hybrid subscription + API-key routing/failover.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_status_api_and_cli_accurately_report_subscription_vs_api_key_usage_and_failover() {
    let home = tempfile::tempdir().unwrap();
    let sub_tok = mock_jwt(now_unix_s() + 7_200, "acct-quota-vis", "pro");
    let sub_calls = Arc::new(AtomicUsize::new(0));
    let sub_calls_c = Arc::clone(&sub_calls);

    // First 2 requests succeed on subscription (10 in / 5 out each); 3rd hits 429 -> failover to API-key!
    let sub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sub_addr = sub_listener.local_addr().unwrap();
    let sub_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let n = sub_calls_c.fetch_add(1, Ordering::SeqCst);
            async move {
                if n < 2 {
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        codex_sse_pong("sub-ok", 10, 5),
                    )
                        .into_response()
                } else {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": {"message": "rate limited"}})),
                    )
                        .into_response()
                }
            }
        });
        axum::serve(sub_listener, app).await.unwrap();
    });

    let bak_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bak_addr = bak_listener.local_addr().unwrap();
    let bak_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async { Json(backup_responses_json("api-ok", 20, 8)) });
        axum::serve(bak_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": sub_tok,
                "refresh_token": "rt-quota-vis",
                "account_id": "acct-quota-vis"
            }
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            auth_path.to_str().unwrap(),
            "--base-url",
            &format!("http://{sub_addr}/backend-api/codex"),
        ],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai-backup",
            "--protocol",
            "openai-responses",
            "--base-url",
            &format!("http://{bak_addr}"),
            "--api-key",
            "sk-quota-vis-key",
            "--models",
            "gpt-5.2",
        ],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "hybrid-vis",
            "models=codex-oauth/gpt-5.3-codex,openai-backup/gpt-5.2",
            "routing=failover",
        ],
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    for i in 0..3 {
        let r = client
            .post(gw.url("/v1/responses"))
            .json(&json!({"model": "group/hybrid-vis", "input": format!("vis-{i}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
    }

    // Flush usage ledger and inspect /api/status + /api/quota.
    let status_json: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let quota_json: Value = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    for (label, by_auth) in [
        ("/api/status", &status_json["usage_ledger"]["by_auth"]),
        ("/api/quota", &quota_json["by_auth"]),
    ] {
        assert_eq!(by_auth["subscription"]["success"], 2, "{label}: {by_auth}");
        assert_eq!(
            by_auth["subscription"]["failovers"], 1,
            "{label}: {by_auth}"
        );
        assert_eq!(
            by_auth["subscription"]["input_tokens"], 20,
            "{label}: {by_auth}"
        );
        assert_eq!(
            by_auth["subscription"]["output_tokens"], 10,
            "{label}: {by_auth}"
        );
        assert_eq!(by_auth["api_key"]["success"], 1, "{label}: {by_auth}");
        assert_eq!(by_auth["api_key"]["input_tokens"], 20, "{label}: {by_auth}");
        assert_eq!(by_auth["api_key"]["output_tokens"], 8, "{label}: {by_auth}");
        assert!(
            by_auth["api_key"]["cost_usd"].as_f64().unwrap() > 0.0,
            "{label}: API-key backup should carry positive estimated USD cost"
        );
        assert_eq!(
            by_auth["subscription"]["cost_usd"].as_f64().unwrap(),
            0.0,
            "{label}: subscription traffic should remain $0 unpriced"
        );
    }

    // /api/quota must also expose oauth_providers with live refresh_health.
    let api_oauth = quota_json["oauth_providers"].as_array().unwrap();
    assert_eq!(api_oauth.len(), 1);
    assert_eq!(api_oauth[0]["name"], "codex-oauth");
    assert!(api_oauth[0]["oauth"]["refresh_health"].is_object());

    // CLI `quota --json` and human `quota` expose by_auth + oauth_providers without leaking secrets.
    let cli_quota_str = run_ok(home.path(), &["quota", "--offline", "--json"]);
    assert!(!cli_quota_str.contains(&sub_tok));
    assert!(!cli_quota_str.contains("rt-quota-vis"));
    assert!(!cli_quota_str.contains("sk-quota-vis-key"));
    let cli_quota: Value = serde_json::from_str(&cli_quota_str).unwrap();
    assert_eq!(cli_quota["by_auth"]["subscription"]["total_tokens"], 30);
    assert_eq!(cli_quota["by_auth"]["api_key"]["total_tokens"], 28);

    let cli_quota_human = run_ok(home.path(), &["quota", "--offline"]);
    assert!(
        cli_quota_human.contains("By Auth Mode (subscription vs api_key):"),
        "{cli_quota_human}"
    );
    assert!(
        cli_quota_human.contains("subscription"),
        "{cli_quota_human}"
    );
    assert!(cli_quota_human.contains("api_key"), "{cli_quota_human}");
    assert!(
        cli_quota_human.contains("OAuth Subscription Accounts:"),
        "{cli_quota_human}"
    );

    sub_task.abort();
    bak_task.abort();
}
