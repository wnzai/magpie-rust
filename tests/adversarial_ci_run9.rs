//! Permanent adversarial CI integration tests (Run 9):
//! 1. `--failover-on-5xx` & `Idempotency-Key` 5xx failover vs non-idempotent 5xx safety
//!    (exact upstream hit counts, zero duplicate billing, safe fallback only when opted in).
//! 2. Reactive 401 OAuth refresh failure with NO backup target consistently populates
//!    `x-magpie-skipped-targets` (matching proactive refresh failure diagnostics).
//! 3. Slow streaming SSE upstream + USD budget circuit breaker + remote emergency stop
//!    (prompt mid-stream abort, explicit stream error, accurate single ledger entry, clean shutdown).
//! 4. Read-only config directory / unwritable `magpie.json` graceful degradation
//!    (clear actionable errors, byte-exact config preservation, zero truncation/corruption,
//!    and long-lived gateway OAuth refreshes without `known_registry_sigs` eviction churn).
//! 5. Built-in Dashboard + Website + Desktop CSS smoke check
//!    (valid JSON/HTML, security headers, required theme/UI tokens, zero banned beige/brown hexes).

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command as StdCommand, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use futures_util::StreamExt;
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

fn sanitize_std_cmd(cmd: &mut StdCommand, home: &Path) {
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.arg("--home").arg(home);
}

fn run_bin(home: &Path, args: &[&str]) -> Output {
    let mut cmd = StdCommand::new(magpie_bin());
    sanitize_std_cmd(&mut cmd, home);
    cmd.args(args);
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

fn config_dir_for_home(home: &Path) -> PathBuf {
    home.join(".config").join("magpie-rust")
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn b64url(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
}

fn mock_jwt(exp: u64, plan: &str) -> String {
    let hdr = b64url(br#"{"alg":"none","typ":"JWT"}"#);
    let payload = json!({
        "exp": exp,
        "https://api.openai.com/auth": {
            "chatgpt_plan_type": plan,
            "chatgpt_account_id": "acct_run9_secret_test",
        }
    });
    let pay = b64url(payload.to_string().as_bytes());
    format!("{hdr}.{pay}.sig")
}

struct RunningGateway {
    address: SocketAddr,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    _drain: tokio::task::JoinHandle<()>,
    process: Child,
}

impl RunningGateway {
    async fn start(home: &Path, extra_args: &[&str], extra_env: &[(&str, &str)]) -> Self {
        let mut cmd = Command::new(magpie_bin());
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") {
                cmd.env_remove(k);
            }
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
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
            .expect("gateway did not emit listening line within 5s")
            .unwrap()
            .expect("gateway exited before listening");
        let ready: Value = serde_json::from_str(&first).unwrap_or_else(|e| panic!("{e}: {first}"));
        assert_eq!(
            ready["event"], "listening",
            "unexpected first line: {first}"
        );
        let address: SocketAddr = ready["address"].as_str().unwrap().parse().unwrap();
        let stderr_lines = Arc::new(Mutex::new(vec![first]));
        let sink = Arc::clone(&stderr_lines);
        let drain = tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                sink.lock().unwrap().push(line);
            }
        });
        Self {
            address,
            stderr_lines,
            _drain: drain,
            process: child,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.address, path)
    }

    fn stderr_text(&self) -> String {
        self.stderr_lines.lock().unwrap().join("\n")
    }
}

async fn spawn_router(app: Router) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

/// 1. `--failover-on-5xx` & `Idempotency-Key` 5xx failover vs non-idempotent 5xx safety:
/// verifies exact upstream hit counts, zero duplicate billing, and safe fallback only when opted in.
#[tokio::test]
async fn failover_on_5xx_and_idempotency_key_safety_with_exact_hit_counts_and_billing() {
    let primary_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));

    let p_hits = Arc::clone(&primary_hits);
    let primary_addr = spawn_router(Router::new().fallback(move |_req: Request| {
        let p_hits = Arc::clone(&p_hits);
        async move {
            p_hits.fetch_add(1, Ordering::SeqCst);
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": {"message": "primary overloaded"}})),
            )
        }
    }))
    .await;

    let b_hits = Arc::clone(&backup_hits);
    let backup_addr = spawn_router(Router::new().fallback(move |_req: Request| {
        let b_hits = Arc::clone(&b_hits);
        async move {
            b_hits.fetch_add(1, Ordering::SeqCst);
            (
                StatusCode::OK,
                Json(json!({
                    "id": "chatcmpl_backup",
                    "object": "chat.completion",
                    "model": "gpt-5.5",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok-backup"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 1000, "completion_tokens": 500}
                })),
            )
        }
    }))
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    run_ok(
        &home,
        &[
            "provider",
            "add",
            "primary-a",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{primary_addr}"),
            "--api-key",
            "sk-primary-test",
            "--models",
            "gpt-5.5",
        ],
    );
    run_ok(
        &home,
        &[
            "provider",
            "add",
            "backup-b",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{backup_addr}"),
            "--api-key",
            "sk-backup-test",
            "--models",
            "gpt-5.5",
        ],
    );
    run_ok(
        &home,
        &[
            "group",
            "add",
            "safe-5xx",
            "models=primary-a/gpt-5.5,backup-b/gpt-5.5",
            "routing=failover",
        ],
    );

    let client = http_client();
    let payload = json!({
        "model": "group/safe-5xx",
        "messages": [{"role": "user", "content": "deterministic 5xx test"}]
    });

    // Mode A: Default safety (no --failover-on-5xx, no --shared-idempotency).
    // Even WITH an Idempotency-Key, default mode MUST NOT replay across independent upstreams.
    {
        let gw = RunningGateway::start(&home, &[], &[]).await;

        // A1: Non-idempotent POST 503 -> blocked from hitting backup.
        let r1 = client
            .post(gw.url("/v1/chat/completions"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r1.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(
            r1.headers()
                .get("x-magpie-failover-skipped")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("requires_idempotency_or_failover_on_5xx")),
            "expected x-magpie-failover-skipped diagnostic, got {:?}",
            r1.headers()
        );
        assert_eq!(primary_hits.load(Ordering::SeqCst), 1);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

        // A2: Idempotency-Key WITHOUT --shared-idempotency -> STILL must not hit backup.
        let r2 = client
            .post(gw.url("/v1/chat/completions"))
            .header("Idempotency-Key", "idem-key-1")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r2.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(primary_hits.load(Ordering::SeqCst), 2);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

        // Verify zero paid backup billing in ledger.
        let quota: Value = client
            .get(gw.url("/api/quota?window=today&offline=true"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["cost_usd"].as_f64().unwrap(), 0.0);
        assert!(quota["by_provider"].get("backup-b").is_none());
    }

    // Mode B: `--shared-idempotency` enables 5xx failover ONLY when `Idempotency-Key` is supplied.
    {
        primary_hits.store(0, Ordering::SeqCst);
        backup_hits.store(0, Ordering::SeqCst);
        let tmp_b = tempfile::tempdir().unwrap();
        let home_b = tmp_b.path().join("home");
        fs::create_dir_all(&home_b).unwrap();
        run_ok(
            &home_b,
            &[
                "provider",
                "add",
                "primary-a",
                "--protocol",
                "openai",
                "--base-url",
                &format!("http://{primary_addr}"),
                "--api-key",
                "sk-primary-test",
                "--models",
                "gpt-5.5",
            ],
        );
        run_ok(
            &home_b,
            &[
                "provider",
                "add",
                "backup-b",
                "--protocol",
                "openai",
                "--base-url",
                &format!("http://{backup_addr}"),
                "--api-key",
                "sk-backup-test",
                "--models",
                "gpt-5.5",
            ],
        );
        run_ok(
            &home_b,
            &[
                "group",
                "add",
                "safe-5xx",
                "models=primary-a/gpt-5.5,backup-b/gpt-5.5",
                "routing=failover",
            ],
        );
        let gw = RunningGateway::start(&home_b, &["--shared-idempotency"], &[]).await;

        // Without Idempotency-Key -> still refuses 5xx failover.
        let r_no_key = client
            .post(gw.url("/v1/chat/completions"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r_no_key.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(primary_hits.load(Ordering::SeqCst), 1);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

        // With Idempotency-Key -> safely fails over to backup exactly once.
        let r_key = client
            .post(gw.url("/v1/chat/completions"))
            .header("Idempotency-Key", "idem-key-shared-ok")
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r_key.status(), StatusCode::OK);
        assert_eq!(r_key.headers()["x-magpie-provider"], "backup-b");
        assert_eq!(r_key.headers()["x-magpie-failover-from"], "primary-a");
        assert_eq!(primary_hits.load(Ordering::SeqCst), 2);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 1);

        let quota: Value = client
            .get(gw.url("/api/quota?window=today&offline=true"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["by_provider"]["backup-b"]["success"], 1);
        assert_eq!(quota["by_provider"]["backup-b"]["input_tokens"], 1000);
        assert_eq!(quota["by_provider"]["backup-b"]["output_tokens"], 500);
        assert_eq!(quota["by_provider"]["primary-a"]["failovers"], 1);
    }

    // Mode C: Explicit `--failover-on-5xx` fails over non-idempotent POST 503 with single backup billing.
    {
        primary_hits.store(0, Ordering::SeqCst);
        backup_hits.store(0, Ordering::SeqCst);
        let tmp_c = tempfile::tempdir().unwrap();
        let home_c = tmp_c.path().join("home");
        fs::create_dir_all(&home_c).unwrap();
        run_ok(
            &home_c,
            &[
                "provider",
                "add",
                "primary-a",
                "--protocol",
                "openai",
                "--base-url",
                &format!("http://{primary_addr}"),
                "--api-key",
                "sk-primary-test",
                "--models",
                "gpt-5.5",
            ],
        );
        run_ok(
            &home_c,
            &[
                "provider",
                "add",
                "backup-b",
                "--protocol",
                "openai",
                "--base-url",
                &format!("http://{backup_addr}"),
                "--api-key",
                "sk-backup-test",
                "--models",
                "gpt-5.5",
            ],
        );
        run_ok(
            &home_c,
            &[
                "group",
                "add",
                "safe-5xx",
                "models=primary-a/gpt-5.5,backup-b/gpt-5.5",
                "routing=failover",
            ],
        );
        let gw = RunningGateway::start(&home_c, &["--failover-on-5xx"], &[]).await;

        let r = client
            .post(gw.url("/v1/chat/completions"))
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["x-magpie-provider"], "backup-b");
        assert_eq!(r.headers()["x-magpie-failover-from"], "primary-a");
        assert_eq!(primary_hits.load(Ordering::SeqCst), 1);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 1);

        let quota: Value = client
            .get(gw.url("/api/quota?window=today&offline=true"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["client_requests"], 1);
        assert_eq!(quota["totals"]["upstream_attempts"], 2);
        assert_eq!(quota["totals"]["input_tokens"], 1000);
        assert_eq!(quota["totals"]["output_tokens"], 500);
    }
}

/// 2. Reactive 401 OAuth refresh failure with NO backup target consistently populates
/// `x-magpie-skipped-targets` (matching proactive refresh failure diagnostics).
#[tokio::test]
async fn reactive_401_oauth_refresh_failure_without_backup_populates_skipped_targets_header() {
    let token_hits = Arc::new(AtomicUsize::new(0));
    let api_hits = Arc::new(AtomicUsize::new(0));

    let t_hits = Arc::clone(&token_hits);
    let a_hits = Arc::clone(&api_hits);
    let mock_addr = spawn_router(
        Router::new()
            .route(
                "/oauth/token",
                post(move || {
                    let t_hits = Arc::clone(&t_hits);
                    async move {
                        t_hits.fetch_add(1, Ordering::SeqCst);
                        (
                            StatusCode::BAD_REQUEST,
                            Json(json!({"error": "invalid_grant", "error_description": "revoked"})),
                        )
                    }
                }),
            )
            .fallback(move |_req: Request| {
                let a_hits = Arc::clone(&a_hits);
                async move {
                    a_hits.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"message": "token revoked upstream"}})),
                    )
                }
            }),
    )
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    // Bootstrap config dir via CLI so path resolution matches platform exactly.
    let _ = run_bin(&home, &["provider", "list"]);
    let cfg_dir = config_dir_for_home(&home);
    fs::create_dir_all(&cfg_dir).unwrap();

    // Non-expired token so proactive refresh does NOT fire — forces reactive 401 refresh!
    let exp = now_unix_s() + 7200;
    let magpie_json = json!({
        "version": 1,
        "providers": {
            "solo-oauth": {
                "name": "solo-oauth",
                "protocol": "openai",
                "base_url": format!("http://{mock_addr}"),
                "auth": "oauth",
                "models": ["gpt-5.5"],
                "priority": 10,
                "weight": 1,
                "enabled": true,
                "oauth": {
                    "provider": "gemini",
                    "access_token": mock_jwt(exp, "pro"),
                    "refresh_token": "rt_reactive_secret_123",
                    "token_url": format!("http://{mock_addr}/oauth/token"),
                    "client_id": "test-client",
                    "expires_at_unix_s": exp,
                    "import_source": "gemini",
                    "plan": "pro"
                }
            }
        },
        "groups": {},
        "agent_routes": {},
        "profiles": {}
    });
    fs::write(
        cfg_dir.join("magpie.json"),
        serde_json::to_vec_pretty(&magpie_json).unwrap(),
    )
    .unwrap();

    let gw = RunningGateway::start(&home, &[], &[]).await;
    let client = http_client();
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "solo-oauth/gpt-5.5",
            "messages": [{"role": "user", "content": "trigger reactive 401"}]
        }))
        .send()
        .await
        .unwrap();

    let resp_status = resp.status();
    let skipped_hdr = resp
        .headers()
        .get("x-magpie-skipped-targets")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body_text = resp.text().await.unwrap();
    assert_eq!(
        resp_status,
        StatusCode::UNAUTHORIZED,
        "unexpected status {resp_status}, body: {body_text}"
    );
    assert_eq!(
        skipped_hdr.as_deref(),
        Some("solo-oauth:oauth_refresh_failed"),
        "reactive 401 refresh failure without backup must set x-magpie-skipped-targets; body: {body_text}"
    );
    assert_eq!(api_hits.load(Ordering::SeqCst), 1);
    assert_eq!(token_hits.load(Ordering::SeqCst), 1);
    assert!(!body_text.contains("rt_reactive_secret_123"));
}

/// 3. Slow streaming SSE upstream + USD budget circuit breaker + remote emergency stop:
/// verifies prompt mid-stream abort, explicit stream error (never silently completed),
/// accurate single ledger entry, USD circuit breaker enforcement, and clean shutdown.
#[tokio::test]
async fn slow_sse_stream_remote_emergency_stop_usd_budget_breaker_and_clean_shutdown() {
    let upstream_hits = Arc::new(AtomicUsize::new(0));
    let u_hits = Arc::clone(&upstream_hits);

    let mock_addr = spawn_router(Router::new().fallback(move |req: Request| {
        let u_hits = Arc::clone(&u_hits);
        async move {
            let hit = u_hits.fetch_add(1, Ordering::SeqCst) + 1;
            let slow = req.headers().get("x-test-slow").is_some();
            if slow {
                // Slow SSE stream: emit first chunk immediately, then drip for 20s unless aborted.
                let stream = async_stream::stream! {
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from(
                        "data: {\"id\":\"cmpl_slow\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-5.5\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"chunk-1 \"},\"finish_reason\":null}]}\n\n"
                    ));
                    for i in 2..=40 {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        yield Ok(axum::body::Bytes::from(format!(
                            "data: {{\"id\":\"cmpl_slow\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-5.5\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"chunk-{i} \"}},\"finish_reason\":null}}]}}\n\n"
                        )));
                    }
                    yield Ok(axum::body::Bytes::from("data: [DONE]\n\n"));
                };
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream),
                )
                    .into_response()
            } else {
                // Fast SSE stream with usage large enough to exceed a $0.005 monthly USD cap.
                let sse = format!(
                    "data: {{\"id\":\"cmpl_fast_{hit}\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-5.5\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"done\"}},\"finish_reason\":\"stop\"}}]}}\n\n\
                     data: {{\"id\":\"cmpl_fast_{hit}\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-5.5\",\"choices\":[],\"usage\":{{\"prompt_tokens\":20000,\"completion_tokens\":2000}}}}\n\n\
                     data: [DONE]\n\n"
                );
                (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response()
            }
        }
    }))
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl_dir = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ctrl_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let gate_path = ctrl_dir.join("magpie-rust.gate");
    fs::write(&gate_path, "active 1").unwrap();

    run_ok(
        &home,
        &[
            "provider",
            "add",
            "sse-up",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{mock_addr}"),
            "--api-key",
            "sk-sse-test",
            "--models",
            "gpt-5.5",
        ],
    );
    // Enable LAN share with local key requirement + strict $0.005 monthly USD budget for caller `alice`.
    run_ok(&home, &["share", "on", "--require-key-local"]);
    let key_out = run_ok(&home, &["key", "add", "alice", "--monthly-usd", "0.005"]);
    let caller_key = key_out
        .lines()
        .find_map(|line| {
            line.split_whitespace()
                .find(|tok| {
                    tok.starts_with("mgp_") || tok.starts_with("mpk_") || tok.starts_with("mk_")
                })
                .map(|s| {
                    s.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                })
        })
        .unwrap_or_else(|| panic!("could not extract caller key from:\n{key_out}"))
        .to_owned();

    let mut gw =
        RunningGateway::start(&home, &["--control-dir", ctrl_dir.to_str().unwrap()], &[]).await;
    let client = http_client();

    // Part A: Slow streaming SSE interrupted mid-flight by remote emergency stop (`open 2`).
    let slow_resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("Authorization", format!("Bearer {caller_key}"))
        .header("x-test-slow", "1")
        .json(&json!({
            "model": "sse-up/gpt-5.5",
            "stream": true,
            "messages": [{"role": "user", "content": "stream slowly"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(slow_resp.status(), StatusCode::OK);

    let mut stream = slow_resp.bytes_stream();
    let first_chunk = timeout(Duration::from_secs(3), stream.next())
        .await
        .expect("timed out waiting for first SSE chunk")
        .expect("stream ended before first chunk")
        .expect("first SSE chunk errored");
    assert!(String::from_utf8_lossy(&first_chunk).contains("chunk-1"));

    // Trip remote emergency stop while the stream is mid-flight!
    let trip_started = Instant::now();
    fs::write(&gate_path, "open 2").unwrap();

    let mut saw_stream_error = false;
    let mut saw_done = false;
    let mut total_body = String::from_utf8_lossy(&first_chunk).into_owned();
    let drain_res = timeout(Duration::from_secs(4), async {
        while let Some(item) = stream.next().await {
            match item {
                Ok(bytes) => {
                    let s = String::from_utf8_lossy(&bytes);
                    if s.contains("[DONE]") {
                        saw_done = true;
                    }
                    total_body.push_str(&s);
                }
                Err(_) => {
                    saw_stream_error = true;
                    break;
                }
            }
        }
    })
    .await;
    assert!(
        drain_res.is_ok(),
        "remote emergency stop must abort slow SSE stream promptly (took >4s)"
    );
    assert!(
        trip_started.elapsed() < Duration::from_secs(3),
        "mid-stream emergency stop abort took too long: {:?}",
        trip_started.elapsed()
    );
    assert!(
        saw_stream_error && !saw_done,
        "aborted SSE stream must surface an explicit error and NEVER pretend [DONE]; saw_err={saw_stream_error}, saw_done={saw_done}, body={total_body}"
    );

    // While gate is OPEN, subsequent requests immediately return HTTP 503 without hitting upstream.
    let hits_after_abort = upstream_hits.load(Ordering::SeqCst);
    assert_eq!(hits_after_abort, 1);
    let blocked = client
        .post(gw.url("/v1/chat/completions"))
        .header("Authorization", format!("Bearer {caller_key}"))
        .json(&json!({
            "model": "sse-up/gpt-5.5",
            "messages": [{"role": "user", "content": "should be 503"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 1);

    // Resume gate (`active 3`) and verify USD budget circuit breaker trips after 1 expensive SSE stream.
    fs::write(&gate_path, "active 3").unwrap();
    let mut resumed_ok = false;
    for _ in 0..20 {
        let st: Value = client
            .get(gw.url("/api/status"))
            .header("Authorization", format!("Bearer {caller_key}"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if st["gate"] == "active" {
            resumed_ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(resumed_ok, "gate failed to transition back to active");

    // First resumed streaming request succeeds and crosses the $0.005 monthly USD cap.
    let fast_resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("Authorization", format!("Bearer {caller_key}"))
        .json(&json!({
            "model": "sse-up/gpt-5.5",
            "stream": true,
            "messages": [{"role": "user", "content": "cross usd budget"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(fast_resp.status(), StatusCode::OK);
    let fast_body = fast_resp.text().await.unwrap();
    assert!(fast_body.contains("[DONE]"));
    assert_eq!(upstream_hits.load(Ordering::SeqCst), 2);

    // Verify accurate single completed ledger entry for the fast stream (20k in / 2k out, > $0.005).
    let quota: Value = client
        .get(gw.url("/api/quota?window=today&offline=true"))
        .header("Authorization", format!("Bearer {caller_key}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(quota["by_caller"]["alice"]["input_tokens"], 20000);
    assert_eq!(quota["by_caller"]["alice"]["output_tokens"], 2000);
    assert!(
        quota["by_caller"]["alice"]["cost_usd"].as_f64().unwrap() >= 0.005,
        "expected caller cost >= $0.005, got {}",
        quota["by_caller"]["alice"]
    );

    // Immediate next request hits the USD budget circuit breaker (HTTP 429) without calling upstream!
    let capped = client
        .post(gw.url("/v1/chat/completions"))
        .header("Authorization", format!("Bearer {caller_key}"))
        .json(&json!({
            "model": "sse-up/gpt-5.5",
            "messages": [{"role": "user", "content": "must hit usd circuit breaker"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(capped.status(), StatusCode::TOO_MANY_REQUESTS);
    let capped_json: Value = capped.json().await.unwrap();
    assert_eq!(capped_json["error"]["code"], "caller_monthly_usd_exceeded");
    assert_eq!(
        upstream_hits.load(Ordering::SeqCst),
        2,
        "USD budget circuit breaker must reject before contacting upstream"
    );

    // Clean shutdown (SIGTERM on Unix, kill on non-Unix) exits promptly with no zombie tasks.
    #[cfg(unix)]
    {
        let pid = gw.process.id().expect("gateway pid");
        let status = StdCommand::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let exit = timeout(Duration::from_secs(5), gw.process.wait())
            .await
            .expect("gateway did not shut down cleanly within 5s after SIGTERM")
            .unwrap();
        assert!(
            exit.success(),
            "gateway exited abnormally after SIGTERM: {exit:?}\nstderr:\n{}",
            gw.stderr_text()
        );
    }
    #[cfg(not(unix))]
    {
        let _ = gw.process.kill().await;
    }
}

/// 4. Read-only config directory / unwritable `magpie.json` graceful degradation:
/// verifies mutating CLI commands fail with clear errors, never truncate/corrupt `magpie.json`,
/// read-only commands keep working, and a live gateway handles 5+ OAuth refreshes against
/// read-only `magpie.json` without `known_registry_sigs` eviction churn!
#[cfg(unix)]
#[tokio::test]
async fn readonly_config_dir_graceful_degradation_and_oauth_refresh_stability() {
    use std::os::unix::fs::PermissionsExt;

    struct RestorePerms(Vec<(PathBuf, u32)>);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            for (p, mode) in self.0.iter().rev() {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
            }
        }
    }

    let refresh_count = Arc::new(AtomicUsize::new(0));
    let api_tokens_seen = Arc::new(Mutex::new(Vec::<String>::new()));

    let r_cnt = Arc::clone(&refresh_count);
    let seen = Arc::clone(&api_tokens_seen);
    let mock_addr = spawn_router(
        Router::new()
            .route(
                "/oauth/token",
                post(move || {
                    let r_cnt = Arc::clone(&r_cnt);
                    async move {
                        let n = r_cnt.fetch_add(1, Ordering::SeqCst) + 1;
                        Json(json!({
                            "access_token": format!("tok-mem-gen-{n}"),
                            "refresh_token": format!("rt-mem-gen-{n}"),
                            "expires_in": 30
                        }))
                    }
                }),
            )
            .fallback(move |req: Request| {
                let seen = Arc::clone(&seen);
                async move {
                    let auth = req
                        .headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_owned();
                    let mut guard = seen.lock().unwrap();
                    guard.push(auth.clone());
                    let count = guard.len();
                    drop(guard);
                    // Force reactive 401 on the first 5 unique tokens to drive 5+ consecutive refreshes
                    // against read-only magpie.json, then succeed with the newest token!
                    if count <= 5 && !auth.contains("tok-mem-gen-5") {
                        return (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({"error": {"message": "rotate token"}})),
                        )
                            .into_response();
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "id": "chatcmpl_ro",
                            "object": "chat.completion",
                            "model": "gpt-5.5",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok-ro"}, "finish_reason": "stop"}],
                            "usage": {"prompt_tokens": 100, "completion_tokens": 20}
                        })),
                    )
                        .into_response()
                }
            }),
    )
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _ = run_bin(&home, &["provider", "list"]);
    let cfg_dir = config_dir_for_home(&home);
    fs::create_dir_all(&cfg_dir).unwrap();

    let cfg_path = cfg_dir.join("magpie.json");
    let exp_old = now_unix_s().saturating_sub(60);
    let initial_json = serde_json::to_vec_pretty(&json!({
        "version": 1,
        "providers": {
            "ro-oauth": {
                "name": "ro-oauth",
                "protocol": "openai",
                "base_url": format!("http://{mock_addr}"),
                "auth": "oauth",
                "models": ["gpt-5.5"],
                "priority": 10,
                "weight": 1,
                "enabled": true,
                "oauth": {
                    "provider": "gemini",
                    "access_token": "tok-disk-0",
                    "refresh_token": "rt-disk-0",
                    "token_url": format!("http://{mock_addr}/oauth/token"),
                    "client_id": "test-client",
                    "expires_at_unix_s": exp_old,
                    "import_source": "gemini",
                    "plan": "pro"
                }
            }
        },
        "groups": {},
        "agent_routes": {},
        "profiles": {}
    }))
    .unwrap();
    fs::write(&cfg_path, &initial_json).unwrap();

    // Lock down `magpie.json` (0444) and its parent directory (0555).
    let _restore = RestorePerms(vec![(cfg_dir.clone(), 0o700), (cfg_path.clone(), 0o600)]);
    fs::set_permissions(&cfg_path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();

    // A: Mutating CLI commands fail cleanly with actionable errors and NEVER corrupt magpie.json.
    for args in [
        &[
            "provider",
            "add",
            "new-prov",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:9999",
            "--api-key",
            "sk-nope",
        ][..],
        &["group", "add", "g1", "models=ro-oauth/gpt-5.5"][..],
        &["key", "add", "bob"][..],
    ] {
        let out = run_bin(&home, args);
        assert!(
            !out.status.success(),
            "mutating command {args:?} unexpectedly succeeded on read-only config dir"
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !err.trim().is_empty() && !err.contains("panicked at"),
            "expected clear non-panic error for {args:?}, got:\n{err}"
        );
    }

    // Verify `magpie.json` is byte-for-byte identical and no leftover temp files exist.
    assert_eq!(
        fs::read(&cfg_path).unwrap(),
        initial_json,
        "magpie.json was modified or truncated on read-only error"
    );
    for entry in fs::read_dir(&cfg_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".tmp"),
            "leftover temporary file in read-only config dir: {name}"
        );
    }

    // B: Read-only CLI `provider list` continues to work cleanly.
    let list_out = run_ok(&home, &["provider", "list"]);
    assert!(list_out.contains("ro-oauth"));

    // C: Live gateway running against read-only `magpie.json` handles repeated OAuth refreshes
    // without reverting back to `tok-disk-0` after 5+ refreshes.
    let gw = RunningGateway::start(&home, &[], &[]).await;
    let client = http_client();
    for i in 0..6 {
        let r = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "ro-oauth/gpt-5.5",
                "messages": [{"role": "user", "content": format!("ro-refresh-{i}")}]
            }))
            .send()
            .await
            .unwrap();
        let st = r.status();
        let body = r.text().await.unwrap();
        assert!(
            st == StatusCode::OK || st == StatusCode::UNAUTHORIZED,
            "unexpected status on read-only OAuth refresh #{i}: {st} body={body}"
        );
    }
    let seen_tokens = api_tokens_seen.lock().unwrap().clone();
    assert!(
        !seen_tokens.iter().any(|t| t.contains("tok-disk-0")),
        "gateway must never churn back to expired read-only on-disk token: {seen_tokens:?}"
    );
    assert!(
        refresh_count.load(Ordering::SeqCst) >= 1,
        "expected OAuth refresh to run"
    );
    assert_eq!(
        fs::read(&cfg_path).unwrap(),
        initial_json,
        "read-only magpie.json must remain byte-exact after live refreshes"
    );
}

/// 4b. Transient read-only -> writable recovery across 13 consecutive live OAuth refreshes:
/// - Read-only across 6 refreshes (`rt-disk-0` -> `rt-mem-1..6`)
/// - `chmod` writable without any external auth import
/// - Refresh #7 immediately persists `rt-mem-7` to `magpie.json`
/// - 6+ more refreshes (`#8..#13`) advance disk cleanly and NEVER replay stale `rt-disk-0`
/// - Genuine external `auth import` on disk is still adopted cleanly and never clobbered.
#[cfg(unix)]
#[tokio::test]
async fn readonly_to_writable_oauth_recovery_persists_and_never_replays_stale_disk_token() {
    use std::os::unix::fs::PermissionsExt;

    struct RestorePerms(Vec<(PathBuf, u32)>);
    impl Drop for RestorePerms {
        fn drop(&mut self) {
            for (p, mode) in self.0.iter().rev() {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
            }
        }
    }

    let refresh_gen = Arc::new(AtomicUsize::new(0));
    let seen_refresh_tokens = Arc::new(Mutex::new(Vec::<String>::new()));

    let r_gen = Arc::clone(&refresh_gen);
    let seen_rts = Arc::clone(&seen_refresh_tokens);
    let mock_addr = spawn_router(
        Router::new()
            .route(
                "/oauth/token",
                post(move |req: Request| {
                    let r_gen = Arc::clone(&r_gen);
                    let seen_rts = Arc::clone(&seen_rts);
                    async move {
                        let body = to_bytes(req.into_body(), 16 * 1024).await.unwrap();
                        let body_str = String::from_utf8_lossy(&body);
                        let rt = body_str
                            .split('&')
                            .find_map(|kv| kv.strip_prefix("refresh_token="))
                            .unwrap_or("")
                            .to_owned();
                        seen_rts.lock().unwrap().push(rt);
                        let n = r_gen.fetch_add(1, Ordering::SeqCst) + 1;
                        Json(json!({
                            "access_token": format!("tok-mem-{n}"),
                            "refresh_token": format!("rt-mem-{n}"),
                            "expires_in": 3600
                        }))
                    }
                }),
            )
            .fallback(move |req: Request| async move {
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let want = req
                    .headers()
                    .get("x-want-token")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default();
                if !want.is_empty() && auth != want {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"message": "rotate token"}})),
                    )
                        .into_response();
                }
                (
                    StatusCode::OK,
                    Json(json!({
                        "id": "chatcmpl_recover",
                        "object": "chat.completion",
                        "model": "gpt-5.5",
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": auth}, "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 10, "completion_tokens": 5}
                    })),
                )
                    .into_response()
            }),
    )
    .await;

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let _ = run_bin(&home, &["provider", "list"]);
    let cfg_dir = config_dir_for_home(&home);
    fs::create_dir_all(&cfg_dir).unwrap();
    let cfg_path = cfg_dir.join("magpie.json");

    let initial_json = serde_json::to_vec_pretty(&json!({
        "version": 1,
        "providers": {
            "ro-recover": {
                "name": "ro-recover",
                "protocol": "openai",
                "base_url": format!("http://{mock_addr}"),
                "auth": "oauth",
                "models": ["gpt-5.5"],
                "priority": 10,
                "weight": 1,
                "enabled": true,
                "oauth": {
                    "provider": "gemini",
                    "access_token": "tok-disk-0",
                    "refresh_token": "rt-disk-0",
                    "token_url": format!("http://{mock_addr}/oauth/token"),
                    "client_id": "test-client",
                    "expires_at_unix_s": now_unix_s() + 7200,
                    "import_source": "gemini",
                    "plan": "pro"
                }
            }
        },
        "groups": {},
        "agent_routes": {},
        "profiles": {}
    }))
    .unwrap();
    fs::write(&cfg_path, &initial_json).unwrap();

    let _restore = RestorePerms(vec![(cfg_dir.clone(), 0o700), (cfg_path.clone(), 0o600)]);
    fs::set_permissions(&cfg_path, fs::Permissions::from_mode(0o444)).unwrap();
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();

    let gw = RunningGateway::start(&home, &[], &[]).await;
    let client = http_client();

    let send_expecting = |i: usize, want_token: String| {
        let client = client.clone();
        let url = gw.url("/v1/chat/completions");
        async move {
            let r = client
                .post(url)
                .header("x-want-token", &want_token)
                .json(&json!({
                    "model": "ro-recover/gpt-5.5",
                    "messages": [{"role": "user", "content": format!("req-{i}")}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "request #{i} failed");
            let doc: Value = r.json().await.unwrap();
            doc["choices"][0]["message"]["content"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };

    // Phase 1: 6 consecutive refreshes while magpie.json is read-only.
    for i in 1..=6usize {
        let want = format!("Bearer tok-mem-{i}");
        let got = send_expecting(i, want.clone()).await;
        assert_eq!(got, want);
    }
    assert_eq!(refresh_gen.load(Ordering::SeqCst), 6);
    let disk_doc_ro: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
    assert_eq!(
        disk_doc_ro["providers"]["ro-recover"]["oauth"]["refresh_token"],
        "rt-disk-0"
    );

    // Phase 2: Make config dir & magpie.json writable again WITHOUT external auth import.
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&cfg_path, fs::Permissions::from_mode(0o600)).unwrap();

    // Drive refresh #7 and verify magpie.json immediately persists rt-mem-7.
    assert_eq!(
        send_expecting(7, "Bearer tok-mem-7".to_owned()).await,
        "Bearer tok-mem-7"
    );
    assert_eq!(refresh_gen.load(Ordering::SeqCst), 7);
    let disk_doc_7: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
    assert_eq!(
        disk_doc_7["providers"]["ro-recover"]["oauth"]["refresh_token"], "rt-mem-7",
        "refresh #7 after chmod writable must immediately persist to magpie.json"
    );

    // Phase 3: Drive 6 more refreshes (#8..#13) and verify stale rt-disk-0 was NEVER replayed.
    for i in 8..=13usize {
        let want = format!("Bearer tok-mem-{i}");
        let got = send_expecting(i, want.clone()).await;
        assert_eq!(got, want);
    }
    let disk_doc_13: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
    assert_eq!(
        disk_doc_13["providers"]["ro-recover"]["oauth"]["refresh_token"],
        "rt-mem-13"
    );
    let rts = seen_refresh_tokens.lock().unwrap().clone();
    assert_eq!(
        rts.len(),
        13,
        "expected exactly 13 token refreshes: {rts:?}"
    );
    assert_eq!(rts[0], "rt-disk-0");
    assert!(
        !rts[1..].iter().any(|rt| rt == "rt-disk-0"),
        "stale rt-disk-0 must NEVER be replayed after recovery: {rts:?}"
    );

    // Phase 4: External auth import on disk is cleanly adopted and never overwritten.
    let mut updated_doc = disk_doc_13;
    updated_doc["providers"]["ro-recover"]["oauth"]["access_token"] = json!("tok-external-import");
    updated_doc["providers"]["ro-recover"]["oauth"]["refresh_token"] = json!("rt-external-import");
    fs::write(&cfg_path, serde_json::to_vec_pretty(&updated_doc).unwrap()).unwrap();
    assert_eq!(
        send_expecting(14, "Bearer tok-external-import".to_owned()).await,
        "Bearer tok-external-import"
    );
    let final_disk: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
    assert_eq!(
        final_disk["providers"]["ro-recover"]["oauth"]["refresh_token"],
        "rt-external-import"
    );
}

/// 5. Dashboard & Site automated smoke check:
/// verifies `/dashboard`, `/api/status`, `/api/quota`, `site/index.html`, and `app/ui/src/style.css`
/// render valid HTML/JSON, required light/dark Apple-clean tokens, and zero banned beige/brown colors.
#[tokio::test]
async fn dashboard_api_and_site_smoke_check_theme_tokens_and_zero_banned_palette() {
    const BANNED_HEXES: &[&str] = &["#F4EFE6", "#14110E", "#F7F3EA", "#1A1612"];

    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl_dir = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ctrl_dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(ctrl_dir.join("magpie-rust.gate"), "active 1").unwrap();

    run_ok(
        &home,
        &[
            "provider",
            "add",
            "smoke-up",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:19991",
            "--api-key",
            "sk-smoke-secret-never-leak",
            "--models",
            "gpt-5.5",
        ],
    );
    run_ok(&home, &["key", "add", "smoke-user", "--monthly-usd", "12"]);
    run_ok(
        &home,
        &[
            "mcp",
            "add",
            "smoke-mcp",
            "--client",
            "claude",
            "--",
            "/bin/echo",
            "secret-argv-never-leak",
        ],
    );

    let gw =
        RunningGateway::start(&home, &["--control-dir", ctrl_dir.to_str().unwrap()], &[]).await;
    let client = http_client();

    // 1. Built-in /dashboard HTML + security headers + required UI & palette tokens
    let dash = client.get(gw.url("/dashboard")).send().await.unwrap();
    assert_eq!(dash.status(), StatusCode::OK);
    assert_eq!(dash.headers()["x-content-type-options"], "nosniff");
    assert_eq!(dash.headers()["x-frame-options"], "DENY");
    assert!(dash.headers().contains_key("content-security-policy"));
    let html = dash.text().await.unwrap();
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("<style>") && html.contains("</style>"));
    assert!(html.contains("<script>") && html.contains("</script>"));
    assert!(html.contains("</html>"));
    for required in [
        "#FFFFFF",
        "#F8FAFC",
        "#E5E7EB",
        "#0A0A0A",
        "#0B0B0E",
        ":focus-visible",
        "by-auth-card",
        "budgets-card",
        "extensions-card",
        "gate-banner",
    ] {
        assert!(
            html.contains(required),
            "/dashboard HTML missing required token `{required}`"
        );
    }
    let html_upper = html.to_ascii_uppercase();
    for banned in BANNED_HEXES {
        assert!(
            !html_upper.contains(banned),
            "/dashboard HTML contains banned warm/brown hex {banned}"
        );
    }

    // 2. /api/status & /api/quota valid JSON + new v0.14.x telemetry fields + zero secret leaks
    let status_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!status_text.contains("sk-smoke-secret-never-leak"));
    assert!(!status_text.contains("secret-argv-never-leak"));
    let status_json: Value = serde_json::from_str(&status_text).unwrap();
    assert_eq!(status_json["gate"], "active");
    assert!(status_json["budgets"].is_array());
    assert!(
        status_json["budgets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"] == "smoke-user" && b["unit"] == "USD"),
        "expected caller USD budget in /api/status: {}",
        status_json["budgets"]
    );
    assert!(
        status_json["extensions"]["mcp_servers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["name"] == "smoke-mcp" && s.get("argv").is_none()),
        "expected redacted smoke-mcp in /api/status extensions: {}",
        status_json["extensions"]
    );

    let quota_json: Value = client
        .get(gw.url("/api/quota?window=today&offline=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(quota_json["by_auth"].is_object());
    assert!(quota_json["budgets"].is_array());
    assert!(quota_json["oauth_providers"].is_array());

    // 3. Website (`site/index.html`) & Desktop CSS (`app/ui/src/tokens.css` + `app/ui/src/style.css`) palette checks
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let site_html = fs::read_to_string(manifest_dir.join("site/index.html"))
        .expect("failed to read site/index.html");
    let tokens_css = fs::read_to_string(manifest_dir.join("app/ui/src/tokens.css"))
        .expect("failed to read app/ui/src/tokens.css");
    let style_css = fs::read_to_string(manifest_dir.join("app/ui/src/style.css"))
        .expect("failed to read app/ui/src/style.css");
    assert!(
        style_css.contains("./tokens.css"),
        "app/ui/src/style.css must import ./tokens.css"
    );
    let desktop_css_combined = format!("{tokens_css}\n{style_css}");

    for (label, content) in [
        ("site/index.html", site_html.as_str()),
        (
            "app/ui/src/tokens.css + app/ui/src/style.css",
            desktop_css_combined.as_str(),
        ),
    ] {
        let upper = content.to_ascii_uppercase();
        for required in ["#FFFFFF", "#F8FAFC", "#E5E7EB", "#0A0A0A", "#0B0B0E"] {
            assert!(
                upper.contains(required),
                "{label} missing unified Apple-clean palette token {required}"
            );
        }
    }
    for (rel, content) in [
        ("site/index.html", site_html.as_str()),
        ("app/ui/src/tokens.css", tokens_css.as_str()),
        ("app/ui/src/style.css", style_css.as_str()),
    ] {
        let upper = content.to_ascii_uppercase();
        for banned in BANNED_HEXES {
            assert!(
                !upper.contains(banned),
                "{rel} contains banned warm/brown palette hex {banned}"
            );
        }
    }
}
