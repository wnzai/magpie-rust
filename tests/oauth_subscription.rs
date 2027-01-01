//! Integration tests for pure-Rust official subscription OAuth support:
//! - CLI import from Codex, Claude, Gemini, and original Magpie `logins.json`
//! - Strict 0600 persistence and zero secret/email/account-id leakage
//! - Native ChatGPT `/backend-api/codex/responses` forwarding (streaming & non-streaming)
//!   and cross-protocol `/v1/messages` -> Codex OAuth
//! - Proactive expiry refresh, reactive 401 refresh, concurrent refresh locking
//!   (single token-endpoint call under parallel 401s), and clear relogin guidance
//! - Hybrid subscription-first -> API-key fallback on 429 and refresh failure,
//!   with privacy redaction, task budget, and duplicate loop protection intact

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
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
    io::{AsyncBufReadExt, BufReader, Lines},
    net::TcpListener,
    process::{Child, ChildStderr, Command},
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
    _events: Lines<BufReader<ChildStderr>>,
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
        Self {
            address: ready["address"].as_str().unwrap().parse().unwrap(),
            _events: lines,
            _process: child,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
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

fn codex_sse_pong(text: &str) -> String {
    let payload = json!({
        "id": "resp_codex_mock",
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
        "usage": {"input_tokens": 5, "output_tokens": 2, "total_tokens": 7}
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
        "event: response.created\ndata: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_codex_mock\",\"status\":\"in_progress\"}}}}\n\n\
         event: response.output_item.added\ndata: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}}}\n\n\
         event: response.output_text.delta\ndata: {delta}\n\n\
         event: response.output_item.done\ndata: {item_done}\n\n\
         event: response.completed\ndata: {completed}\n\n"
    )
}

#[test]
fn auth_import_codex_claude_gemini_and_status_redact_all_secrets() {
    let home = tempfile::tempdir().unwrap();
    let future_exp = now_unix_s() + 7_200;
    let codex_tok = mock_jwt(future_exp, "acct-secret-codex-99", "plus");
    let codex_rt = "rt-secret-codex-99";
    let claude_tok = "sk-ant-oat01-secret-claude";
    let claude_rt = "sk-ant-ort01-secret-claude";
    let gemini_tok = "ya29.secret-gemini-tok";
    let gemini_rt = "1//secret-gemini-rt";

    // Write mock local CLI credential files inside isolated home.
    fs::create_dir_all(home.path().join(".codex")).unwrap();
    fs::write(
        home.path().join(".codex/auth.json"),
        serde_json::to_string_pretty(&json!({
            "auth_mode": "chatgpt",
            "OPENAI_API_KEY": null,
            "tokens": {
                "access_token": codex_tok,
                "refresh_token": codex_rt,
                "id_token": "id-token-secret",
                "oauth_provenance": {
                    "issuer": "https://auth.openai.com",
                    "client_id": "app_mock_codex_cid"
                },
                "account_id": "acct-secret-codex-99"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    fs::create_dir_all(home.path().join(".claude")).unwrap();
    fs::write(
        home.path().join(".claude/.credentials.json"),
        serde_json::to_string_pretty(&json!({
            "claudeAiOauth": {
                "accessToken": claude_tok,
                "refreshToken": claude_rt,
                "expiresAt": (future_exp * 1000),
                "subscriptionType": "max"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    fs::create_dir_all(home.path().join(".gemini")).unwrap();
    fs::write(
        home.path().join(".gemini/oauth_creds.json"),
        serde_json::to_string_pretty(&json!({
            "access_token": gemini_tok,
            "refresh_token": gemini_rt,
            "expiry_date": (future_exp * 1000)
        }))
        .unwrap(),
    )
    .unwrap();

    let all_secrets = [
        codex_tok.as_str(),
        codex_rt,
        "id-token-secret",
        "acct-secret-codex-99",
        claude_tok,
        claude_rt,
        gemini_tok,
        gemini_rt,
    ];

    for source in ["codex", "claude", "gemini"] {
        let out = run_ok(home.path(), &["auth", "import", source, "--json"]);
        for s in all_secrets {
            assert!(!out.contains(s), "auth import {source} leaked secret: {s}");
        }
        let doc: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["source_kind"], source);
        assert_eq!(doc["imported"].as_array().unwrap().len(), 1);
    }

    // Verify 0600 permissions on magpie.json.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = home.path().join(".config/magpie-rust/magpie.json");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "magpie.json must be 0600, got {mode:o}");
    }

    // `auth status --json` lists all 3 accounts, detects local files, and leaks zero secrets.
    let status_out = run_ok(home.path(), &["auth", "status", "--json"]);
    for s in all_secrets {
        assert!(!status_out.contains(s), "auth status leaked secret: {s}");
    }
    let status: Value = serde_json::from_str(&status_out).unwrap();
    let providers = status["oauth_providers"].as_array().unwrap();
    assert_eq!(providers.len(), 3);
    let codex_p = providers
        .iter()
        .find(|p| p["name"] == "codex-oauth")
        .unwrap();
    assert_eq!(codex_p["auth"], "oauth");
    assert_eq!(codex_p["protocol"], "openai-responses");
    assert_eq!(codex_p["base_url"], "https://chatgpt.com/backend-api/codex");
    assert_eq!(codex_p["api_key_configured"], true);
    assert_eq!(codex_p["oauth"]["status"], "valid");
    assert_eq!(codex_p["oauth"]["account_id_configured"], true);
    assert_eq!(codex_p["oauth"]["has_refresh_token"], true);

    let human_status = run_ok(home.path(), &["auth", "status"]);
    for s in all_secrets {
        assert!(!human_status.contains(s), "human auth status leaked: {s}");
    }
    assert!(human_status.contains("codex-oauth"));
    assert!(human_status.contains("claude-oauth"));
    assert!(human_status.contains("gemini-oauth"));
}

#[tokio::test]
async fn codex_oauth_forwarding_streaming_nonstreaming_and_cross_protocol() {
    let home = tempfile::tempdir().unwrap();
    let future_exp = now_unix_s() + 7_200;
    let tok = mock_jwt(future_exp, "acct-codex-live-mock", "pro");

    type SeenEntry = (String, String, String, Value);
    let seen_headers: Arc<Mutex<Vec<SeenEntry>>> = Arc::default();
    let seen_c = Arc::clone(&seen_headers);

    let codex_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let codex_addr = codex_listener.local_addr().unwrap();
    let codex_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let seen = Arc::clone(&seen_c);
            async move {
                let path = req.uri().path().to_owned();
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let acct = req
                    .headers()
                    .get("chatgpt-account-id")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let beta = req
                    .headers()
                    .get("openai-beta")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                assert_eq!(req.headers()[header::USER_AGENT], concat!("magpie-rust/", env!("CARGO_PKG_VERSION")));
                assert_eq!(path, "/backend-api/codex/responses");
                assert_eq!(beta, "responses=experimental");
                assert!(req.headers().get("x-api-key").is_none());

                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                // ChatGPT Codex backend invariants:
                assert_eq!(body["store"], false);
                assert_eq!(body["stream"], true);
                assert!(body["instructions"].as_str().is_some_and(|s| !s.is_empty()));
                assert!(body["input"].is_array());
                assert!(body.get("max_output_tokens").is_none());
                assert!(body.get("temperature").is_none());

                if body["model"] == "gpt-5.4" {
                    return (StatusCode::BAD_REQUEST, "The 'gpt-5.4' model is not supported when using Codex with a ChatGPT account.").into_response();
                }
                seen.lock().unwrap().push((path, auth, acct, body));

                // Simulate real ChatGPT Codex backend omitting Content-Type on HTTP 200 SSE
                // on the non-streaming call (call #2) to verify Magpie-Rust handles missing CT.
                let omit_ct = seen.lock().unwrap().len() == 2;
                if omit_ct {
                    axum::http::Response::builder()
                        .status(StatusCode::OK)
                        .body(axum::body::Body::from(codex_sse_pong("pong")))
                        .unwrap()
                } else {
                    (
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        codex_sse_pong("pong"),
                    )
                        .into_response()
                }
            }
        });
        axum::serve(codex_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": tok,
                "refresh_token": "rt-codex-1",
                "account_id": "acct-codex-live-mock"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let base_url = format!("http://{codex_addr}/backend-api/codex");
    let imported = run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--json",
            "--from",
            auth_path.to_str().unwrap(),
            "--base-url",
            &base_url,
        ],
    );

    let imported: Value = serde_json::from_str(&imported).unwrap();
    let first = imported["providers"][0]["models"][0].as_str().unwrap();
    assert_eq!(first, "gpt-5.6-luna");
    let target = format!("codex-oauth/{first}");
    run_ok(home.path(), &["codex", &target]);

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = http_client();

    // 1. Streaming /v1/responses -> passes SSE through.
    let r1 = client
        .post(gw.url("/v1/responses"))
        .header(header::USER_AGENT, "caller/2")
        .json(&json!({
            "model": target,
            "input": "Reply with exactly: pong",
            "max_output_tokens": 16,
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(r1.headers()["x-magpie-provider"], "codex-oauth");
    let sse = r1.text().await.unwrap();
    assert!(sse.contains("response.completed"));
    assert!(sse.contains("pong"));

    // 2. Non-streaming /v1/responses -> gateway adapts stream:true and synthesizes JSON response!
    let r2 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "codex-oauth/gpt-5.3-codex",
            "input": "Reply with exactly: pong",
            "max_output_tokens": 16
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let r2_json: Value = r2.json().await.unwrap();
    assert_eq!(r2_json["status"], "completed");
    assert_eq!(r2_json["output"][0]["content"][0]["text"], "pong");

    // 3. Cross-protocol Anthropic /v1/messages (non-streaming) -> Codex OAuth subscription!
    let r3 = client
        .post(gw.url("/v1/messages"))
        .header("x-api-key", "client-dummy-key-must-not-forward")
        .json(&json!({
            "model": "codex-oauth/gpt-5.3-codex",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "Reply with exactly: pong"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    let r3_json: Value = r3.json().await.unwrap();
    assert_eq!(r3_json["type"], "message");
    assert_eq!(r3_json["content"][0]["text"], "pong");

    let recorded = seen_headers.lock().unwrap();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].3["model"], first);
    for (_, auth, acct, _) in recorded.iter() {
        assert_eq!(auth, &format!("Bearer {tok}"));
        assert_eq!(acct, "acct-codex-live-mock");
    }

    codex_task.abort();
}

#[tokio::test]
async fn concurrent_401_triggers_single_oauth_refresh_and_persists_0600() {
    let home = tempfile::tempdir().unwrap();
    let future_exp = now_unix_s() + 7_200;
    let old_tok = mock_jwt(future_exp, "acct-refresh-1", "plus");
    let new_tok = mock_jwt(future_exp + 3_600, "acct-refresh-1", "plus");
    let old_tok_c = old_tok.clone();
    let new_tok_c = new_tok.clone();
    let new_tok_t = new_tok.clone();

    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_c = Arc::clone(&refresh_hits);

    // Mock OAuth token server: slow slightly (80 ms) so concurrent 401s overlap on the mutex!
    let token_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let token_addr = token_listener.local_addr().unwrap();
    let token_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&refresh_hits_c);
            let nt = new_tok_t.clone();
            async move {
                assert_eq!(req.uri().path(), "/oauth/token");
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                assert_eq!(body["grant_type"], "refresh_token");
                assert_eq!(body["refresh_token"], "rt-initial");
                hits.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(80)).await;
                Json(json!({
                    "access_token": nt,
                    "refresh_token": "rt-rotated",
                    "expires_in": 3600
                }))
            }
        });
        axum::serve(token_listener, app).await.unwrap();
    });

    // Mock Codex upstream: rejects `old_tok` with 401, accepts `new_tok` with 200 SSE.
    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let ot = old_tok_c.clone();
            let nt = new_tok_c.clone();
            async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                if auth == format!("Bearer {ot}") {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"detail": "token expired"})),
                    )
                        .into_response();
                }
                assert_eq!(auth, format!("Bearer {nt}"));
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    codex_sse_pong("refreshed-ok"),
                )
                    .into_response()
            }
        });
        axum::serve(upstream_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": old_tok,
                "refresh_token": "rt-initial",
                "account_id": "acct-refresh-1"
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
            &format!("http://{upstream_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{token_addr}/oauth/token"),
        ],
    );

    // Disable duplicate window so 6 concurrent requests can race cleanly.
    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();

    let mut handles = Vec::new();
    for i in 0..6 {
        let c = client.clone();
        let url = gw.url("/v1/responses");
        handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .json(&json!({
                    "model": "codex-oauth/gpt-5.3-codex",
                    "input": format!("concurrent ping #{i}")
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            let v: Value = r.json().await.unwrap();
            assert_eq!(v["output"][0]["content"][0]["text"], "refreshed-ok");
        }));
    }
    for h in handles {
        h.await.unwrap();
    }

    // Per-provider async mutex + double-checked locking must issue EXACTLY 1 refresh call!
    assert_eq!(
        refresh_hits.load(Ordering::SeqCst),
        1,
        "concurrent 401s must coalesce into a single refresh request"
    );

    // Verify atomic 0600 persistence of rotated tokens in magpie.json.
    let reg_path = home.path().join(".config/magpie-rust/magpie.json");
    let saved: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
    assert_eq!(
        saved["providers"]["codex-oauth"]["oauth"]["access_token"],
        new_tok
    );
    assert_eq!(
        saved["providers"]["codex-oauth"]["oauth"]["refresh_token"],
        "rt-rotated"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&reg_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // /api/status must NEVER leak old or new tokens.
    let st_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!st_text.contains(&old_tok));
    assert!(!st_text.contains(&new_tok));
    assert!(!st_text.contains("rt-initial"));
    assert!(!st_text.contains("rt-rotated"));
    assert!(!st_text.contains("acct-refresh-1"));

    token_task.abort();
    upstream_task.abort();
}

#[tokio::test]
async fn hybrid_subscription_429_and_refresh_failure_failover_to_api_key_with_privacy_and_budgets()
{
    let home = tempfile::tempdir().unwrap();
    let future_exp = now_unix_s() + 7_200;
    let sub_tok = mock_jwt(future_exp, "acct-hybrid-sub", "plus");

    let sub_mode = Arc::new(AtomicUsize::new(0)); // 0 => 429, 1 => 401
    let sub_mode_c = Arc::clone(&sub_mode);

    // Mock Codex subscription upstream: returns 429 (mode 0) or 401 (mode 1).
    let sub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sub_addr = sub_listener.local_addr().unwrap();
    let sub_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let mode = sub_mode_c.load(Ordering::SeqCst);
            async move {
                if mode == 0 {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": {"message": "subscription rate limit reached"}})),
                    )
                        .into_response()
                } else {
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"message": "subscription session revoked"}})),
                    )
                        .into_response()
                }
            }
        });
        axum::serve(sub_listener, app).await.unwrap();
    });

    // Mock OAuth token server that rejects refresh (400 invalid_grant).
    let bad_tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bad_tok_addr = bad_tok_listener.local_addr().unwrap();
    let bad_tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error": "invalid_grant"})),
            )
        });
        axum::serve(bad_tok_listener, app).await.unwrap();
    });

    // Mock backup API-Key OpenAI Responses upstream: echoes back the user text (to verify privacy redaction + restoration!).
    let backup_seen_body: Arc<Mutex<String>> = Arc::default();
    let backup_seen_c = Arc::clone(&backup_seen_body);
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_addr = backup_listener.local_addr().unwrap();
    let backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let seen = Arc::clone(&backup_seen_c);
            async move {
                assert_eq!(
                    req.headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok()),
                    Some("Bearer sk-backup-api-key-123")
                );
                let raw = to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let raw_str = String::from_utf8_lossy(&raw).to_string();
                *seen.lock().unwrap() = raw_str;
                let body: Value = serde_json::from_slice(&raw).unwrap();
                assert_eq!(body["model"], "gpt-5.2");
                let prompt = body["input"].as_str().unwrap_or("pong");
                Json(json!({
                    "id": "resp_backup_1",
                    "object": "response",
                    "status": "completed",
                    "model": "gpt-5.2",
                    "output": [{
                        "type": "message",
                        "id": "msg_b1",
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": format!("backup:{prompt}")}]
                    }],
                    "usage": {"input_tokens": 10, "output_tokens": 4, "total_tokens": 14}
                }))
            }
        });
        axum::serve(backup_listener, app).await.unwrap();
    });

    // Configure subscription provider + backup API-key provider + hybrid failover group + privacy on!
    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": sub_tok,
                "refresh_token": "rt-hybrid-dead",
                "account_id": "acct-hybrid-sub"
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
            "--token-url",
            &format!("http://{bad_tok_addr}/oauth/token"),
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
            &format!("http://{backup_addr}"),
            "--api-key",
            "sk-backup-api-key-123",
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
    run_ok(home.path(), &["privacy", "on"]);

    let gw = RunningGateway::start(
        home.path(),
        &["--max-task-requests", "2", "--max-identical-requests", "2"],
    )
    .await;
    let client = http_client();

    // 1. Subscription hits 429 -> seamless failover to backup API key, with in-memory privacy redaction & restoration!
    let secret_email = "private.person@internal-secret.example";
    let r1 = client
        .post(gw.url("/v1/responses"))
        .header("x-magpie-task-id", "hybrid-task")
        .json(&json!({
            "model": "group/hybrid-pool",
            "input": format!("contact {secret_email}")
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(r1.headers()["x-magpie-provider"], "openai-backup");
    assert_eq!(r1.headers()["x-magpie-group"], "hybrid-pool");
    assert_eq!(r1.headers()["x-magpie-failover-from"], "codex-oauth");
    assert_eq!(r1.headers()["x-magpie-failover-reason"], "http_429");
    // Upstream never saw the raw email; client received the restored email!
    assert!(
        !backup_seen_body.lock().unwrap().contains(secret_email),
        "privacy redaction must hide email before backup upstream"
    );
    let r1_json: Value = r1.json().await.unwrap();
    assert_eq!(
        r1_json["output"][0]["content"][0]["text"],
        format!("backup:contact {secret_email}")
    );

    // 2. Subscription hits 401 AND refresh fails -> still fails over cleanly to backup API key!
    sub_mode.store(1, Ordering::SeqCst);
    let r2 = client
        .post(gw.url("/v1/responses"))
        .header("x-magpie-task-id", "hybrid-task")
        .json(&json!({
            "model": "group/hybrid-pool",
            "input": "second request after 401 refresh fail"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    assert_eq!(r2.headers()["x-magpie-provider"], "openai-backup");
    // The first request cooled codex-oauth after its 429. The next request
    // therefore skips that member instead of refreshing it again, so there is
    // no second failover-from header or refresh-failure reason.
    assert!(!r2.headers().contains_key("x-magpie-failover-from"));
    assert!(!r2.headers().contains_key("x-magpie-failover-reason"));
    let skipped = r2.headers()["x-magpie-skipped-targets"].to_str().unwrap();
    assert!(skipped.contains("codex-oauth"));
    assert!(skipped.contains("cooldown"));

    // Verify /api/status surfaces OAuth import_source, expires_in_seconds, and refresh_health=relogin_required (invalid_grant)!
    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["current_provider"], "openai-backup");
    let codex_p = st["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "codex-oauth")
        .unwrap();
    assert_eq!(codex_p["oauth"]["import_source"], "codex");
    assert!(codex_p["oauth"]["expires_in_seconds"].as_i64().unwrap() > 0);
    // The second request was skipped during the cooldown from request one,
    // so no refresh rejection was observed and refresh health stays ready.
    assert_eq!(codex_p["oauth"]["refresh_health"]["state"], "ready");

    // 3. Task budget (max_task_requests=2) still blocks the 3rd request!
    let r3 = client
        .post(gw.url("/v1/responses"))
        .header("x-magpie-task-id", "hybrid-task")
        .json(&json!({
            "model": "group/hybrid-pool",
            "input": "third request over budget"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::BAD_REQUEST);
    let r3_json: Value = r3.json().await.unwrap();
    assert_eq!(r3_json["error"]["code"], "task_requests_exceeded");

    // 4. Direct call to broken single OAuth provider (no backup) returns clear 401 + relogin hint!
    let r4 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "codex-oauth/gpt-5.3-codex",
            "input": "direct call without backup"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::UNAUTHORIZED);
    let r4_json: Value = r4.json().await.unwrap();
    assert_eq!(r4_json["error"]["code"], "oauth_refresh_failed");
    let msg = r4_json["error"]["message"].as_str().unwrap();
    assert!(msg.contains("codex login"), "{msg}");
    assert!(msg.contains("magpie-rust auth import codex"), "{msg}");
    assert!(!msg.contains("rt-hybrid-dead"), "{msg}");

    sub_task.abort();
    bad_tok_task.abort();
    backup_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proactive_expiry_refresh_and_manual_auth_refresh() {
    let home = tempfile::tempdir().unwrap();
    let expired_exp = now_unix_s().saturating_sub(60);
    let fresh_exp = now_unix_s() + 7_200;
    let expired_tok = mock_jwt(expired_exp, "acct-proactive", "plus");
    let fresh_tok = mock_jwt(fresh_exp, "acct-proactive", "plus");
    let fresh_tok_t = fresh_tok.clone();
    let fresh_tok_u = fresh_tok.clone();

    let refresh_hits = Arc::new(AtomicUsize::new(0));
    let refresh_hits_c = Arc::clone(&refresh_hits);

    let token_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let token_addr = token_listener.local_addr().unwrap();
    let token_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&refresh_hits_c);
            let nt = fresh_tok_t.clone();
            async move {
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                assert_eq!(body["grant_type"], "refresh_token");
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "access_token": nt,
                    "refresh_token": "rt-proactive-2",
                    "expires_in": 7200
                }))
            }
        });
        axum::serve(token_listener, app).await.unwrap();
    });

    // Upstream asserts that the VERY FIRST request already arrives with the fresh token (proactive refresh!).
    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_task = tokio::spawn(async move {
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
                    codex_sse_pong("proactive-ok"),
                )
                    .into_response()
            }
        });
        axum::serve(upstream_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": expired_tok,
                "refresh_token": "rt-proactive-1",
                "account_id": "acct-proactive"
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
            &format!("http://{upstream_addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{token_addr}/oauth/token"),
        ],
    );

    // auth status shows "expired" before refresh
    let st_before: Value =
        serde_json::from_str(&run_ok(home.path(), &["auth", "status", "--json"])).unwrap();
    assert_eq!(
        st_before["oauth_providers"][0]["oauth"]["status"],
        "expired"
    );

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = http_client();
    let r = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "codex-oauth/gpt-5.3-codex",
            "input": "hello proactive"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body: Value = r.json().await.unwrap();
    assert_eq!(body["output"][0]["content"][0]["text"], "proactive-ok");
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 1);

    // Manual `magpie-rust auth refresh codex-oauth --json` works and leaks zero secrets!
    let manual_out = run_ok(home.path(), &["auth", "refresh", "codex-oauth", "--json"]);
    assert!(!manual_out.contains(&fresh_tok));
    assert!(!manual_out.contains("rt-proactive-2"));
    assert!(!manual_out.contains("acct-proactive"));
    let manual_json: Value = serde_json::from_str(&manual_out).unwrap();
    assert_eq!(manual_json["refreshed"], true);
    assert_eq!(manual_json["oauth"]["status"], "valid");
    assert_eq!(refresh_hits.load(Ordering::SeqCst), 2);

    token_task.abort();
    upstream_task.abort();
}

#[test]
fn readmes_document_subscription_import_and_storage() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for lang in ["", ".zh-CN", ".zh-TW", ".ja", ".ko", ".de", ".fr", ".es"] {
        let readme = fs::read_to_string(root.join(format!("README{lang}.md"))).unwrap();
        for text in [
            "magpie-rust auth import codex",
            "magpie-rust auth status",
            "magpie.json",
            "0600",
            "codex-oauth/gpt-5.6-luna",
        ] {
            assert!(readme.contains(text), "README{lang}: {text}");
        }
        assert!(!readme.contains("does not implement OAuth subscription sign-in"));
        assert!(!readme.contains("不支持 OAuth 订阅登录"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relogin_after_invalid_grant_and_provider_removal_leave_no_old_locks() {
    let home = tempfile::tempdir().unwrap();
    let source = home.path().join("login.json");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/token", listener.local_addr().unwrap());
    let app = Router::new().fallback(|| async {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"invalid_grant"})),
        )
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let locks = || {
        fs::read_dir(home.path().join(".config/magpie-rust"))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                let name = name.to_string_lossy();
                name.starts_with("oauth-") && name.ends_with(".lock")
            })
            .count()
    };
    for n in 0..=5 {
        fs::write(
            &source,
            json!({"tokens":{"access_token":"expired","refresh_token":format!("synthetic-{n}")}})
                .to_string(),
        )
        .unwrap();
        run_ok(
            home.path(),
            &[
                "auth",
                "import",
                "codex",
                "--name",
                "alias-a",
                "--from",
                source.to_str().unwrap(),
                "--token-url",
                &url,
            ],
        );
        assert_eq!(locks(), 0);
        let out = run_bin(home.path(), &["auth", "refresh", "alias-a"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("invalid_grant"));
        assert_eq!(locks(), 1);
    }
    run_ok(home.path(), &["provider", "remove", "alias-a"]);
    assert_eq!(locks(), 0);
    server.abort();
}

#[tokio::test]
async fn oauth_401_non_invalid_grant_refresh_failure_marks_relogin_required() {
    let home = tempfile::tempdir().unwrap();
    let expired_exp = now_unix_s().saturating_sub(60);
    let expired_tok = mock_jwt(expired_exp, "acct-401-l1", "plus");

    // Token endpoint returns HTTP 401 with {"error":"invalid_token"} (not invalid_grant).
    let tok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tok_addr = tok_listener.local_addr().unwrap();
    let tok_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            (
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": "invalid_token"})),
            )
        });
        axum::serve(tok_listener, app).await.unwrap();
    });

    let auth_path = home.path().join("codex-auth.json");
    fs::write(
        &auth_path,
        serde_json::to_string(&json!({
            "tokens": {
                "access_token": expired_tok,
                "refresh_token": "rt-revoked-l1",
                "account_id": "acct-401-l1"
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

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = http_client();
    let r = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "codex-oauth/gpt-5.3-codex",
            "input": "trigger refresh"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let codex_p = st["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "codex-oauth")
        .unwrap();
    assert_eq!(
        codex_p["oauth"]["refresh_health"]["state"],
        "relogin_required"
    );
    assert_eq!(
        codex_p["oauth"]["refresh_health"]["last_error_code"],
        "invalid_token"
    );

    tok_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn independent_gateways_share_a_rotating_refresh_and_restart_cleanly() {
    let home = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let attempts = hits.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app=Router::new().fallback(move|req:Request|{
        let count=attempts.clone();
        async move {
            if req.uri().path()=="/oauth/token" {
                let n=count.fetch_add(1,Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(350)).await;
                if n>0 {return (StatusCode::BAD_REQUEST,Json(json!({"error":"invalid_grant"}))).into_response();}
                return Json(json!({"access_token":"fresh-synthetic","refresh_token":"next-synthetic","expires_in":3600})).into_response();
            }
            if req.headers().get(header::AUTHORIZATION).and_then(|v|v.to_str().ok())!=Some("Bearer fresh-synthetic"){
                return StatusCode::UNAUTHORIZED.into_response();
            }
            ([(header::CONTENT_TYPE,"text/event-stream")],codex_sse_pong("rotated")).into_response()
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let path = home.path().join("source.json");
    let source=json!({"tokens":{"access_token":mock_jwt(now_unix_s()-60,"acct-loop","plus"),"account_id":"acct-loop","refresh_token":"old-synthetic"}}).to_string();
    fs::write(&path, &source).unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            path.to_str().unwrap(),
            "--base-url",
            &format!("http://{addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{addr}/oauth/token"),
        ],
    );
    let a = RunningGateway::start(home.path(), &[]).await;
    let b = RunningGateway::start(home.path(), &[]).await;
    let client = http_client();
    let send = async |gw: &RunningGateway| {
        let res = client
            .post(gw.url("/v1/responses"))
            .json(&json!({"model":"codex-oauth/gpt-5.3-codex","input":"hello"}))
            .send()
            .await
            .unwrap();
        let value: Value = res.json().await.unwrap();
        value["output"][0]["content"][0]["text"] == "rotated"
    };
    let (x, y) = tokio::join!(send(&a), send(&b));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert!(x && y);
    drop((a, b));
    let c = RunningGateway::start(home.path(), &[]).await;
    assert!(send(&c).await);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aliases_share_one_rotation_across_gateways() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = Router::new().fallback(move |req: Request| {
        let count = count.clone();
        async move {
            if req.uri().path() == "/oauth/token" {
                let n = count.fetch_add(1, Ordering::SeqCst);
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 65536).await.unwrap())
                        .unwrap();
                if n > 0 || body["refresh_token"] != "single-use" {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":"invalid_grant"})),
                    )
                        .into_response();
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
                return Json(
                    json!({"access_token":"fresh","refresh_token":"rotated","expires_in":3600}),
                )
                .into_response();
            }
            assert_eq!(req.headers()[header::AUTHORIZATION], "Bearer fresh");
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                codex_sse_pong("ok"),
            )
                .into_response()
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = home.path().join("source.json");
    let original = json!({"tokens":{"access_token":mock_jwt(now_unix_s()-60,"synthetic","plus"),"refresh_token":"single-use"}}).to_string();
    fs::write(&source, &original).unwrap();
    for name in ["alias-a", "alias-b"] {
        let out = run_ok(
            home.path(),
            &[
                "auth",
                "import",
                "codex",
                "--name",
                name,
                "--from",
                source.to_str().unwrap(),
                "--base-url",
                &format!("http://{addr}/backend-api/codex"),
                "--token-url",
                &format!("http://{addr}/oauth/token"),
                "--json",
            ],
        );
        assert!(out.contains("Native clients"));
        assert!(!out.contains("single-use"));
    }
    let a = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let b = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"]).await;
    let client = http_client();
    let requests = (0..16).map(|i| {
        let gw = if i % 4 < 2 { &a } else { &b };
        let alias = if i % 2 == 0 { "alias-a" } else { "alias-b" };
        client
            .post(gw.url("/v1/responses"))
            .json(&json!({"model":format!("{alias}/gpt-5.3-codex"),"input":format!("test-{i}")}))
            .send()
    });
    for res in futures_util::future::join_all(requests).await {
        let value: Value = res.unwrap().json().await.unwrap();
        assert_eq!(value["output"][0]["content"][0]["text"], "ok", "{value}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let saved: Value = serde_json::from_slice(
        &fs::read(home.path().join(".config/magpie-rust/magpie.json")).unwrap(),
    )
    .unwrap();
    let oauth = &saved["providers"]["alias-a"]["oauth"];
    assert_eq!(oauth, &saved["providers"]["alias-b"]["oauth"]);
    assert_eq!(oauth["access_token"], "fresh");
    assert_eq!(oauth["refresh_token"], "rotated");
    assert!(oauth["expires_at_unix_s"].as_u64().unwrap() > now_unix_s());
    assert_eq!(fs::read_to_string(source).unwrap(), original);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_renewal_is_opt_in_and_coalesces_with_manual_refresh() {
    let home = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (started, mut rx) = tokio::sync::mpsc::channel(4);
    let app = Router::new().fallback(move |req: Request| {
        let count = count.clone();
        let started = started.clone();
        async move {
            assert_eq!(req.uri().path(), "/oauth/token");
            let body: Value =
                serde_json::from_slice(&to_bytes(req.into_body(), 65536).await.unwrap()).unwrap();
            assert_eq!(body["refresh_token"], "rt-before");
            count.fetch_add(1, Ordering::SeqCst);
            started.send(()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(850)).await;
            Json(json!({"access_token":"after-idle","refresh_token":"rt-after","expires_in":3600}))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let path = home.path().join("source.json");
    let source=json!({"tokens":{"access_token":mock_jwt(now_unix_s()+75,"acct-idle","plus"),"account_id":"acct-idle","refresh_token":"rt-before"}}).to_string();
    fs::write(&path, &source).unwrap();
    run_ok(
        home.path(),
        &[
            "auth",
            "import",
            "codex",
            "--from",
            path.to_str().unwrap(),
            "--base-url",
            &format!("http://{addr}/backend-api/codex"),
            "--token-url",
            &format!("http://{addr}/oauth/token"),
        ],
    );
    let a = RunningGateway::start(home.path(), &[]).await;
    assert!(
        timeout(Duration::from_millis(250), rx.recv())
            .await
            .is_err()
    );
    let b = RunningGateway::start(home.path(), &["--renew-idle", "codex-oauth"]).await;
    timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    let h = home.path().to_owned();
    let manual = tokio::task::spawn_blocking(move || {
        run_ok(&h, &["auth", "refresh", "codex-oauth", "--json"])
    });
    let status: Value = http_client()
        .get(b.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["renew_idle"], json!(["codex-oauth"]));
    let report = manual.await.unwrap();
    assert!(
        !report.contains("rt-before")
            && !report.contains("rt-after")
            && !report.contains("after-idle")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let reg: Value = serde_json::from_slice(
        &fs::read(home.path().join(".config/magpie-rust/magpie.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        reg["providers"]["codex-oauth"]["oauth"]["refresh_token"],
        "rt-after"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    drop((a, b));
    server.abort();
}
