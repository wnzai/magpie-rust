//! End-to-end integration tests for the real-time observability suite:
//! - Fine-grained token + prompt cache savings, time windows (--today/--7d/--30d),
//!   dimension breakdowns (--by-model/--by-client/--by-account), burn rate, and CSV/JSON export
//! - Fixed-capacity 200-entry request trace ring buffer, `/api/recent`, `/api/events` (JSON & SSE),
//!   `/api/quota` (JSON & CSV), `/dashboard`, and CLI `tail` (`-n`, `--json`, `--errors-only`)
//! - Passive upstream rate-limit / subscription header capture (Anthropic, OpenAI, Codex)
//! - Unified 80% warning & 90% critical alerts across status, quota, quota --watch, /api/status, /api/quota
//! - Strict zero-secret leak audit across all new endpoints and exports.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_cli(home: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(magpie_bin());
    cmd.arg("--home").arg(home).args(args);
    cmd.env_remove("MAGPIE_RUST_CONFIG");
    cmd.env_remove("MAGPIE_RUST_UPSTREAM");
    cmd.env_remove("MAGPIE_RUST_LISTEN");
    cmd.env_remove("MAGPIE_RUST_CLOCK_OFFSET_SECS");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn magpie-rust CLI")
}

fn run_ok(home: &Path, args: &[&str], extra_env: &[(&str, &str)]) -> String {
    let out = run_cli(home, args, extra_env);
    assert!(
        out.status.success(),
        "command {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct RunningGateway {
    addr: SocketAddr,
    child: tokio::process::Child,
}

impl RunningGateway {
    async fn start(home: &Path, extra_env: &[(&str, &str)]) -> Self {
        // Let the gateway bind once. Releasing a probe socket before spawn
        // left its port available to the other parallel gateway fixtures.
        let mut cmd = tokio::process::Command::new(magpie_bin());
        cmd.arg("--home")
            .arg(home)
            .arg("serve")
            .arg("--listen")
            .arg("127.0.0.1:0")
            .kill_on_drop(true);
        cmd.env_remove("MAGPIE_RUST_CONFIG");
        cmd.env_remove("MAGPIE_RUST_UPSTREAM");
        cmd.env_remove("MAGPIE_RUST_LISTEN");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn gateway");
        let stderr = child.stderr.take().unwrap();
        let mut lines = BufReader::new(stderr).lines();
        let addr = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.expect("read gateway startup event") {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return serde_json::from_value::<SocketAddr>(v["address"].clone())
                        .expect("listening event must contain a socket address");
                }
            }
            panic!(
                "gateway stderr closed before listening, exit status: {:?}",
                child.try_wait()
            );
        })
        .await
        .expect("gateway did not report its listening address within 10 seconds");
        assert_eq!(addr.ip(), std::net::Ipv4Addr::LOCALHOST);
        assert_ne!(addr.port(), 0);
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self { addr, child }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for RunningGateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn utc_day_number() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 86_400
}

#[tokio::test]
async fn full_observability_pipeline_cache_failover_ratelimits_alerts_tail_and_csv() {
    let start_day = utc_day_number();
    let home = tempfile::tempdir().unwrap();
    let secret_ant = "sk-ant-obs-secret-99999999999999999999";
    let secret_oai = "sk-oai-obs-secret-88888888888888888888";

    // Mock primary Anthropic upstream: first call returns 429 with rate-limit headers (triggers failover),
    // second call returns 200 with prompt cache read/write usage + 85% token window headers.
    let ant_calls = Arc::new(AtomicUsize::new(0));
    let ant_calls_c = Arc::clone(&ant_calls);
    let ant_app = Router::new()
        .route(
            "/v1/messages",
            post(move || {
                let c = Arc::clone(&ant_calls_c);
                async move {
                    let n = c.fetch_add(1, Ordering::SeqCst);
                    let mut h = HeaderMap::new();
                    h.insert(
                        "anthropic-ratelimit-tokens-limit",
                        HeaderValue::from_static("100000"),
                    );
                    h.insert(
                        "anthropic-ratelimit-tokens-remaining",
                        HeaderValue::from_static("15000"), // 85% used -> WARN alert
                    );
                    h.insert(
                        "anthropic-ratelimit-tokens-reset",
                        HeaderValue::from_static("120s"),
                    );
                    if n == 0 {
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            h,
                            Json(json!({"type": "error", "error": {"type": "rate_limit_error", "message": "slow down"}})),
                        )
                            .into_response()
                    } else {
                        (
                            StatusCode::OK,
                            h,
                            Json(json!({
                                "id": "msg_obs_1",
                                "type": "message",
                                "role": "assistant",
                                "model": "claude-sonnet-4-6",
                                "content": [{"type": "text", "text": "hello cached"}],
                                "stop_reason": "end_turn",
                                "usage": {
                                    "input_tokens": 10000,
                                    "cache_read_input_tokens": 80000,
                                    "cache_creation_input_tokens": 10000,
                                    "output_tokens": 2000
                                }
                            })),
                        )
                            .into_response()
                    }
                }
            }),
        )
        .route(
            "/quota/info",
            get(|| async {
                Json(json!({
                    "info": {
                        "spend": 92.0,
                        "max_budget": 100.0
                    }
                }))
            }),
        );
    let ant_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_addr = ant_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(ant_listener, ant_app).await.unwrap() });

    // Mock backup OpenAI / Codex upstream: returns 200 with OpenAI cached_tokens + x-codex 92% header!
    let oai_app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let mut h = HeaderMap::new();
            h.insert("x-codex-primary-used-percent", HeaderValue::from_static("92.5"));
            h.insert("x-codex-primary-reset-after-seconds", HeaderValue::from_static("600"));
            (
                StatusCode::OK,
                h,
                Json(json!({
                    "id": "chatcmpl_obs_1",
                    "object": "chat.completion",
                    "model": "gpt-5.2",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "hi from backup"}, "finish_reason": "stop"}],
                    "usage": {
                        "prompt_tokens": 20000,
                        "completion_tokens": 1000,
                        "total_tokens": 21000,
                        "prompt_tokens_details": { "cached_tokens": 15000 }
                    }
                })),
            )
        }),
    );
    let oai_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oai_addr = oai_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(oai_listener, oai_app).await.unwrap() });

    // Configure providers + failover group + upstream quotaGroup.
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant-main",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{ant_addr}"),
            "--api-key",
            secret_ant,
            "--models",
            "claude-sonnet-4-6",
            "--quota-limit",
            "120000",
            "--quota-reset",
            "daily",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "oai-backup",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{oai_addr}"),
            "--api-key",
            secret_oai,
            "--models",
            "gpt-5.2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "smart-pool",
            "--models",
            "ant-main/claude-sonnet-4-6,oai-backup/gpt-5.2",
            "--routing",
            "failover",
        ],
        &[],
    );

    // Attach a quotaGroup to ant-main in magpie.json so upstream quota 92% critical alert is also exercised.
    let reg_path: PathBuf = home
        .path()
        .join(".config")
        .join("magpie-rust")
        .join("magpie.json");
    let mut reg_json: Value =
        serde_json::from_str(&std::fs::read_to_string(&reg_path).unwrap()).unwrap();
    reg_json["providers"]["ant-main"]["quota_groups"] = json!([{
        "name": "DailyUSD",
        "url": format!("http://{ant_addr}/quota/info"),
        "used": "$info.spend",
        "limit": "$info.max_budget",
        "unit": "USD"
    }]);
    std::fs::write(&reg_path, serde_json::to_string_pretty(&reg_json).unwrap()).unwrap();

    // Turn on privacy redaction to verify `redacted` flag in trace stream.
    run_ok(home.path(), &["privacy", "on"], &[]);

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = reqwest::Client::new();

    // Request 1: Claude Code hitting smart-pool -> primary returns 429 -> fails over to oai-backup (200, cached_tokens=15000, x-codex=92.5%)
    // Also includes a secret token in prompt to trigger `redacted` flag.
    let r1 = client
        .post(gw.url("/v1/messages"))
        .header("x-magpie-agent", "claude")
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": "group/smart-pool",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "Check key sk-1234567890abcdef1234567890abcdef"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let _ = r1.text().await.unwrap();

    // Request 2: Claude Code hitting ant-main directly -> 200 with cache_read=80000, cache_write=10000, 85% token rate-limit header!
    let r2 = client
        .post(gw.url("/v1/messages"))
        .header("x-magpie-agent", "claude")
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": "ant-main/claude-sonnet-4-6",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "Hello cache test"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let _ = r2.text().await.unwrap();

    // Request 3: OpenCode hitting oai-backup directly -> 200
    let r3 = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-agent", "opencode")
        .json(&json!({
            "model": "oai-backup/gpt-5.2",
            "messages": [{"role": "user", "content": "OpenCode ping"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    let _ = r3.text().await.unwrap();

    // Request 4: Trigger loop_blocked via identical requests (max_identical_requests = 3 by default; 4th is blocked)
    for i in 0..4 {
        let resp = client
            .post(gw.url("/v1/chat/completions"))
            .header("x-magpie-agent", "codex")
            .json(&json!({
                "model": "oai-backup/gpt-5.2",
                "messages": [{"role": "user", "content": "repeat me"}]
            }))
            .send()
            .await
            .unwrap();
        if i == 3 {
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        }
        let _ = resp.text().await.unwrap();
    }

    // 1. Verify /api/status has usage_windows, burn_rate, rate_limits, alerts, and enriched recent_requests with zero secret leaks!
    let status_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        !status_text.contains(secret_ant),
        "/api/status leaked ant secret"
    );
    assert!(
        !status_text.contains(secret_oai),
        "/api/status leaked oai secret"
    );
    let status_json: Value = serde_json::from_str(&status_text).unwrap();
    if utc_day_number() == start_day {
        assert!(
            status_json["usage_windows"]["today"]["requests"]
                .as_u64()
                .unwrap()
                >= 6
        );
    } else {
        assert!(
            status_json["usage_windows"]["all"]["requests"]
                .as_u64()
                .unwrap()
                >= 6
        );
    }
    assert!(
        status_json["usage_ledger"]["totals"]["cache_read_tokens"]
            .as_u64()
            .unwrap()
            > 80_000
    );
    assert!(
        status_json["usage_ledger"]["totals"]["cache_saved_usd"]
            .as_f64()
            .unwrap()
            > 0.2
    );
    assert!(
        status_json["usage_ledger"]["by_model"]["claude-sonnet-4-6"]["success"].as_u64() == Some(1)
    );
    assert!(
        status_json["usage_ledger"]["by_client"]["Claude Code"]["requests"]
            .as_u64()
            .unwrap()
            >= 2
    );
    assert!(
        status_json["usage_ledger"]["by_client"]["OpenCode"]["requests"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert!(
        status_json["usage_ledger"]["by_client"]["Codex"]["requests"]
            .as_u64()
            .unwrap()
            >= 3
    );
    assert!(
        status_json["burn_rate"]["tokens_per_minute"]
            .as_f64()
            .unwrap()
            > 0.0
    );

    // Rate limits passively captured for both ant-main (85%) and oai-backup (92.5%)
    let rate_limits = status_json["rate_limits"].as_array().unwrap();
    assert!(
        rate_limits.iter().any(|w| w["provider"] == "ant-main"
            && w["window"] == "tokens"
            && w["used_percent"] == 85.0),
        "missing ant-main 85% window: {rate_limits:?}"
    );
    assert!(
        rate_limits.iter().any(|w| w["provider"] == "oai-backup"
            && w["window"] == "codex_primary"
            && w["used_percent"] == 92.5),
        "missing oai-backup 92.5% window: {rate_limits:?}"
    );

    // Alerts include both 90%+ critical and 80%+ warning!
    let alerts = status_json["alerts"].as_array().unwrap();
    assert!(
        alerts
            .iter()
            .any(|a| a["severity"] == "critical" && a["provider"] == "oai-backup"),
        "missing critical alert: {alerts:?}"
    );
    assert!(
        alerts
            .iter()
            .any(|a| a["severity"] == "warning" && a["provider"] == "ant-main"),
        "missing warning alert: {alerts:?}"
    );

    // 2. Verify /api/events JSON, /api/recent, /api/quota (JSON + CSV), and /dashboard
    let events_json: Value = client
        .get(gw.url("/api/events?limit=20"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let evs = events_json["events"].as_array().unwrap();
    assert!(
        evs.iter().any(|e| {
            let flags = e["flags"].as_array().unwrap();
            flags.iter().any(|f| f == "failover") && flags.iter().any(|f| f == "redacted")
        }),
        "expected failover+redacted trace in {evs:?}"
    );
    assert!(
        evs.iter().any(|e| {
            e["flags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "loop_blocked")
        }),
        "expected loop_blocked trace in {evs:?}"
    );

    let errs_json: Value = client
        .get(gw.url("/api/recent?limit=20&errors_only=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!errs_json["events"].as_array().unwrap().is_empty());
    assert!(
        errs_json["events"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["blocked"] == true || e["status"].as_u64().unwrap_or(0) >= 400)
    );

    let api_quota: Value = client
        .get(gw.url("/api/quota?window=today&offline=false"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(api_quota["window"], "today");
    assert!(
        api_quota["upstream_quotas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|q| q["provider"] == "ant-main" && q["used_percent"] == 92.0)
    );
    assert!(
        api_quota["alerts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["source"] == "upstream_quota" && a["severity"] == "critical")
    );

    let api_csv = client
        .get(gw.url("/api/quota?window=all&format=csv"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(api_csv.starts_with("window,dimension,name,requests,"));
    assert!(api_csv.contains("all,model,claude-sonnet-4-6,"));
    assert!(api_csv.contains("all,client,Claude Code,"));
    assert!(!api_csv.contains(secret_ant));
    assert!(!api_csv.contains(secret_oai));
    if utc_day_number() == start_day {
        let api_today_csv = client
            .get(gw.url("/api/quota?window=today&format=csv"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(api_today_csv.contains("today,model,claude-sonnet-4-6,"));
        assert!(api_today_csv.contains("today,client,Claude Code,"));
    }

    let dash = client.get(gw.url("/dashboard")).send().await.unwrap();
    assert_eq!(dash.status(), StatusCode::OK);
    assert_eq!(
        dash.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert!(
        dash.headers()
            .get("content-security-policy")
            .and_then(|v| v.to_str().ok())
            .is_some_and(
                |csp| csp.contains("default-src 'none'") && csp.contains("connect-src 'self'")
            )
    );
    let dash_html = dash.text().await.unwrap();
    assert!(dash_html.contains("Magpie-Rust") && dash_html.contains("/api/events"));

    // 3. Verify CLI `quota` flags (--today, --by-model, --by-client, --export csv/json, --watch)
    let listen_env = gw.addr.to_string();
    let cli_env = [("MAGPIE_RUST_LISTEN", listen_env.as_str())];

    let q_human = run_ok(
        home.path(),
        &["quota", "--today", "--by-model", "--by-client"],
        &cli_env,
    );
    assert!(q_human.contains("Totals (today):"), "{q_human}");
    assert!(q_human.contains("By Model:"), "{q_human}");
    assert!(q_human.contains("By Client:"), "{q_human}");
    assert!(q_human.contains("Prompt Cache:"), "{q_human}");
    assert!(q_human.contains("Burn Rate"), "{q_human}");
    assert!(q_human.contains("Upstream Rate-Limit Windows"), "{q_human}");
    assert!(q_human.contains("CRITICAL"), "{q_human}");

    let q_csv_all = run_ok(
        home.path(),
        &["quota", "--by-model", "--export", "csv", "--offline"],
        &cli_env,
    );
    assert!(q_csv_all.starts_with("window,dimension,name,requests,"));
    assert!(q_csv_all.contains("all,model,claude-sonnet-4-6,"));
    assert!(!q_csv_all.contains(",client,"));

    let q_csv = run_ok(
        home.path(),
        &[
            "quota",
            "--today",
            "--by-model",
            "--export",
            "csv",
            "--offline",
        ],
        &cli_env,
    );
    assert!(q_csv.starts_with("window,dimension,name,requests,"));
    if utc_day_number() == start_day {
        assert!(q_csv.contains("today,model,claude-sonnet-4-6,"));
    }
    assert!(!q_csv.contains(",client,"));

    let q_watch = run_ok(
        home.path(),
        &[
            "quota",
            "--watch",
            "--interval",
            "0.5",
            "--iterations",
            "1",
            "--offline",
        ],
        &cli_env,
    );
    assert!(
        q_watch.contains("Magpie-Rust Live Quota Monitor"),
        "{q_watch}"
    );
    assert!(q_watch.contains("Recent Requests"), "{q_watch}");

    // 4. Verify CLI `tail` (-n, --json, --errors-only)
    let tail_human = run_ok(home.path(), &["tail", "-n", "10"], &cli_env);
    assert!(tail_human.contains("Claude Code"), "{tail_human}");
    assert!(tail_human.contains("failover"), "{tail_human}");

    let tail_json = run_ok(
        home.path(),
        &["tail", "-n", "10", "--json", "--errors-only"],
        &cli_env,
    );
    let parsed_lines: Vec<Value> = tail_json
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(!parsed_lines.is_empty());
    assert!(
        parsed_lines
            .iter()
            .all(|r| r["blocked"] == true || r["status"].as_u64().unwrap_or(0) >= 400)
    );
}

#[tokio::test]
async fn track_b_token_breakdown_task_budget_failover_trace_and_cli_status() {
    let start_day = utc_day_number();
    let home = tempfile::tempdir().unwrap();

    // Primary returns 429 with standard OpenAI/generic rate-limit headers + Retry-After: 45
    let primary_app = Router::new().route(
        "/v1/messages",
        post(|| async {
            let mut h = HeaderMap::new();
            h.insert("retry-after", HeaderValue::from_static("45"));
            h.insert("x-ratelimit-limit-requests", HeaderValue::from_static("100"));
            h.insert("x-ratelimit-remaining-requests", HeaderValue::from_static("5"));
            h.insert("x-ratelimit-reset-requests", HeaderValue::from_static("45s"));
            h.insert("x-ratelimit-limit-tokens", HeaderValue::from_static("50000"));
            h.insert("x-ratelimit-remaining-tokens", HeaderValue::from_static("2500"));
            h.insert("x-ratelimit-reset-tokens", HeaderValue::from_static("45s"));
            (
                StatusCode::TOO_MANY_REQUESTS,
                h,
                Json(json!({"type": "error", "error": {"type": "rate_limit_error", "message": "limit hit"}})),
            )
        }),
    );
    let primary_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_addr = primary_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(primary_listener, primary_app).await.unwrap() });

    // Backup returns 200 with cache_read + cache_write tokens
    let backup_app = Router::new().route(
        "/v1/messages",
        post(|| async {
            let mut h = HeaderMap::new();
            h.insert(
                "anthropic-ratelimit-requests-limit",
                HeaderValue::from_static("200"),
            );
            h.insert(
                "anthropic-ratelimit-requests-remaining",
                HeaderValue::from_static("180"),
            );
            h.insert(
                "anthropic-ratelimit-requests-reset",
                HeaderValue::from_static("60s"),
            );
            (
                StatusCode::OK,
                h,
                Json(json!({
                    "id": "msg_b_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-sonnet-4-6",
                    "content": [{"type": "text", "text": "backup ok"}],
                    "stop_reason": "end_turn",
                    "usage": {
                        "input_tokens": 2000,
                        "cache_read_input_tokens": 12000,
                        "cache_creation_input_tokens": 1000,
                        "output_tokens": 500
                    }
                })),
            )
        }),
    );
    let backup_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_addr = backup_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(backup_listener, backup_app).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "prov-primary",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{primary_addr}"),
            "--api-key",
            "sk-primary-secret-111",
            "--models",
            "claude-sonnet-4-6",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "prov-backup",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{backup_addr}"),
            "--api-key",
            "sk-backup-secret-222",
            "--models",
            "claude-sonnet-4-6",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "ha-pool",
            "--models",
            "prov-primary/claude-sonnet-4-6,prov-backup/claude-sonnet-4-6",
            "--routing",
            "failover",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &[("MAGPIE_RUST_MAX_TASK_REQUESTS", "2")]).await;
    let client = reqwest::Client::new();

    // Request 1 with X-Magpie-Task-Id: primary 429 (Retry-After 45) -> fails over to prov-backup
    let r1 = client
        .post(gw.url("/v1/messages"))
        .header("x-magpie-agent", "claude")
        .header("x-magpie-task-id", "sprint-obs")
        .json(&json!({
            "model": "group/ha-pool",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "first task request"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(r1.headers()["x-magpie-provider"], "prov-backup");
    assert_eq!(r1.headers()["x-magpie-failover-from"], "prov-primary");
    assert_eq!(r1.headers()["x-magpie-failover-reason"], "http_429");
    let _ = r1.text().await.unwrap();

    // Request 2 with same task ID: hits budget 2/2 (100%)
    let r2 = client
        .post(gw.url("/v1/messages"))
        .header("x-magpie-agent", "claude")
        .header("x-magpie-task-id", "sprint-obs")
        .json(&json!({
            "model": "group/ha-pool",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "second task request"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let _ = r2.text().await.unwrap();

    // Request 3 exceeds task budget (max_task_requests=2) -> blocked with task_requests_exceeded
    let r3 = client
        .post(gw.url("/v1/messages"))
        .header("x-magpie-agent", "claude")
        .header("x-magpie-task-id", "sprint-obs")
        .json(&json!({
            "model": "group/ha-pool",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": "third task request"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::BAD_REQUEST);
    let _ = r3.text().await.unwrap();

    // Verify /api/status enriched fields
    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["current_provider"], "prov-backup");

    // Per-provider & per-model total_tokens + cache_read + cache_write + USD cost
    let bp = &st["usage_ledger"]["by_provider"]["prov-backup"];
    assert_eq!(bp["input_tokens"], 30_000);
    assert_eq!(bp["output_tokens"], 1_000);
    assert_eq!(bp["cache_read_tokens"], 24_000);
    assert_eq!(bp["cache_write_tokens"], 2_000);
    assert_eq!(bp["total_tokens"], 31_000);
    assert!(bp["cost_usd"].as_f64().unwrap() > 0.0);
    assert_eq!(
        st["usage_ledger"]["by_model"]["claude-sonnet-4-6"]["total_tokens"],
        31_000
    );
    assert_eq!(
        st["usage_windows"]["all"]["by_provider"]["prov-backup"]["total_tokens"],
        31_000
    );
    if utc_day_number() == start_day {
        assert_eq!(
            st["usage_windows"]["today"]["by_provider"]["prov-backup"]["total_tokens"],
            31_000
        );
    }

    // Per-task budget progress + tokens + USD cost
    let task = st["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "sprint-obs")
        .expect("sprint-obs task");
    assert_eq!(task["requests"]["used"], 2);
    assert_eq!(task["requests"]["limit"], 2);
    assert_eq!(task["requests_used_percent"], 100.0);
    assert_eq!(task["total_tokens"], 31_000);
    assert_eq!(task["cache_read_tokens"], 24_000);
    assert_eq!(task["cache_write_tokens"], 2_000);
    assert!(task["cost_usd"].as_f64().unwrap() > 0.0);

    // Rate-limit snapshots & 429 cooldown captured from headers
    assert!(
        st["rate_limits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["provider"] == "prov-primary"
                && w["window"] == "requests"
                && w["remaining"] == 5.0
                && w["limit"] == 100.0)
    );
    assert!(st["cooldowns"].as_array().unwrap().iter().any(
        |cd| cd["provider"] == "prov-primary" && cd["remaining_seconds"].as_u64().unwrap() > 0
    ));

    // Trace carries failover_from + failover_reason
    let fo_trace = st["recent_requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["failover_from"] == "prov-primary")
        .expect("failover trace entry");
    assert_eq!(fo_trace["failover_reason"], "http_429");

    // CLI status, quota, and tail surface all of the above clearly
    let listen_env = gw.addr.to_string();
    let cli_env = [("MAGPIE_RUST_LISTEN", listen_env.as_str())];

    let cli_status = run_ok(home.path(), &["status", "--offline"], &cli_env);
    assert!(cli_status.contains("serving: prov-backup"), "{cli_status}");
    assert!(cli_status.contains("429 cooldown"), "{cli_status}");
    assert!(cli_status.contains("Task Budgets:"), "{cli_status}");
    assert!(cli_status.contains("sprint-obs"), "{cli_status}");
    assert!(
        cli_status.contains("prov-primary -> prov-backup"),
        "{cli_status}"
    );
    assert!(
        cli_status.contains("task_requests_exceeded"),
        "{cli_status}"
    );

    let cli_quota = run_ok(home.path(), &["quota", "--offline"], &cli_env);
    assert!(cli_quota.contains("TOTAL"), "{cli_quota}");
    assert!(cli_quota.contains("Active Task Budgets:"), "{cli_quota}");
    assert!(cli_quota.contains("sprint-obs"), "{cli_quota}");

    let cli_tail = run_ok(home.path(), &["tail", "-n", "10"], &cli_env);
    assert!(
        cli_tail.contains("failover:prov-primary(http_429)"),
        "{cli_tail}"
    );
}

#[tokio::test]
async fn audit_regressions_h1_m1_l2_extreme_and_negative_headers_and_dashboard_security() {
    let home = tempfile::tempdir().unwrap();

    // Upstream sends extreme reset headers (H1) AND negative rate-limit headers (M1).
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            let mut h = HeaderMap::new();
            h.insert(
                "x-ratelimit-limit-tokens",
                HeaderValue::from_static("100000"),
            );
            h.insert(
                "x-ratelimit-remaining-tokens",
                HeaderValue::from_static("50000"),
            );
            h.insert(
                "x-ratelimit-reset-tokens",
                HeaderValue::from_static("999999999999999999999999999s"),
            );
            h.insert(
                "x-ratelimit-limit-requests",
                HeaderValue::from_static("-10"),
            );
            h.insert(
                "x-ratelimit-remaining-requests",
                HeaderValue::from_static("-5"),
            );
            h.insert(
                "x-ratelimit-reset-requests",
                HeaderValue::from_static("1e20"),
            );
            h.insert(
                "anthropic-ratelimit-unified-5h-utilization",
                HeaderValue::from_static("-0.5"),
            );
            (
                StatusCode::OK,
                h,
                Json(json!({
                    "id": "msg_h1_m1",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-sonnet-4-6",
                    "content": [{"type": "text", "text": "ok"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 100, "output_tokens": 20}
                })),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "edge-prov",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{addr}"),
            "--api-key",
            "sk-edge-secret",
            "--models",
            "claude-sonnet-4-6",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = reqwest::Client::new();

    let resp = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "edge-prov/claude-sonnet-4-6",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "ping"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let _ = resp.text().await.unwrap();

    // H1: /api/status and /api/quota must NOT panic on extreme reset timestamps.
    for ep in ["/api/status", "/api/quota?window=all&offline=true"] {
        let r = client.get(gw.url(ep)).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{ep} failed");
        let doc: Value = r.json().await.unwrap();
        let rls = doc["rate_limits"].as_array().unwrap();
        // M1: negative requests & unified_5h windows rejected; only valid tokens window remains.
        assert_eq!(rls.len(), 1, "unexpected windows on {ep}: {rls:?}");
        assert_eq!(rls[0]["window"], "tokens");
        assert!(rls[0]["reset_unix_ms"].as_u64().is_some());
        assert!(
            rls[0]["reset_in_seconds"].as_u64().unwrap() <= 365 * 86_400 + 5,
            "reset countdown must be clamped: {:?}",
            rls[0]
        );
        assert!(doc["alerts"].as_array().unwrap().is_empty());
    }

    // L2: /dashboard security headers + zh-TW support.
    let dash = client.get(gw.url("/dashboard")).send().await.unwrap();
    assert_eq!(dash.status(), StatusCode::OK);
    assert_eq!(
        dash.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        dash.headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        dash.headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    let csp = dash
        .headers()
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(csp.contains("default-src 'none'"), "{csp}");
    assert!(csp.contains("connect-src 'self'"), "{csp}");
    assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    let body = dash.text().await.unwrap();
    assert!(body.contains("zh-TW") && body.contains("單任務預算進度"));
    // Dashboard provider serving/cooldown & rate-limit label regressions:
    assert!(
        body.contains("hasCurrentProv?st.current_provider===p.name:fallbackName===p.name"),
        "dashboard must strictly match current_provider when present"
    );
    assert!(
        body.contains("cdUntil?\"warn\""),
        "cooling provider dot must use warn state, not green ok"
    );
    assert!(
        body.contains("#windows .bar-row{grid-template-columns:minmax(0,max-content)"),
        "rate-limit window labels must not be artificially truncated at 9.5rem on desktop"
    );
}

#[tokio::test]
async fn same_origin_429_failover_sets_single_current_provider_and_primary_cooldown() {
    let home = tempfile::tempdir().unwrap();

    // Two providers sharing the exact same host:port origin (/p429 -> 429, /pok -> 200).
    let app = Router::new()
        .route(
            "/p429/v1/messages",
            post(|| async {
                let mut h = HeaderMap::new();
                h.insert("retry-after", HeaderValue::from_static("60"));
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    h,
                    Json(json!({"type": "error", "error": {"type": "rate_limit_error", "message": "limit"}})),
                )
            }),
        )
        .route(
            "/pok/v1/messages",
            post(|| async {
                let mut h = HeaderMap::new();
                h.insert("x-ratelimit-limit-requests", HeaderValue::from_static("100"));
                h.insert("x-ratelimit-remaining-requests", HeaderValue::from_static("72"));
                h.insert("x-ratelimit-reset-requests", HeaderValue::from_static("120s"));
                (
                    StatusCode::OK,
                    h,
                    Json(json!({
                        "id": "msg_same_origin",
                        "type": "message",
                        "role": "assistant",
                        "model": "claude-opus-5-5",
                        "content": [{"type": "text", "text": "ok"}],
                        "stop_reason": "end_turn",
                        "usage": {"input_tokens": 1200, "output_tokens": 340}
                    })),
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anth-primary",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{addr}/p429"),
            "--api-key",
            "sk-primary",
            "--models",
            "claude-opus-5-5",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anth-backup",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{addr}/pok"),
            "--api-key",
            "sk-backup",
            "--models",
            "claude-opus-5-5",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "opus-pool",
            "--models",
            "anth-primary/claude-opus-5-5,anth-backup/claude-opus-5-5",
            "--strategy",
            "failover",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &[]).await;
    let client = reqwest::Client::new();
    let resp = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "group/opus-pool",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "ping"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-magpie-provider")
            .and_then(|v| v.to_str().ok()),
        Some("anth-backup")
    );
    let _ = resp.text().await.unwrap();

    let st: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st["current_provider"], "anth-backup");
    let cooldowns = st["cooldowns"].as_array().unwrap();
    assert_eq!(
        cooldowns.len(),
        1,
        "expected exactly one active cooldown: {cooldowns:?}"
    );
    assert_eq!(cooldowns[0]["provider"], "anth-primary");
    assert!(cooldowns[0]["remaining_seconds"].as_u64().unwrap_or(0) > 0);
}

#[cfg(unix)]
#[tokio::test]
async fn audit_regression_m2_direct_serve_sigterm_flushes_ledger_cleanly() {
    let home = tempfile::tempdir().unwrap();
    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            Json(json!({
                "id": "msg_m2",
                "type": "message",
                "role": "assistant",
                "model": "claude-sonnet-4-6",
                "content": [{"type": "text", "text": "ok"}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 10, "output_tokens": 5}
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "sig-prov",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{addr}"),
            "--api-key",
            "sk-sig-secret",
            "--models",
            "claude-sonnet-4-6",
        ],
        &[],
    );

    // Start direct `serve` (no MAGPIE_RUST_BACKGROUND_LEASE).
    let mut gw =
        RunningGateway::start(home.path(), &[("MAGPIE_RUST_DUPLICATE_WINDOW_MS", "0")]).await;
    let client = reqwest::Client::new();

    // Send 4 rapid requests within the 100ms state-flush coalescing window so usage-state.json is dirty.
    for i in 0..4 {
        let r = client
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model": "sig-prov/claude-sonnet-4-6",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": format!("msg {i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let _ = r.text().await.unwrap();
    }

    let pid = gw.child.id().expect("child pid");
    let kill_status = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()
        .expect("send SIGTERM");
    assert!(kill_status.success());

    let exit_status = tokio::time::timeout(Duration::from_secs(5), gw.child.wait())
        .await
        .expect("gateway must exit gracefully on SIGTERM")
        .expect("wait child");
    assert!(
        exit_status.success(),
        "direct serve must exit cleanly (code 0) on SIGTERM, got {exit_status}"
    );

    // Drop for UsageLedger must have flushed usage-state.json with all 4 requests.
    let state_path = home
        .path()
        .join(".config")
        .join("magpie-rust")
        .join("usage-state.json");
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(&state_path).unwrap()).unwrap();
    assert_eq!(saved["totals"]["requests"], 4);
    assert_eq!(saved["totals"]["input_tokens"], 40);
    assert_eq!(saved["totals"]["output_tokens"], 20);
}

#[tokio::test]
async fn privacy_redacts_secret_task_id_across_status_events_csv_and_dashboard_while_preserving_budget()
 {
    let home = tempfile::tempdir().unwrap();
    let secret = "run24-private-fixture";
    let key_secret = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";

    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move {
            let text = body["messages"][0]["content"]
                .as_str()
                .unwrap_or("")
                .to_owned();
            assert!(
                !text.contains(secret) && !text.contains(key_secret),
                "upstream must never receive raw secret in body: {text}"
            );
            (
                StatusCode::OK,
                Json(json!({
                    "id": "chatcmpl_task_privacy",
                    "object": "chat.completion",
                    "model": "echo",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 12, "completion_tokens": 6, "total_tokens": 18}
                })),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "priv-prov",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{addr}"),
            "--api-key",
            "sk-upstream-never-leak",
            "--models",
            "echo",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &[
            ("MAGPIE_RUST_PRIVACY", "1"),
            ("MAGPIE_RUST_PRIVACY_LITERALS", secret),
            ("MAGPIE_RUST_MAX_TASK_REQUESTS", "1"),
            ("MAGPIE_RUST_DUPLICATE_WINDOW_MS", "0"),
        ],
    )
    .await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    // 1. Send secret literal as both body content and X-Magpie-Task-Id.
    let first = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-task-id", secret)
        .json(&json!({
            "model": "priv-prov/echo",
            "messages": [{"role": "user", "content": format!("hide {secret}")}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()["x-magpie-task-requests"], "1");
    let first_body: Value = first.json().await.unwrap();
    assert_eq!(
        first_body["choices"][0]["message"]["content"],
        format!("hide {secret}")
    );

    // 2. Second request with the same secret X-Magpie-Task-Id must still trigger 400 task_requests_exceeded.
    let second = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-task-id", secret)
        .json(&json!({
            "model": "priv-prov/echo",
            "messages": [{"role": "user", "content": "second request"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::BAD_REQUEST);
    let second_text = second.text().await.unwrap();
    assert!(
        second_text.contains("task_requests_exceeded"),
        "expected task_requests_exceeded, got: {second_text}"
    );
    assert!(
        !second_text.contains(secret),
        "400 response must not echo secret task id: {second_text}"
    );

    // 3. Built-in sensitive pattern (API key) as X-Magpie-Task-Id gets its own budget bucket and redaction.
    let third = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-task-id", key_secret)
        .json(&json!({
            "model": "priv-prov/echo",
            "messages": [{"role": "user", "content": "benign body"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(third.status(), StatusCode::OK);
    assert_eq!(third.headers()["x-magpie-task-requests"], "1");
    let _ = third.text().await.unwrap();

    let fourth = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-task-id", key_secret)
        .json(&json!({
            "model": "priv-prov/echo",
            "messages": [{"role": "user", "content": "second api-key task"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(fourth.status(), StatusCode::BAD_REQUEST);
    assert!(
        fourth
            .text()
            .await
            .unwrap()
            .contains("task_requests_exceeded")
    );

    // 4. /api/status?flush=true must expose redacted tasks[].id & recent_requests[].task with zero raw leakage.
    let status_text = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        !status_text.contains(secret) && !status_text.contains(key_secret),
        "/api/status leaked raw secret task id: {status_text}"
    );
    let status: Value = serde_json::from_str(&status_text).unwrap();
    let tasks = status["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    let token_task_id = tasks[0]["id"].as_str().unwrap();
    let key_task_id = tasks[1]["id"].as_str().unwrap();
    assert!(
        token_task_id.starts_with("{{TOKEN_") && token_task_id.ends_with("}}"),
        "expected TOKEN placeholder for literal task id, got: {token_task_id}"
    );
    assert!(
        key_task_id.starts_with("{{API_KEY_") && key_task_id.ends_with("}}"),
        "expected API_KEY placeholder for api-key task id, got: {key_task_id}"
    );
    assert_eq!(tasks[0]["requests"]["used"], 1);
    assert_eq!(tasks[0]["requests"]["limit"], 1);
    assert_eq!(tasks[1]["requests"]["used"], 1);
    assert_eq!(tasks[1]["requests"]["limit"], 1);

    // Polling /api/status again must not inflate privacy.redacted_count.
    let status_again: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        status_again["privacy"]["redacted_count"], status["privacy"]["redacted_count"],
        "polling /api/status must not mutate privacy.redacted_count"
    );

    // 5. /api/recent & /api/events (JSON) must redact task fields.
    for path in ["/api/recent?limit=20", "/api/events?limit=20"] {
        let body = client
            .get(gw.url(path))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            !body.contains(secret) && !body.contains(key_secret),
            "{path} leaked raw secret task id: {body}"
        );
        assert!(
            body.contains(token_task_id),
            "{path} missing redacted literal task id"
        );
        assert!(
            body.contains(key_task_id),
            "{path} missing redacted api-key task id"
        );
    }

    // 6. /api/events?stream=true (SSE) must emit redacted task fields with zero raw leakage.
    let mut sse_resp = client
        .get(gw.url("/api/events?stream=true&limit=20"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), StatusCode::OK);
    let mut sse_buf = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), sse_resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                sse_buf.push_str(&String::from_utf8_lossy(&chunk));
                if sse_buf.matches("event: request").count() >= 4 {
                    break;
                }
            }
            _ => break,
        }
    }
    assert!(
        sse_buf.matches("event: request").count() >= 4,
        "expected >=4 SSE request events, got:\n{sse_buf}"
    );
    assert!(
        !sse_buf.contains(secret) && !sse_buf.contains(key_secret),
        "/api/events?stream=true leaked raw secret task id:\n{sse_buf}"
    );
    assert!(sse_buf.contains(token_task_id));
    assert!(sse_buf.contains(key_task_id));

    // 7. /api/quota?window=today&format=csv must not contain any secret.
    let csv = client
        .get(gw.url("/api/quota?window=today&format=csv"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!csv.contains(secret) && !csv.contains(key_secret));

    // 8. Dashboard HTML + live /api/status renders redacted task IDs in #tasks with zero raw leakage.
    let dash_html = client
        .get(gw.url("/dashboard"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!dash_html.contains(secret) && !dash_html.contains(key_secret));
    if Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        let script = dash_html
            .split("<script>")
            .nth(1)
            .unwrap()
            .split("</script>")
            .next()
            .unwrap();
        let check_dir = tempfile::tempdir().unwrap();
        let dash_path = check_dir.path().join("dashboard.js");
        let status_path = check_dir.path().join("status.json");
        let expected_path = check_dir.path().join("expected.json");
        let harness_path = check_dir.path().join("harness.js");
        std::fs::write(&dash_path, script).unwrap();
        std::fs::write(&status_path, &status_text).unwrap();
        std::fs::write(
            &expected_path,
            serde_json::to_string(&json!({
                "token_id": token_task_id,
                "key_id": key_task_id,
                "secret": secret,
                "key_secret": key_secret,
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(
            &harness_path,
            r#"
const fs = require("fs");
const vm = require("vm");
const script = fs.readFileSync(process.argv[2], "utf8");
const statusDataInput = JSON.parse(fs.readFileSync(process.argv[3], "utf8"));
const expected = JSON.parse(fs.readFileSync(process.argv[4], "utf8"));
const els = new Map();
const classList = () => { const s = new Set(); return { add: c => s.add(c), remove: c => s.delete(c), contains: c => s.has(c), toggle: (c, on) => { (on ?? !s.has(c)) ? s.add(c) : s.delete(c); } }; };
const el = id => {
  if (!els.has(id)) els.set(id, { id, innerHTML: "", textContent: "", className: "", checked: false, href: "", dataset: {}, style: {}, classList: classList(), onclick: null, addEventListener() {}, querySelectorAll: () => [], querySelector: () => null });
  return els.get(id);
};
const ctx = {
  document: { getElementById: el, documentElement: { dataset: {}, lang: "en" }, querySelectorAll: () => [], addEventListener() {}, createRange: () => ({ selectNodeContents() {} }) },
  matchMedia: () => ({ matches: false, addEventListener() {} }),
  localStorage: { getItem: () => null, setItem() {} },
  navigator: { language: "en-US", clipboard: { writeText: async () => {} } },
  fetch: async () => ({ ok: false, json: async () => ({}) }),
  EventSource: function () { this.addEventListener = () => {}; },
  setInterval: () => 0, setTimeout: () => 0, clearTimeout() {}, getSelection: () => ({ removeAllRanges() {}, addRange() {} }),
  Date, Math, Number, String, JSON, Object, Array, Map, Set, Promise, RegExp, encodeURIComponent, console,
};
ctx.window = ctx; ctx.globalThis = ctx;
vm.createContext(ctx);
vm.runInContext(script + "\n;globalThis.__render = (st) => { statusData = st; renderStatusPanels(); };", ctx);
ctx.__render(statusDataInput);
const tasksHtml = el("tasks").innerHTML;
if (!tasksHtml.includes(expected.token_id) || !tasksHtml.includes(expected.key_id)) {
  console.error("missing redacted placeholders in #tasks:", tasksHtml);
  process.exit(1);
}
if (tasksHtml.includes(expected.secret) || tasksHtml.includes(expected.key_secret)) {
  console.error("raw secret leaked in #tasks:", tasksHtml);
  process.exit(1);
}
console.log("DASHBOARD_TASKS_REDACTED_OK");
"#,
        )
        .unwrap();
        let out = Command::new("node")
            .arg(&harness_path)
            .arg(&dash_path)
            .arg(&status_path)
            .arg(&expected_path)
            .output()
            .expect("run node dashboard check");
        assert!(
            out.status.success(),
            "dashboard task redaction check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("DASHBOARD_TASKS_REDACTED_OK"));
    }
}
