//! Integration tests for original Magpie migration (`import-magpie`),
//! single-provider multi-key failover (429/401/403), native `/v1/responses` +
//! `<provider>/<model>` prefix routing, upstream `quotaGroups` probing, and
//! lossless wiring/restoration of complex Claude Code / Codex configs.

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Output, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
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

fn run_bin(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.arg("--home")
        .arg(home)
        .args(args)
        .envs(envs.iter().copied());
    cmd.output().unwrap()
}

fn run_ok(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> String {
    let out = run_bin(home, args, envs);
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
    process: Child,
}

impl RunningGateway {
    async fn start(home: &Path, extra_args: &[&str], envs: &[(&str, &str)]) -> Self {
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
            .envs(envs.iter().copied())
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
            process: child,
        }
    }

    // kill_on_drop starts termination but does not wait for the profile lock
    // to be released. A following offline probe requires exclusive access.
    async fn stop(mut self) {
        timeout(Duration::from_secs(5), self.process.kill())
            .await
            .expect("gateway did not exit")
            .expect("cannot stop test gateway");
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

#[test]
fn import_magpie_dry_run_overwrite_0600_and_redaction() {
    let home = tempfile::tempdir().unwrap();
    let legacy_dir = home.path().join("legacy-magpie");
    fs::create_dir_all(&legacy_dir).unwrap();
    let providers_path = legacy_dir.join("providers.json");
    let secret_ant = "sk-ant-mock-secret-alpha";
    let secret_resp_1 = "sk-resp-mock-secret-one";
    let secret_resp_2 = "sk-resp-mock-secret-two";
    let secret_disabled = "sk-resp-mock-disabled";
    let secret_oai = "sk-oai-mock-secret-three";

    let source_doc = json!({
        "providers": [
            {
                "id": "mock-claude",
                "name": "mock-claude",
                "key": secret_ant,
                "anthropic": "https://anthropic.example.invalid",
                "baseAPI": "anthropic",
                "models": ["claude-mock-opus"],
                "quotaGroups": [
                    {
                        "name": "DailyBudget",
                        "url": "https://anthropic.example.invalid/key/info",
                        "used": "$info.spend",
                        "limit": "$info.max_budget"
                    }
                ]
            },
            {
                "id": "mock-resp",
                "name": "mock-resp",
                "key": secret_resp_1,
                "keys": [
                    {"key": secret_resp_1},
                    {"key": secret_resp_2},
                    {"key": secret_disabled, "disabled": true}
                ],
                "responses": "https://responses.example.invalid/v1",
                "baseAPI": "responses",
                "models": ["gpt-mock-sol", "gpt-mock-astra"]
            },
            {
                "id": "mock-chat",
                "name": "mock-chat",
                "key": secret_oai,
                "openai": "https://chat.example.invalid/v1/",
                "baseAPI": "openai",
                "models": ["chat-mock-1"]
            }
        ]
    });
    fs::write(
        &providers_path,
        serde_json::to_string_pretty(&source_doc).unwrap(),
    )
    .unwrap();
    // Presence of logins.json should produce a non-sensitive note without leaking contents.
    fs::write(
        legacy_dir.join("logins.json"),
        r#"[{"id":"user@example.invalid","models":["fixture-static"],"auth":{"tokens":{"access_token":"tok-never-print"}}}]"#,
    )
    .unwrap();

    let all_secrets = [
        secret_ant,
        secret_resp_1,
        secret_resp_2,
        secret_disabled,
        secret_oai,
        "tok-never-print",
        "user@example.invalid",
    ];

    // 1. --dry-run previews BOTH providers.json AND logins.json without creating magpie.json and leaks zero secrets.
    let dry_out = run_ok(
        home.path(),
        &[
            "import-magpie",
            "--from",
            providers_path.to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
        &[],
    );
    for s in all_secrets {
        assert!(!dry_out.contains(s), "dry-run leaked secret: {s}");
    }
    let dry_json: Value = serde_json::from_str(&dry_out).unwrap();
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(dry_json["imported"].as_array().unwrap().len(), 4);
    assert_eq!(dry_json["oauth_logins_detected"], true);
    assert_eq!(dry_json["oauth_logins_imported"], json!(["codex-oauth"]));
    let magpie_json_path = home.path().join(".config/magpie-rust/magpie.json");
    assert!(!magpie_json_path.exists());

    // 1b. --no-logins skips logins.json and imports only API-key providers.
    let no_logins_out = run_ok(
        home.path(),
        &[
            "import-magpie",
            "--from",
            providers_path.to_str().unwrap(),
            "--no-logins",
            "--dry-run",
            "--json",
        ],
        &[],
    );
    let no_logins_json: Value = serde_json::from_str(&no_logins_out).unwrap();
    assert_eq!(no_logins_json["imported"].as_array().unwrap().len(), 3);
    assert_eq!(no_logins_json["oauth_logins_detected"], true);
    assert_eq!(
        no_logins_json["oauth_logins_imported"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // 2. Real import writes magpie.json with 0600 permissions and leaks zero secrets.
    let imp_out = run_ok(
        home.path(),
        &["import-magpie", "--from", providers_path.to_str().unwrap()],
        &[],
    );
    for s in all_secrets {
        assert!(!imp_out.contains(s), "import stdout leaked secret: {s}");
    }
    assert!(imp_out.contains("mock-claude"));
    assert!(imp_out.contains("mock-resp"));
    assert!(imp_out.contains("codex-oauth"));
    assert!(imp_out.contains("2 keys"));
    assert!(imp_out.contains("logins.json"));
    assert!(magpie_json_path.is_file());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&magpie_json_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "magpie.json must be mode 0600, got {mode:o}");
    }

    // Verify provider list --json is accurate and redacted.
    let list_out = run_ok(home.path(), &["provider", "list", "--json"], &[]);
    for s in all_secrets {
        assert!(!list_out.contains(s), "provider list leaked secret: {s}");
    }
    let items: Value = serde_json::from_str(&list_out).unwrap();
    let arr = items.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    let codex_oauth = arr.iter().find(|p| p["name"] == "codex-oauth").unwrap();
    assert_eq!(codex_oauth["auth"], "oauth");
    assert_eq!(codex_oauth["protocol"], "openai-responses");
    assert_eq!(
        codex_oauth["base_url"],
        "https://chatgpt.com/backend-api/codex"
    );
    assert_eq!(codex_oauth["api_key_configured"], true);
    let resp = arr.iter().find(|p| p["name"] == "mock-resp").unwrap();
    assert_eq!(resp["protocol"], "openai-responses");
    assert_eq!(resp["base_url"], "https://responses.example.invalid");
    assert_eq!(resp["api_key_count"], 2);
    let claude = arr.iter().find(|p| p["name"] == "mock-claude").unwrap();
    assert_eq!(claude["protocol"], "anthropic");
    assert_eq!(claude["quota_groups"].as_array().unwrap().len(), 1);
    assert_eq!(claude["quota_groups"][0]["name"], "DailyBudget");

    // 3. Re-import without --overwrite skips existing providers.
    let skip_out = run_ok(
        home.path(),
        &[
            "import-magpie",
            "--from",
            providers_path.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    let skip_json: Value = serde_json::from_str(&skip_out).unwrap();
    assert_eq!(skip_json["imported"].as_array().unwrap().len(), 0);
    assert_eq!(skip_json["skipped"].as_array().unwrap().len(), 4);

    // 4. Re-import with --overwrite replaces existing providers cleanly.
    let over_out = run_ok(
        home.path(),
        &[
            "import-magpie",
            "--from",
            providers_path.to_str().unwrap(),
            "--overwrite",
            "--json",
        ],
        &[],
    );
    let over_json: Value = serde_json::from_str(&over_out).unwrap();
    assert_eq!(over_json["overwritten"].as_array().unwrap().len(), 4);
    assert_eq!(over_json["skipped"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn multi_key_failover_429_401_403_and_responses_prefix_routing() {
    let home = tempfile::tempdir().unwrap();

    // Mock Responses upstream: key1 -> 429, key2 -> 401, key3 -> 200 (supports both JSON & SSE + trailing [DONE]).
    let resp_hits = Arc::new(AtomicUsize::new(0));
    let resp_hits_c = Arc::clone(&resp_hits);
    let resp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let resp_url = format!("http://{}/v1", resp_listener.local_addr().unwrap());
    let resp_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&resp_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let path = req.uri().path().to_owned();
                let auth = req
                    .headers()
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                // Provider prefix must ALWAYS be stripped before reaching upstream.
                assert_eq!(body["model"], "gpt-mock-sol");

                match auth.as_str() {
                    "Bearer sk-resp-key-1" => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": {"type": "rate_limit_error", "message": "key 1 limited"}})),
                    )
                        .into_response(),
                    "Bearer sk-resp-key-2" => (
                        StatusCode::UNAUTHORIZED,
                        Json(json!({"error": {"type": "authentication_error", "message": "key 2 expired"}})),
                    )
                        .into_response(),
                    "Bearer sk-resp-key-3" => {
                        if path == "/v1/chat/completions" {
                            return Json(json!({
                                "id": "chatcmpl_1",
                                "object": "chat.completion",
                                "model": "gpt-mock-sol",
                                "choices": [{"index": 0, "message": {"role": "assistant", "content": "pong"}, "finish_reason": "stop"}],
                                "usage": {"prompt_tokens": 5, "completion_tokens": 2, "total_tokens": 7}
                            }))
                            .into_response();
                        }
                        assert_eq!(path, "/v1/responses");
                        if body["stream"] == true {
                            let sse = concat!(
                                "event: response.created\n",
                                "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"status\":\"in_progress\"}}\n\n",
                                "event: response.output_item.added\n",
                                "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                                "event: response.output_text.delta\n",
                                "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"item_id\":\"msg_1\",\"delta\":\"pong\"}\n\n",
                                "event: response.output_item.done\n",
                                "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"pong\"}]}}\n\n",
                                "event: response.completed\n",
                                "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"pong\"}]}],\"usage\":{\"input_tokens\":6,\"output_tokens\":2,\"total_tokens\":8}}}\n\n",
                                "data: [DONE]\n\n"
                            );
                            (
                                [(header::CONTENT_TYPE, "text/event-stream")],
                                sse,
                            )
                                .into_response()
                        } else {
                            Json(json!({
                                "id": "resp_2",
                                "object": "response",
                                "status": "completed",
                                "model": "gpt-mock-sol",
                                "output": [{
                                    "type": "message",
                                    "id": "msg_2",
                                    "role": "assistant",
                                    "content": [{"type": "output_text", "text": "pong"}]
                                }],
                                "usage": {"input_tokens": 7, "output_tokens": 3, "total_tokens": 10}
                            }))
                            .into_response()
                        }
                    }
                    other => panic!("unexpected Authorization header: {other}"),
                }
            }
        });
        axum::serve(resp_listener, app).await.unwrap();
    });

    // Mock Anthropic upstream: key1 -> 403, key2 -> 200.
    let ant_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_url = format!("http://{}", ant_listener.local_addr().unwrap());
    let ant_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| async move {
            assert_eq!(req.uri().path(), "/v1/messages");
            let key = req
                .headers()
                .get("x-api-key")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let body: Value =
                serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap()).unwrap();
            assert_eq!(body["model"], "claude-mock-opus");
            match key.as_str() {
                "sk-ant-key-1" => (
                    StatusCode::FORBIDDEN,
                    Json(json!({"type": "error", "error": {"type": "permission_error", "message": "key 1 forbidden"}})),
                )
                    .into_response(),
                "sk-ant-key-2" => Json(json!({
                    "id": "msg_ant_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-mock-opus",
                    "content": [{"type": "text", "text": "pong"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 9, "output_tokens": 2}
                }))
                .into_response(),
                other => panic!("unexpected x-api-key: {other}"),
            }
        });
        axum::serve(ant_listener, app).await.unwrap();
    });

    // Import both providers via `import-magpie`.
    let providers_path = home.path().join("providers.json");
    fs::write(
        &providers_path,
        serde_json::to_string_pretty(&json!({
            "providers": [
                {
                    "id": "mock-resp",
                    "key": "sk-resp-key-1",
                    "keys": [
                        {"key": "sk-resp-key-2"},
                        {"key": "sk-resp-key-3"}
                    ],
                    "responses": resp_url,
                    "baseAPI": "responses",
                    "models": ["gpt-mock-sol"]
                },
                {
                    "id": "mock-ant",
                    "key": "sk-ant-key-1",
                    "keys": [{"key": "sk-ant-key-2"}],
                    "anthropic": ant_url,
                    "baseAPI": "anthropic",
                    "models": ["claude-mock-opus"]
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &["import-magpie", "--from", providers_path.to_str().unwrap()],
        &[],
    );

    // Bind codex to passthrough to prove `<provider>/<model>` prefix routing overrides passthrough!
    run_ok(home.path(), &["codex", "passthrough", "--no-wire"], &[]);

    let gw = RunningGateway::start(home.path(), &[], &[]).await;
    let client = http_client();

    // 1. Streaming /v1/responses with `<provider>/<model>` prefix fails over 429 -> 401 -> 200 (key 3).
    let r1 = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "mock-resp/gpt-mock-sol",
            "input": "Reply with exactly: pong",
            "stream": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(r1.headers()["x-magpie-provider"], "mock-resp");
    assert_eq!(r1.headers()["x-magpie-model"], "gpt-mock-sol");
    assert_eq!(r1.headers()["x-magpie-key-slot"], "3/3");
    let sse_text = r1.text().await.unwrap();
    assert!(sse_text.contains("response.completed"));
    assert!(sse_text.contains("pong"));

    // 2. Non-streaming /v1/chat/completions with `<provider>/<model>` prefix strips prefix and fails over keys.
    let r2 = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "mock-resp/gpt-mock-sol",
            "messages": [{"role": "user", "content": "Reply with exactly: pong"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let r2_json: Value = r2.json().await.unwrap();
    assert_eq!(r2_json["choices"][0]["message"]["content"], "pong");

    // 3. /v1/messages with `<provider>/<model>` prefix fails over 403 -> 200 (key 2).
    let r3 = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "mock-ant/claude-mock-opus",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "Reply with exactly: pong"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::OK);
    assert_eq!(r3.headers()["x-magpie-provider"], "mock-ant");
    assert_eq!(r3.headers()["x-magpie-model"], "claude-mock-opus");
    assert_eq!(r3.headers()["x-magpie-key-slot"], "2/2");
    let r3_json: Value = r3.json().await.unwrap();
    assert_eq!(r3_json["content"][0]["text"], "pong");

    // 4. Bare model name (unbound claude agent) auto-matches provider's `models` list!
    let r4 = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "claude-mock-opus",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "Reply with exactly: pong"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::OK);
    assert_eq!(r4.headers()["x-magpie-provider"], "mock-ant");

    // 5. /api/status must record failovers and never leak any raw API key.
    let status_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for secret in [
        "sk-resp-key-1",
        "sk-resp-key-2",
        "sk-resp-key-3",
        "sk-ant-key-1",
        "sk-ant-key-2",
    ] {
        assert!(!status_text.contains(secret), "/api/status leaked {secret}");
    }
    let status_json: Value = serde_json::from_str(&status_text).unwrap();
    assert!(status_json["failover_count"].as_u64().unwrap() >= 5);

    // 6. GET /v1/models lists imported provider/model pairs.
    let models_json: Value = client
        .get(gw.url("/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ids: Vec<&str> = models_json["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(ids.contains(&"mock-resp/gpt-mock-sol"), "{ids:?}");
    assert!(ids.contains(&"mock-ant/claude-mock-opus"), "{ids:?}");

    resp_task.abort();
    ant_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_quota_groups_query_json_and_graceful_degradation() {
    let home = tempfile::tempdir().unwrap();
    let bearer_secret = "sk-quota-bearer-secret-999";
    let xapi_secret = "sk-quota-xapi-secret-888";

    // Mock quota endpoint 1: accepts Authorization: Bearer (LiteLLM /key/info shape).
    let q1_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let q1_addr = q1_listener.local_addr().unwrap();
    let q1_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| async move {
            let auth = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            if auth != format!("Bearer {bearer_secret}") {
                return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
            }
            Json(json!({
                "key": "redacted-by-server",
                "info": {
                    "spend": 107.3115,
                    "max_budget": 300.0
                }
            }))
            .into_response()
        });
        axum::serve(q1_listener, app).await.unwrap();
    });

    // Mock quota endpoint 2: rejects Bearer with 401, accepts x-api-key fallback.
    let q2_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let q2_addr = q2_listener.local_addr().unwrap();
    let q2_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| async move {
            if req.headers().get("x-api-key").and_then(|v| v.to_str().ok()) == Some(xapi_secret) {
                return Json(json!({"usage": {"used": 25.0, "limit": 100.0}})).into_response();
            }
            (StatusCode::UNAUTHORIZED, "need x-api-key").into_response()
        });
        axum::serve(q2_listener, app).await.unwrap();
    });

    // Mock quota endpoint 3: returns 503 to verify graceful degradation.
    let q3_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let q3_addr = q3_listener.local_addr().unwrap();
    let q3_task = tokio::spawn(async move {
        let app = Router::new()
            .fallback(move || async { (StatusCode::SERVICE_UNAVAILABLE, "down").into_response() });
        axum::serve(q3_listener, app).await.unwrap();
    });

    let providers_path = home.path().join("providers.json");
    fs::write(
        &providers_path,
        serde_json::to_string_pretty(&json!({
            "providers": [
                {
                    "id": "prov-bearer",
                    "key": bearer_secret,
                    "anthropic": format!("http://{q1_addr}"),
                    "baseAPI": "anthropic",
                    "models": ["claude-mock"],
                    "quotaGroups": [
                        {
                            "name": "DailyBudget",
                            "url": format!("http://{q1_addr}/key/info"),
                            "used": "$info.spend",
                            "limit": "$info.max_budget"
                        }
                    ]
                },
                {
                    "id": "prov-xapi",
                    "key": xapi_secret,
                    "anthropic": format!("http://{q2_addr}"),
                    "baseAPI": "anthropic",
                    "models": ["claude-mock-2"],
                    "quotaGroups": [
                        {
                            "name": "XApiQuota",
                            "url": format!("http://{q2_addr}/quota"),
                            "used": "$usage.used",
                            "limit": "$usage.limit",
                            "unit": "USD"
                        },
                        {
                            "name": "DegradedQuota",
                            "url": format!("http://{q3_addr}/down"),
                            "used": "$used",
                            "limit": "$limit"
                        }
                    ]
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    run_ok(
        home.path(),
        &["import-magpie", "--from", providers_path.to_str().unwrap()],
        &[],
    );

    // Human output must show Upstream Quotas and never leak keys.
    let human = run_ok(home.path(), &["quota"], &[]);
    assert!(!human.contains(bearer_secret));
    assert!(!human.contains(xapi_secret));
    assert!(human.contains("Upstream Quotas:"), "{human}");
    assert!(human.contains("DailyBudget"), "{human}");
    assert!(human.contains("$107.31"), "{human}");
    assert!(human.contains("$300.00"), "{human}");
    assert!(human.contains("XApiQuota"), "{human}");
    assert!(human.contains("$25.00"), "{human}");
    assert!(human.contains("unavailable (HTTP 503)"), "{human}");

    // JSON output must include structured upstream_quotas and never leak keys.
    let json_text = run_ok(home.path(), &["quota", "--json"], &[]);
    assert!(!json_text.contains(bearer_secret));
    assert!(!json_text.contains(xapi_secret));
    let parsed: Value = serde_json::from_str(&json_text).unwrap();
    let uq = parsed["upstream_quotas"].as_array().unwrap();
    assert_eq!(uq.len(), 3);
    let daily = uq.iter().find(|q| q["group"] == "DailyBudget").unwrap();
    assert_eq!(daily["ok"], true);
    assert_eq!(daily["limit"], 300.0);
    assert_eq!(daily["used_percent"], 35.8);
    let xapi = uq.iter().find(|q| q["group"] == "XApiQuota").unwrap();
    assert_eq!(xapi["ok"], true);
    assert_eq!(xapi["used"], 25.0);
    assert_eq!(xapi["remaining"], 75.0);
    let deg = uq.iter().find(|q| q["group"] == "DegradedQuota").unwrap();
    assert_eq!(deg["ok"], false);
    assert_eq!(deg["error"], "HTTP 503");

    // --offline skips upstream probing completely.
    let offline_json: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json", "--offline"], &[])).unwrap();
    assert!(
        offline_json["upstream_quotas"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    q1_task.abort();
    q2_task.abort();
    q3_task.abort();
}

#[test]
fn complex_claude_and_codex_configs_preserve_fields_proxy_bypass_and_byte_exact_restore() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join(".claude")).unwrap();
    fs::create_dir_all(home.path().join(".codex")).unwrap();

    let claude_path = home.path().join(".claude/settings.json");
    let codex_path = home.path().join(".codex/config.toml");

    let orig_claude = serde_json::to_vec_pretty(&json!({
        "model": "claude-opus-5-5",
        "apiKeyHelper": "/usr/local/bin/mock-key-helper",
        "env": {
            "ANTHROPIC_BASE_URL": "https://upstream.example.invalid",
            "ANTHROPIC_DEFAULT_OPUS_MODEL": "claude-opus-5-5",
            "NO_PROXY": "internal.example.invalid"
        },
        "modelPicker": {
            "options": [
                {"model": "claude-opus-5-5", "label": "Opus"},
                {"model": "claude-haiku-4-5", "label": "Haiku"}
            ]
        },
        "hooks": {"PreToolUse": []},
        "mcpServers": {"demo": {"command": "echo"}}
    }))
    .unwrap();
    let orig_codex = br#"model_context_window = 200000
model = "gpt-mock-astra"
model_provider = "openai"

[mcp_servers.demo]
command = "mcp-demo"

[mcp_servers.demo.env]
HTTP_PROXY = "http://127.0.0.1:7897"
HTTPS_PROXY = "http://127.0.0.1:7897"

[model_providers.magpie]
name = "legacy-magpie"
# existing magpie comment preserved
base_url = "http://127.0.0.1:3425/v1"
wire_api = "responses"
requires_openai_auth = true

[model_providers.custom]
name = "custom"
base_url = "http://127.0.0.1:3425/v1"
wire_api = "responses"

[projects."/tmp/demo-project"]
trust_level = "trusted"
"#
    .to_vec();

    fs::write(&claude_path, &orig_claude).unwrap();
    fs::write(&codex_path, &orig_codex).unwrap();

    let env = [("MAGPIE_RUST_LISTEN", "127.0.0.1:18789")];
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "mock-resp",
            "--protocol",
            "openai-responses",
            "--base-url",
            "https://responses.example.invalid",
            "--api-key",
            "sk-mock-1",
            "--models",
            "gpt-mock-sol",
        ],
        &env,
    );

    // Bind Claude to a non-Claude model: preserves modelPicker options, sets NO_PROXY, suppresses apiKeyHelper.
    run_ok(home.path(), &["claude", "mock-resp/gpt-mock-sol"], &env);
    let wired_claude: Value = serde_json::from_slice(&fs::read(&claude_path).unwrap()).unwrap();
    assert_eq!(
        wired_claude["env"]["ANTHROPIC_BASE_URL"],
        "http://127.0.0.1:18789"
    );
    assert_eq!(
        wired_claude["env"]["ANTHROPIC_MODEL"],
        "mock-resp/gpt-mock-sol"
    );
    let no_proxy = wired_claude["env"]["NO_PROXY"].as_str().unwrap();
    assert!(no_proxy.contains("internal.example.invalid"), "{no_proxy}");
    assert!(no_proxy.contains("127.0.0.1"), "{no_proxy}");
    assert!(no_proxy.contains("localhost"), "{no_proxy}");
    assert!(wired_claude.get("apiKeyHelper").is_none());
    let picker = wired_claude["modelPicker"]["options"].as_array().unwrap();
    assert_eq!(
        picker.len(),
        3,
        "existing modelPicker options must be preserved"
    );
    assert_eq!(picker[0]["model"], "mock-resp/gpt-mock-sol");
    assert_eq!(picker[1]["model"], "claude-opus-5-5");

    // Bind Codex: clean [model_providers.magpie-rust] table coexisting with [model_providers.magpie].
    run_ok(home.path(), &["codex", "mock-resp/gpt-mock-sol"], &env);
    let wired_codex = fs::read_to_string(&codex_path).unwrap();
    assert!(
        wired_codex.contains("[model_providers.magpie-rust]"),
        "expected standard TOML table header:\n{wired_codex}"
    );
    assert!(wired_codex.contains("[model_providers.magpie]"));
    assert!(wired_codex.contains("[model_providers.custom]"));
    assert!(wired_codex.contains("HTTP_PROXY = \"http://127.0.0.1:7897\""));
    let parsed_toml = wired_codex.parse::<toml_edit::DocumentMut>().unwrap();
    assert_eq!(parsed_toml["model_provider"].as_str(), Some("magpie-rust"));
    assert_eq!(
        parsed_toml["model"].as_str(),
        Some("mock-resp/gpt-mock-sol")
    );
    assert_eq!(
        parsed_toml["model_providers"]["magpie-rust"]["wire_api"].as_str(),
        Some("responses")
    );

    // Disconnect all must restore both files byte-for-byte.
    run_ok(home.path(), &["disconnect", "all"], &env);
    assert_eq!(fs::read(&claude_path).unwrap(), orig_claude);
    assert_eq!(fs::read(&codex_path).unwrap(), orig_codex);
}

#[tokio::test]
async fn unknown_provider_prefix_returns_friendly_400_without_falling_through() {
    let home = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let last_model = Arc::new(Mutex::new(String::new()));
    let hits_c = Arc::clone(&hits);
    let last_model_c = Arc::clone(&last_model);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&hits_c);
            let last_model = Arc::clone(&last_model_c);
            async move {
                let bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                hits.fetch_add(1, Ordering::SeqCst);
                *last_model.lock().unwrap() = body["model"].as_str().unwrap_or("").to_owned();
                Json(json!({
                    "id": "chatcmpl-prefix",
                    "object": "chat.completion",
                    "model": body["model"].as_str().unwrap_or("model-x"),
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 4, "completion_tokens": 2, "total_tokens": 6}
                }))
                .into_response()
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "prov-a",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-prefix-ok",
            "--models",
            "model-x",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--upstream", &format!("http://{upstream_addr}")],
        &[],
    )
    .await;
    let client = http_client();

    // Known prefix routes cleanly to prov-a with stripped model.
    let ok_resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({"model": "prov-a/model-x", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(last_model.lock().unwrap().as_str(), "model-x");

    // Unknown prefix (no agent route) returns friendly 400 without hitting upstream.
    let unk1 = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({"model": "no-such-prov/model-z", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(unk1.status(), StatusCode::BAD_REQUEST);
    let unk1_body: Value = unk1.json().await.unwrap();
    assert_eq!(unk1_body["error"]["code"], "unknown_provider");
    assert!(
        unk1_body["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("magpie-rust provider list"),
        "{unk1_body}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Even with opencode bound to a fixed model, an unknown provider prefix must not silently route to prov-a.
    run_ok(
        home.path(),
        &["opencode", "prov-a/model-x", "--no-wire"],
        &[],
    );
    let unk2 = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({"model": "no-such-prov/model-z", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(unk2.status(), StatusCode::BAD_REQUEST);
    let unk2_body: Value = unk2.json().await.unwrap();
    assert_eq!(unk2_body["error"]["code"], "unknown_provider");
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Wildcard bound route (e.g. OpenRouter-style) still allows vendor-namespaced models,
    // while explicit `magpie-rust/<unknown>/<model>` is still rejected.
    run_ok(home.path(), &["opencode", "prov-a/*", "--no-wire"], &[]);
    let wild_ok = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(
            &json!({"model": "vendor-x/model-z", "messages": [{"role": "user", "content": "hi"}]}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(wild_ok.status(), StatusCode::OK);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert_eq!(last_model.lock().unwrap().as_str(), "vendor-x/model-z");

    let explicit_unk = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({"model": "magpie-rust/no-such-prov/model-z", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(explicit_unk.status(), StatusCode::BAD_REQUEST);
    assert_eq!(hits.load(Ordering::SeqCst), 2);

    drop(gw);
    upstream.abort();
}

#[tokio::test]
async fn sse_mid_stream_disconnect_does_not_double_count_quota_on_retry() {
    let home = tempfile::tempdir().unwrap();
    let attempt = Arc::new(AtomicUsize::new(0));
    let attempt_c = Arc::clone(&attempt);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(move |_req: Request| {
            let attempt = Arc::clone(&attempt_c);
            async move {
                let n = attempt.fetch_add(1, Ordering::SeqCst) + 1;
                let stream = async_stream::stream! {
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4\",\"content\":[],\"usage\":{\"input_tokens\":20,\"output_tokens\":0}}}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hel\"}}\n\n"
                    ));
                    if n == 1 {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        yield Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionReset,
                            "simulated mid-stream drop",
                        ));
                        return;
                    }
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"lo world\"}}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":10}}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                    ));
                };
                Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "sse-ant",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-sse-ok",
            "--models",
            "claude-sonnet-4",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--upstream", &format!("http://{upstream_addr}")],
        &[],
    )
    .await;
    let client = http_client();

    // Attempt 1: mid-stream drop.
    let resp1 = client
        .post(gw.url("/v1/messages"))
        .header("x-api-key", "local")
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": "sse-ant/claude-sonnet-4",
            "max_tokens": 16,
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp1.status(), StatusCode::OK);
    let _ = resp1.bytes().await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    let mid_q: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(mid_q["totals"]["requests"], 1, "{mid_q}");
    assert_eq!(mid_q["totals"]["success"], 0, "{mid_q}");
    assert_eq!(mid_q["totals"]["errors"], 1, "{mid_q}");
    assert_eq!(
        mid_q["totals"]["input_tokens"], 0,
        "aborted stream must not bill input tokens: {mid_q}"
    );
    assert_eq!(mid_q["totals"]["output_tokens"], 0, "{mid_q}");

    // Attempt 2: client retries and receives complete stream.
    let resp2 = client
        .post(gw.url("/v1/messages"))
        .header("x-api-key", "local")
        .header("anthropic-version", "2023-06-01")
        .json(&json!({
            "model": "sse-ant/claude-sonnet-4",
            "max_tokens": 16,
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2 = resp2.text().await.unwrap();
    assert!(body2.contains("Hel") && body2.contains("lo world") && body2.contains("message_stop"));
    tokio::time::sleep(Duration::from_millis(150)).await;

    let final_q: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(final_q["totals"]["requests"], 2, "{final_q}");
    assert_eq!(final_q["totals"]["success"], 1, "{final_q}");
    assert_eq!(final_q["totals"]["errors"], 1, "{final_q}");
    assert_eq!(
        final_q["totals"]["input_tokens"], 20,
        "retry must not double-count input tokens: {final_q}"
    );
    assert_eq!(final_q["totals"]["output_tokens"], 10, "{final_q}");

    drop(gw);
    upstream.abort();
}

#[tokio::test]
async fn upstream_quota_rejects_oversized_body_with_readable_error() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| async move {
            match req.uri().path() {
                "/oversized-cl" => {
                    let mut big = String::with_capacity(2 * 1024 * 1024 + 64);
                    big.push_str("{\"pad\":\"");
                    big.extend(std::iter::repeat_n('A', 2 * 1024 * 1024));
                    big.push_str("\",\"info\":{\"spend\":1,\"max_budget\":10}}");
                    (StatusCode::OK, [("content-type", "application/json")], big).into_response()
                }
                "/oversized-chunked" => {
                    let stream = async_stream::stream! {
                        yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{\"pad\":\""));
                        let chunk = axum::body::Bytes::from(vec![b'B'; 256 * 1024]);
                        for _ in 0..8 {
                            yield Ok(chunk.clone());
                        }
                        yield Ok(axum::body::Bytes::from_static(b"\",\"info\":{\"spend\":1,\"max_budget\":10}}"));
                    };
                    Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "application/json")
                        .body(Body::from_stream(stream))
                        .unwrap()
                }
                "/ok" => Json(json!({"info": {"spend": 12.5, "max_budget": 100.0}})).into_response(),
                _ => (StatusCode::NOT_FOUND, "missing").into_response(),
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    let providers_path = home.path().join("providers.json");
    fs::write(
        &providers_path,
        serde_json::to_string_pretty(&json!({
            "providers": [{
                "id": "quota-cap-prov",
                "models": ["quota-fixture"],
                "key": "sk-quota-cap-secret",
                "openai": format!("http://{addr}/v1"),
                "baseAPI": "openai",
                "quotaGroups": [
                    {"name": "OversizedCL", "url": format!("http://{addr}/oversized-cl"), "used": "$info.spend", "limit": "$info.max_budget"},
                    {"name": "OversizedChunked", "url": format!("http://{addr}/oversized-chunked"), "used": "$info.spend", "limit": "$info.max_budget"},
                    {"name": "Healthy", "url": format!("http://{addr}/ok"), "used": "$info.spend", "limit": "$info.max_budget"}
                ]
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    run_ok(
        home.path(),
        &["import-magpie", "--from", providers_path.to_str().unwrap()],
        &[],
    );

    let home_path = home.path().to_path_buf();
    let out = tokio::task::spawn_blocking(move || run_ok(&home_path, &["quota", "--json"], &[]))
        .await
        .unwrap();
    let parsed: Value = serde_json::from_str(&out).unwrap();
    let uq = parsed["upstream_quotas"].as_array().unwrap();
    assert_eq!(uq.len(), 3);
    for name in ["OversizedCL", "OversizedChunked"] {
        let item = uq.iter().find(|q| q["group"] == name).unwrap();
        assert_eq!(item["ok"], false, "{item}");
        assert!(
            item["error"].as_str().unwrap_or("").contains("too large"),
            "{item}"
        );
    }
    let ok_item = uq.iter().find(|q| q["group"] == "Healthy").unwrap();
    assert_eq!(ok_item["ok"], true, "{ok_item}");
    assert_eq!(ok_item["used"], 12.5);
    assert_eq!(ok_item["limit"], 100.0);

    server.abort();
}

#[tokio::test]
async fn openai_chat_sse_clean_eof_without_finish_reason_or_done_counts_as_error_with_zero_tokens()
{
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let attempt = Arc::new(AtomicUsize::new(0));
    let attempt_c = Arc::clone(&attempt);

    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(move |_req: Request| {
            let attempt = Arc::clone(&attempt_c);
            async move {
                let n = attempt.fetch_add(1, Ordering::SeqCst) + 1;
                let stream = async_stream::stream! {
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"created\":1700000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n"
                    ));
                    if n == 1 {
                        // Clean EOF right after first delta chunk: no finish_reason, no [DONE].
                        return;
                    }
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"created\":1700000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"created\":1700000000,\"model\":\"gpt-4o\",\"choices\":[],\"usage\":{\"prompt_tokens\":14,\"completion_tokens\":6,\"total_tokens\":20}}\n\n"
                    ));
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"data: [DONE]\n\n"));
                };
                Response::builder()
                    .status(StatusCode::OK)
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(stream))
                    .unwrap()
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "sse-oai",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key",
            "sk-oai-sse",
            "--models",
            "gpt-4o",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--upstream", &format!("http://{upstream_addr}")],
        &[],
    )
    .await;
    let client = http_client();

    // Attempt 1: clean EOF right after first chunk (no finish_reason, no [DONE]).
    let resp1 = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({
            "model": "sse-oai/gpt-4o",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp1.status(), StatusCode::OK);
    let _ = resp1.bytes().await;
    tokio::time::sleep(Duration::from_millis(150)).await;

    let mid_q: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(mid_q["totals"]["requests"], 1, "{mid_q}");
    assert_eq!(mid_q["totals"]["success"], 0, "{mid_q}");
    assert_eq!(mid_q["totals"]["errors"], 1, "{mid_q}");
    assert_eq!(
        mid_q["totals"]["input_tokens"], 0,
        "truncated OpenAI chat SSE must not bill estimated input tokens: {mid_q}"
    );
    assert_eq!(
        mid_q["totals"]["output_tokens"], 0,
        "truncated OpenAI chat SSE must not bill estimated output tokens: {mid_q}"
    );

    // Attempt 2: complete stream with finish_reason + usage + [DONE].
    let resp2 = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({
            "model": "sse-oai/gpt-4o",
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2 = resp2.text().await.unwrap();
    assert!(body2.contains("Hel") && body2.contains("lo") && body2.contains("[DONE]"));
    tokio::time::sleep(Duration::from_millis(150)).await;

    let final_q: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(final_q["totals"]["requests"], 2, "{final_q}");
    assert_eq!(final_q["totals"]["success"], 1, "{final_q}");
    assert_eq!(final_q["totals"]["errors"], 1, "{final_q}");
    assert_eq!(final_q["totals"]["input_tokens"], 14, "{final_q}");
    assert_eq!(final_q["totals"]["output_tokens"], 6, "{final_q}");

    drop(gw);
    upstream.abort();
}

#[tokio::test]
async fn capabilities_survive_import_and_follow_provider_edits() {
    let temp = tempfile::tempdir().unwrap();
    let h = temp.path();
    let path = h.join("providers.json");
    fs::write(&path, json!({"providers":[
        {"id":"demo","key":"test","baseURL":"http://127.0.0.1:1","models":[
            "a",{"id":"org/b","context_window":4096,"max_output_tokens":8000,
            "modalities":{"input":["text","image"]},"reasoning":true,"reasoning_levels":["low","high"],
            "debug":"DO_NOT_PUBLISH"},"c"],"contexts":{"*":8192,"a":16384,"not-listed":1024}},
        {"id":"other","key":"test","baseURL":"http://127.0.0.1:1","models":["a"]},
        {"id":"disabled","off":true,"key":"test","baseURL":"http://127.0.0.1:1","models":["a"]}
    ]}).to_string()).unwrap();
    run_ok(
        h,
        &[
            "import-magpie",
            "--from",
            path.to_str().unwrap(),
            "--no-logins",
        ],
        &[],
    );
    let gw = RunningGateway::start(h, &[], &[]).await;
    let client = http_client();
    async fn models(gw: &RunningGateway, client: &reqwest::Client, fmt: &str) -> Value {
        client
            .get(gw.url(&format!("/v1/models?format={fmt}")))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    fn row<'a>(body: &'a Value, id: &str) -> &'a Value {
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap()
    }
    for fmt in ["openai", "anthropic"] {
        let body = models(&gw, &client, fmt).await;
        assert_eq!(body["data"].as_array().unwrap().len(), 4, "{body}");
        assert!(!body.to_string().contains("DO_NOT_PUBLISH"));
        assert_eq!(row(&body, "demo/a")["context_window"], 16384);
        assert_eq!(row(&body, "demo/c")["context_length"], 8192);
        let vision = row(&body, "demo/org/b");
        assert_eq!(vision["max_input_tokens"], 4096);
        assert_eq!(vision["max_output_tokens"], 4096);
        assert_eq!(vision["modalities"]["input"], json!(["text", "image"]));
        assert_eq!(vision["reasoning_levels"], json!(["low", "high"]));
        assert!(row(&body, "other/a").get("context_window").is_none());
    }
    let cmd = [
        "provider",
        "update",
        "demo",
        "--model-catalog",
        path.to_str().unwrap(),
    ];
    for data in [
        json!([]),
        json!([{"id":"a","context_window":3},{"id":"a","context_window":8}]),
        json!([{"id":"other","context_window":7}]),
    ] {
        fs::write(&path, json!({"data":data}).to_string()).unwrap();
        assert!(!run_bin(h, &cmd, &[]).status.success());
    }
    fs::write(&path,json!({"data":[{"id":"a","context_length":65536,"max_output_tokens":2048,"secret":"DO_NOT_PUBLISH"}]}).to_string()).unwrap();
    run_ok(h, &cmd, &[]);
    let body = models(&gw, &client, "openai").await;
    assert_eq!(row(&body, "demo/a")["context_window"], 65536);
    assert_eq!(row(&body, "demo/c")["context_window"], 8192);
    assert!(!body.to_string().contains("DO_NOT_PUBLISH"));
    for list in ["a", "a,c"] {
        run_ok(h, &["provider", "update", "demo", "--models", list], &[]);
    }
    let body = models(&gw, &client, "openai").await;
    assert!(row(&body, "demo/c").get("context_window").is_none());
    assert_eq!(row(&body, "demo/a")["max_output_tokens"], 2048);
    run_ok(
        h,
        &["provider", "update", "demo", "--clear-model-catalog"],
        &[],
    );
    assert!(
        row(&models(&gw, &client, "openai").await, "demo/a")
            .get("context_window")
            .is_none()
    );
}

#[tokio::test]
async fn picker_rules_are_scoped_and_reversible_without_widening_empty_lists() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let providers = h.join("providers.json");
    let settings = h.join("settings.json");
    let registry = h.join(".config/magpie-rust/magpie.json");
    fs::write(
        &providers,
        json!({"providers":[
            {"id":"first","key":"fixture-a","family":"local","anthropic":"http://127.0.0.1:1","models":["a","b","c","excluded"]},
            {"id":"second","key":"fixture-b","responses":"http://127.0.0.1:1","models":["d","e"]}
        ]})
        .to_string(),
    )
    .unwrap();
    let original=json!({"visible":{"claude":["LOCAL"],"codex":[],"gemini":null},
        "pickedModels":{"eta":["second/e"]},"hiddenModels":{"*":["first/excluded"],"claude":["first/b"],"eta":["second/e"]},
        "orderedModels":{"claude":["first/c"],"pi-desktop-app":["second/e","first/a"]},
        "unknown":"TEST_PRIVATE"}).to_string();
    fs::write(&settings, &original).unwrap();
    let args = [
        "import-magpie",
        "--from",
        providers.to_str().unwrap(),
        "--json",
    ];
    let preview = run_ok(h, &[&args[..], &["--dry-run"]].concat(), &[]);
    assert!(!registry.exists());
    let first = run_ok(h, &args, &[]);
    let changes =
        |s: &str| serde_json::from_str::<Value>(s).unwrap()["model_picker_changes"].clone();
    assert_eq!(changes(&first), changes(&preview));
    assert_eq!(changes(&first).as_array().unwrap().len(), 6);
    let saved = fs::read(&registry).unwrap();
    assert!(!String::from_utf8_lossy(&saved).contains("TEST_PRIVATE"));
    assert_eq!(changes(&run_ok(h, &args, &[])), json!([]));
    assert_eq!(fs::read(&registry).unwrap(), saved);
    let gw = RunningGateway::start(h, &[], &[]).await;
    let client = http_client();
    let list = async |route: &str, agent: &str| {
        let body: Value = client
            .get(gw.url(route))
            .header("x-magpie-agent", agent)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        list("/v1/models?format=anthropic", "").await,
        ["first/c", "first/a"]
    );
    assert_eq!(
        list("/agent/claude/v1/models?limit=1", "").await,
        ["first/c"]
    );
    assert!(list("/v1/models", "codex").await.is_empty());
    assert!(list("/v1/models", "gemini").await.is_empty());
    assert_eq!(list("/agent/claude/v1/models", "eta").await, ["second/e"]);
    assert_eq!(
        list("/v1/models", "pi-desktop-app").await,
        ["second/e", "second/d", "first/a", "first/b", "first/c"]
    );
    assert_eq!(list("/v1/models", "").await.len(), 5);
    assert_eq!(fs::read_to_string(&settings).unwrap(), original);
    fs::write(&settings, r#"{"visible":{"claude":["second"]}}"#).unwrap();
    assert!(run_ok(h, &args, &[]).contains("Kept an existing"));
    assert_eq!(fs::read(&registry).unwrap(), saved);
    run_ok(h, &[&args[..], &["--overwrite"]].concat(), &[]);
    assert_eq!(list("/v1/models", "claude").await, ["second/d", "second/e"]);
    let before = fs::read(&registry).unwrap();
    fs::write(&settings, r#"{"visible":{"claude":"TEST_PRIVATE"}}"#).unwrap();
    let failed = run_bin(h, &args, &[]);
    assert!(!failed.status.success());
    assert!(!String::from_utf8_lossy(&failed.stderr).contains("TEST_PRIVATE"));
    run_ok(h, &[&args[..], &["--no-visibility"]].concat(), &[]);
    assert_eq!(fs::read(&registry).unwrap(), before);
}

#[tokio::test]
async fn scoped_import_checks_each_account_and_fails_closed_before_dispatch() {
    use sha2::{Digest, Sha256};
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let source = h.join("providers.json");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let log = hits.clone();
    let mock = tokio::spawn(async move {
        let app=Router::new().fallback(move |req:Request| {
            let log=log.clone();
            async move {
                let key=req.headers()["authorization"].to_str().unwrap().to_owned();
                let body:Value=serde_json::from_slice(&to_bytes(req.into_body(), 65536).await.unwrap()).unwrap();
                log.lock().unwrap().push((key,body["model"].clone()));
                Json(json!({"id":"fixture","object":"chat.completion","model":body["model"],
                    "choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}]}))
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    let mut rows = vec![];
    let mut expected = vec![];
    for (id, count) in [
        ("office", 10),
        ("office2", 10),
        ("lab", 59),
        ("personal", 9),
    ] {
        let key = format!("synthetic-{id}");
        let account = format!("{:x}", Sha256::digest(key.as_bytes()))[..10].to_owned();
        let models: Vec<_> = (0..count).map(|n| format!("demo-{n}")).collect();
        let mut catalog = models.clone();
        catalog.push("excluded".to_string());
        rows.push(
            json!({"id":id,"key":key,"keys":[{"key":"unused-fixture","off":true}],
            "models":catalog,"accountModels":{(account):models},"openai":url}),
        );
        for m in models {
            expected.push((format!("{id}/{m}"), format!("Bearer {key}"), m));
        }
    }
    fs::write(&source, json!(rows).to_string()).unwrap();
    let args = [
        "import-magpie",
        "--from",
        source.to_str().unwrap(),
        "--json",
    ];
    let dry = run_ok(h, &[&args[..], &["--dry-run"]].concat(), &[]);
    assert!(!dry.contains("synthetic-"));
    let file = h.join(".config/magpie-rust/magpie.json");
    assert!(!file.exists());
    run_ok(h, &args, &[]);
    let before = fs::read(&file).unwrap();
    rows.reverse();
    fs::write(&source, json!(rows).to_string()).unwrap();
    run_ok(h, &args, &[]);
    assert_eq!(before, fs::read(&file).unwrap());
    let gw = RunningGateway::start(h, &[], &[]).await;
    let client = http_client();
    let send = |m: String| {
        client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({"model":m,"messages":[{"role":"user","content":"fixture"}]}))
            .send()
    };
    assert_eq!(expected.len(), 88);
    for (model, auth, id) in expected {
        assert!(send(model).await.unwrap().status().is_success());
        assert_eq!(hits.lock().unwrap().last(), Some(&(auth, json!(id))));
    }
    assert!(
        !run_bin(
            h,
            &[
                "provider",
                "update",
                "personal",
                "--models",
                "demo-0,excluded"
            ],
            &[]
        )
        .status
        .success()
    );
    for bad in [
        "demo-1",
        "office/excluded",
        "personal/demo-9",
        "magpie-rust/personal/excluded",
        "excluded",
    ] {
        assert!(
            !send(bad.into()).await.unwrap().status().is_success(),
            "{bad}"
        );
    }
    assert_eq!(hits.lock().unwrap().len(), 88);
    mock.abort();
}

fn run_blocked(home: &Path, args: &[&str]) -> String {
    let out = run_bin(home, args, &[]);
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(error.contains("All requested entries were blocked"));
    assert!(error.contains("Nothing was written"));
    assert!(!error.contains("private") && !error.contains("account-"));
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn dynamic_login_alone_fails_but_does_not_prevent_a_partial_api_import() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("providers.json");
    let registry = home.join(".config/magpie-rust/magpie.json");
    let login = json!({"agent":"codex","auth":{"tokens":{
        "access_token":"synthetic-private","account_id":"account-fixture"}}});
    fs::write(home.join("logins.json"), json!([login]).to_string()).unwrap();
    let cmd = ["import-magpie", "--from", source.to_str().unwrap()];
    let apply = [&cmd[..], &["--json"]].concat();
    let strict = [&apply[..], &["--reject-partial"]].concat();
    let dry = [&strict[..], &["--dry-run"]].concat();
    let preview: Value = serde_json::from_str(&run_ok(home, &dry, &[])).unwrap();
    assert_eq!(preview["oauth_logins_found"], 1);
    assert_eq!(preview["oauth_logins_eligible"], 0);
    assert_eq!(preview["partial"], true);
    assert!(!run_bin(home, &strict, &[]).status.success());
    let report: Value = serde_json::from_str(&run_blocked(home, &apply)).unwrap();
    assert_eq!(report["warnings"], preview["warnings"]);
    assert_eq!(report["imported"], json!([]));
    assert!(run_blocked(home, &cmd).contains("missing static models"));
    assert!(!registry.exists());

    fs::write(&source, "[]").unwrap();
    run_ok(home, &[&apply[..], &["--no-logins"]].concat(), &[]);
    assert!(!registry.exists());
    let api = json!({"id":"office","openai":"http://127.0.0.1:9",
        "key":"synthetic-private","models":["one"]});
    fs::write(&source, json!([api]).to_string()).unwrap();
    assert!(!run_bin(home, &strict, &[]).status.success());
    assert!(!registry.exists());
    let report: Value = serde_json::from_str(&run_ok(home, &apply, &[])).unwrap();
    assert_eq!(report["partial"], true);
    assert_eq!(report["imported"], json!(["office"]));
    let bytes = fs::read(&registry).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["providers"].as_object().unwrap().len(), 1);
    assert_eq!(saved["providers"]["office"]["models"], api["models"]);
    run_ok(home, &apply, &[]);
    assert_eq!(fs::read(&registry).unwrap(), bytes);
}

#[test]
fn incompatible_import_is_redacted_and_global_blocks_are_atomic() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let source = h.join("providers.json");
    let args = [
        "import-magpie",
        "--from",
        source.to_str().unwrap(),
        "--json",
    ];
    let route = json!({"id":"p","openai":"http://127.0.0.1:1","key":"synthetic-private","models":["a","b"]});
    fs::write(&source, json!([route]).to_string()).unwrap();
    run_ok(h, &args, &[]);
    let file = h.join(".config/magpie-rust/magpie.json");
    let before = fs::read(&file).unwrap();
    for patch in [
        json!({"noModels":true}),
        json!({"keys":[{"key":"other-fixture","models":["a"]}]}),
        json!({"key":"env:NEVER_READ_THIS_FIXTURE"}),
        json!({"modelsURL":"http://127.0.0.1:1/private"}),
        json!({"keys":[{"key":"synthetic-private","off":true}]}),
        json!({"models":[]}),
        json!({"accountModels":{"private-user":["a"]}}),
        json!({"key":"another-private"}),
        json!({"models":["a","b","more"]}),
        json!({"off":true}),
        json!({"agentAccounts":{"x":"private-user"}}),
    ] {
        let mut copy = route.clone();
        copy.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        fs::write(&source, json!([copy]).to_string()).unwrap();
        for mode in [vec!["--overwrite", "--dry-run"], vec!["--overwrite"]] {
            let command = [&args[..], &mode].concat();
            let out = if mode.contains(&"--dry-run") {
                run_ok(h, &command, &[])
            } else {
                run_blocked(h, &command)
            };
            assert!(!out.contains("private"));
            assert!(out.contains("blocked"));
            assert_eq!(fs::read(&file).unwrap(), before);
        }
    }
    // The editable catalog may narrow a scope. Re-import cannot restore
    // a deliberately removed choice, including with --overwrite.
    run_ok(h, &["provider", "update", "p", "--models", "a"], &[]);
    let narrowed = fs::read(&file).unwrap();
    fs::write(&source, json!([route]).to_string()).unwrap();
    assert!(run_blocked(h, &[&args[..], &["--overwrite"]].concat()).contains("blocked"));
    assert_eq!(fs::read(&file).unwrap(), narrowed);
    // Restore the entire synthetic snapshot, including account ceilings.
    fs::write(&file, &before).unwrap();
    run_ok(h, &args, &[]);
    assert_eq!(fs::read(&file).unwrap(), before);
    fs::write(&source, json!([route, route]).to_string()).unwrap();
    assert!(!run_bin(h, &args, &[]).status.success());
    fs::write(&source, "[]").unwrap();
    fs::write(
        h.join("settings.json"),
        r#"{"disabledModels":["*private*"]}"#,
    )
    .unwrap();
    let out = run_bin(h, &[&args[..], &["--no-visibility"]].concat(), &[]);
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("private"));
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn login_order_never_assigns_a_different_owner_or_a_default_catalog() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let path = h.join("providers.json");
    let logins = h.join("logins.json");
    fs::write(&path, "[]").unwrap();
    let cmd = [
        "import-magpie",
        "--from",
        path.to_str().unwrap(),
        "--json",
        "--overwrite",
    ];
    let registry = h.join(".config/magpie-rust/magpie.json");
    let fixture = |id: &str| {
        json!({"agent":"codex","on":true,"models":["private-one","private-two"],
        "auth":{"tokens":{"account_id":id,"access_token":format!("synthetic-{id}")}}})
    };
    let a = fixture("account-a");
    let b = fixture("account-b");
    let mut dynamic = a.clone();
    dynamic.as_object_mut().unwrap().remove("models");
    let mut off = a.clone();
    off["on"] = json!(false);
    for data in [json!([dynamic]), json!([off]), json!([a, b]), json!([b, a])] {
        fs::write(&logins, data.to_string()).unwrap();
        let out = run_blocked(h, &cmd);
        assert!(
            out.contains("blocked") && !out.contains("account-a") && !out.contains("account-b")
        );
        assert!(!registry.exists());
    }
    fs::write(&logins, json!([a]).to_string()).unwrap();
    run_ok(h, &cmd, &[]);
    let bytes = fs::read(&registry).unwrap();
    let doc: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(doc["providers"]["codex-oauth"]["models"], a["models"]);
    fs::write(&logins, json!([b]).to_string()).unwrap();
    assert!(run_blocked(h, &cmd).contains("blocked"));
    assert_eq!(fs::read(&registry).unwrap(), bytes);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn imported_probe_and_restarted_gateway_share_the_same_account_ceiling() {
    use sha2::{Digest, Sha256};
    let root = tempfile::tempdir().unwrap();
    let h = root.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(Mutex::new(Vec::new()));
    let recorded = hits.clone();
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let recorded = recorded.clone();
            async move {
                let slot = match req.headers()["authorization"].to_str().unwrap() {
                    "Bearer fixture-first" => 1,
                    "Bearer fixture-second" => 2,
                    _ => 0,
                };
                let bytes = to_bytes(req.into_body(), 65536).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                recorded.lock().unwrap().push((slot, body["model"].clone()));
                Json(
                    json!({"id":"fixture","status":"completed","model":body["model"],
                    "output":[{"type":"message","role":"assistant","status":"completed",
                      "content":[{"type":"output_text","text":"OK"}]}],
                    "usage":{"input_tokens":2,"output_tokens":1}}),
                )
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    let key_id = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()))[..10].to_string();
    let source = h.join("providers.json");
    let fixture = json!([{
        "id": "office", "responses": endpoint, "key": "fixture-first",
        "keys": [{"key":"fixture-second"}], "models":["demo-0","excluded"],
        "accountModels": {
            (key_id("fixture-first")): ["demo-0"],
            (key_id("fixture-second")): ["demo-0"]
        }
    }]);
    fs::write(&source, fixture.to_string()).unwrap();
    run_ok(
        h,
        &["import-magpie", "--from", source.to_str().unwrap()],
        &[],
    );
    run_ok(h, &["provider", "alias", "add", "work", "office"], &[]);
    let dir = h.join(".config/magpie-rust");
    let path = dir.join("magpie.json");
    let ledger = dir.join("usage.jsonl");
    let mut reg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(reg["providers"]["office"]["models"], json!(["demo-0"]));
    reg["providers"]["office"]["models"] = json!(["demo-0", "excluded"]);
    fs::write(&path, reg.to_string()).unwrap();
    let probe = |name, model, slot| {
        run_bin(
            h,
            &[
                "provider",
                "test",
                name,
                "--model",
                model,
                "--key-slot",
                slot,
            ],
            &[],
        )
    };
    let usage = || fs::read(&ledger).unwrap_or_default();
    // A scope rejection takes precedence over parsing an indirect credential.
    // Swapping a slot invalidates even a previously authorized model.
    let mut changed = reg.clone();
    changed["providers"]["office"]["api_key"] = json!("env:UNSET_FIXTURE_SCOPE");
    fs::write(&path, changed.to_string()).unwrap();
    let denied = probe("office", "demo-0", "1");
    assert!(!denied.status.success());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("permitted for this account"));
    assert!(usage().is_empty() && hits.lock().unwrap().is_empty());
    fs::write(&path, reg.to_string()).unwrap();
    let client = http_client();
    for slot in ["1", "2"] {
        let before = usage();
        let count = hits.lock().unwrap().len();
        for (route, model) in [
            ("office", "excluded"),
            ("work", "excluded"),
            ("work", "demo-0"),
        ] {
            let out = probe(route, model, slot);
            assert!(!out.status.success());
            assert!(!String::from_utf8_lossy(&out.stderr).contains("fixture-"));
        }
        assert_eq!(usage(), before);
        let gw = RunningGateway::start(h, &[], &[]).await;
        for model in ["office/excluded", "work/excluded", "excluded"] {
            let out = client
                .post(gw.url("/v1/responses"))
                .json(&json!({"model":model,"input":"fixture"}))
                .send()
                .await
                .unwrap();
            assert!(out.status().is_client_error(), "{model}");
        }
        assert_eq!(hits.lock().unwrap().len(), count);
        assert_eq!(usage(), before);
        gw.stop().await;
        let ok = probe("office", "demo-0", slot);
        assert!(
            ok.status.success(),
            "{}",
            String::from_utf8_lossy(&ok.stderr)
        );
        assert_eq!(hits.lock().unwrap().len(), count + 1);
        assert_eq!(
            hits.lock().unwrap().last(),
            Some(&(slot.parse::<usize>().unwrap(), json!("demo-0")))
        );
        assert_eq!(
            usage()
                .split(|c| *c == b'\n')
                .filter(|line| !line.is_empty())
                .count(),
            count + 1
        );
    }
    let gw = RunningGateway::start(h, &[], &[]).await;
    let response = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model":"work/demo-0","input":"fixture"}))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    response.bytes().await.unwrap();
    assert_eq!(hits.lock().unwrap().len(), 3);
    // Check both sides of the handoff with the same permitted key slot.
    let busy = probe("office", "demo-0", "2");
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("exclusive profile access"));
    assert_eq!(hits.lock().unwrap().len(), 3);
    gw.stop().await;
    // Old saved providers have no import metadata. Their explicit list remains mandatory.
    reg.as_object_mut().unwrap().remove("imported_scopes");
    reg["providers"]["office"]["models"] = json!(["demo-0"]);
    fs::write(&path, reg.to_string()).unwrap();
    let prior = usage();
    assert!(!probe("office", "excluded", "2").status.success());
    assert_eq!(usage(), prior);
    let allowed = probe("office", "demo-0", "2");
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    assert_eq!(hits.lock().unwrap().len(), 4);
    assert_eq!(hits.lock().unwrap().last(), Some(&(2, json!("demo-0"))));
    server.abort();
}

#[test]
fn reject_partial_keeps_existing_subscription_and_picker_untouched() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("providers.json");
    let logins = home.join("logins.json");
    let registry = home.join(".config/magpie-rust/magpie.json");
    let route = json!({"id":"primary","baseAPI":"responses","responses":"http://127.0.0.1:9",
        "keys":[{"key":"synthetic-key-a"},{"key":"synthetic-key-b"}],"models":["one"]});
    let second = json!({"id":"second","openai":"http://127.0.0.1:9","key":"synthetic-key-c","models":["two"]});
    fs::write(&source, json!([route]).to_string()).unwrap();
    let mut login = json!({"agent":"codex","models":["explicit-one","explicit-two"],
        "auth":{"tokens":{"access_token":"synthetic-private","account_id":"fixture-account"}}});
    fs::write(&logins, json!([login]).to_string()).unwrap();
    let args = [
        "import-magpie",
        "--from",
        source.to_str().unwrap(),
        "--reject-partial",
        "--json",
    ];
    let result = run_ok(home, &args, &[]);
    let report: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(report["partial"], false);
    let before = fs::read(&registry).unwrap();
    login.as_object_mut().unwrap().remove("models");
    fs::write(&logins, json!([login]).to_string()).unwrap();
    fs::write(&source, json!([route, second]).to_string()).unwrap();
    fs::write(
        home.join("settings.json"),
        r#"{"visible":{"claude":["second"]}}"#,
    )
    .unwrap();
    let dry = [&args[..], &["--dry-run"]].concat();
    let preview = run_ok(home, &dry, &[]);
    for marker in ["synthetic-private", "fixture-account", "synthetic-key"] {
        assert!(!preview.contains(marker));
    }
    let report: Value = serde_json::from_str(&preview).unwrap();
    assert_eq!(report["partial"], true);
    assert_eq!(report["matching_existing_routes"], 1);
    assert_eq!(report["oauth_logins_found"], 1);
    assert_eq!(report["oauth_logins_eligible"], 0);
    assert_eq!(report["dynamic_login_existing_model_count"], 2);
    let result = run_bin(home, &[&args[..], &["--overwrite"]].concat(), &[]);
    assert!(!result.status.success());
    assert_eq!(fs::read(&registry).unwrap(), before);
    login["auth"]["tokens"]["account_id"] = json!("different-account");
    fs::write(&logins, json!([login]).to_string()).unwrap();
    let preview: Value = serde_json::from_str(&run_ok(home, &dry, &[])).unwrap();
    assert!(preview["dynamic_login_existing_model_count"].is_null());
    assert_eq!(fs::read(&registry).unwrap(), before);
}
