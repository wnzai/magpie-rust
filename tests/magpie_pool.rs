//! Integration tests for Magpie-Rust multi-provider pools, routing groups,
//! 429/503 cross-protocol failover, agent shortcuts, scene profiles, lossless
//! re-wiring, and persisted usage/quota ledger.

#[cfg(unix)]
#[path = "magpie_pool/online_provider_test.rs"]
mod online_provider_test;

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router, body::to_bytes, extract::Request, http::StatusCode, response::IntoResponse,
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

fn run_bin(bin: &str, home: &Path, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = StdCommand::new(bin);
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
    let out = run_bin(magpie_bin(), home, args, envs);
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

#[tokio::test]
async fn messages_to_responses_effort_follows_each_targets_catalog() {
    let home = tempfile::tempdir().unwrap();
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", upstream.local_addr().unwrap());
    let attempts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = attempts.clone();
    let upstream_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let seen = seen.clone();
            async move {
                let path = req.uri().path().to_owned();
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                let effort = if path.ends_with("/messages") {
                    body["output_config"]["effort"].as_str()
                } else {
                    body["reasoning"]["effort"].as_str()
                };
                let model = body["model"].as_str().unwrap();
                let stream = body["stream"].as_bool().unwrap_or(false);
                seen.lock().unwrap().push((
                    path.clone(),
                    model.to_owned(),
                    effort.map(str::to_owned),
                    stream,
                ));
                if path.starts_with("/primary/") || path.starts_with("/limited/") {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error":{"type":"rate_limit_error","message":"synthetic quota"}})),
                    )
                        .into_response();
                }
                let response = json!({
                    "id":"resp_synthetic","object":"response","status":"completed","model":model,
                    "output":[{"type":"message","id":"msg_synthetic","role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":"OrcaQA","annotations":[]}]}],
                    "usage":{"input_tokens":3,"output_tokens":1,"total_tokens":4}
                });
                if stream {
                    let events = [
                        json!({"type":"response.created","response":{"id":"resp_synthetic","model":model}}),
                        json!({"type":"response.output_item.added","output_index":0,
                            "item":{"type":"message","id":"msg_synthetic","role":"assistant","content":[]}}),
                        json!({"type":"response.output_text.delta","output_index":0,"delta":"OrcaQA"}),
                        json!({"type":"response.output_item.done","output_index":0,"item":response["output"][0]}),
                        json!({"type":"response.completed","response":response}),
                    ];
                    let sse: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
                    ([("content-type", "text/event-stream")], sse).into_response()
                } else {
                    Json(response).into_response()
                }
            }
        });
        axum::serve(upstream, app).await.unwrap();
    });
    for (provider, protocol, models) in [
        ("primary", "anthropic", "original"),
        ("limited", "openai-responses", "shared"),
        ("narrow", "openai-responses", "shared"),
        ("unlisted", "openai-responses", "shared"),
        ("last", "openai-responses", "shared,other"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                provider,
                "--protocol",
                protocol,
                "--base-url",
                &format!("{base}/{provider}"),
                "--models",
                models,
            ],
            &[],
        );
    }
    for (provider, rows) in [
        (
            "limited",
            json!([{"id":"shared","efforts":["low","medium","high","xhigh","max"]}]),
        ),
        (
            "narrow",
            json!([{"id":"shared","reasoning_levels":["low","medium","high"]}]),
        ),
        (
            "last",
            json!([
                {"id":"shared","supported_reasoning_levels":[{"effort":"xhigh"},{"effort":"max"}]},
                {"id":"other","reasoning":false}
            ]),
        ),
    ] {
        let catalog = home.path().join("catalog.json");
        fs::write(&catalog, json!({"data":rows}).to_string()).unwrap();
        run_ok(
            home.path(),
            &[
                "provider",
                "update",
                provider,
                "--model-catalog",
                catalog.to_str().unwrap(),
            ],
            &[],
        );
    }
    for (group, members) in [
        (
            "chain",
            "primary/original,limited/shared,narrow/shared,unlisted/shared,last/shared",
        ),
        ("blocked", "primary/original,narrow/shared"),
    ] {
        run_ok(
            home.path(),
            &["group", "add", group, "--models", members],
            &[],
        );
    }

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let send = |model: &str, effort: Option<&str>, adaptive: bool, stream: bool| {
        let mut body = json!({
            "model":model,"max_tokens":32768,"stream":stream,
            "messages":[{"role":"user","content":"OrcaQA"}]
        });
        if let Some(effort) = effort {
            body["output_config"] = json!({"effort":effort});
        }
        if adaptive {
            body["thinking"] = json!({"type":"adaptive"});
        }
        client.post(gw.url("/v1/messages")).json(&body).send()
    };
    let take_attempts = || std::mem::take(&mut *attempts.lock().unwrap());
    let hit = |path: &str, model: &str, effort: Option<&str>, stream| {
        (
            path.to_owned(),
            model.to_owned(),
            effort.map(str::to_owned),
            stream,
        )
    };

    let direct = send("last/shared", Some("max"), false, false)
        .await
        .unwrap();
    assert_eq!(direct.status(), StatusCode::OK);
    assert_eq!(direct.json::<Value>().await.unwrap()["type"], "message");
    assert_eq!(
        take_attempts(),
        [hit("/last/v1/responses", "shared", Some("max"), false)]
    );

    let no_effort = send("last/other", None, false, false).await.unwrap();
    assert_eq!(no_effort.status(), StatusCode::OK);
    assert_eq!(
        take_attempts(),
        [hit("/last/v1/responses", "other", None, false)]
    );

    for (model, effort, code) in [
        ("last/other", "max", "unsupported_messages_effort"),
        ("last/shared", "unknown", "unsupported_messages_effort"),
    ] {
        let rejected = send(model, Some(effort), true, false).await.unwrap();
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            rejected.json::<Value>().await.unwrap()["error"]["code"],
            code
        );
        assert!(take_attempts().is_empty());
    }
    for effort in ["xhigh", "max"] {
        let accepted = send("unlisted/shared", Some(effort), true, false)
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            take_attempts(),
            [hit("/unlisted/v1/responses", "shared", Some(effort), false)]
        );
    }

    for (effort, adaptive, stream) in [("xhigh", true, true), ("max", false, false)] {
        let fallback = send("group/chain", Some(effort), adaptive, stream)
            .await
            .unwrap();
        assert_eq!(fallback.status(), StatusCode::OK);
        assert_eq!(fallback.headers()["x-magpie-provider"], "unlisted");
        assert_eq!(fallback.headers()["x-magpie-failover-reason"], "http_429");
        assert_eq!(
            fallback.headers()["x-magpie-skipped-targets"],
            "narrow:unsupported_messages_effort"
        );
        if stream {
            assert!(
                fallback
                    .text()
                    .await
                    .unwrap()
                    .contains("event: message_stop")
            );
        } else {
            assert_eq!(fallback.json::<Value>().await.unwrap()["type"], "message");
        }
        assert_eq!(
            take_attempts(),
            [
                hit("/primary/v1/messages", "original", Some(effort), stream),
                hit("/limited/v1/responses", "shared", Some(effort), stream),
                hit("/unlisted/v1/responses", "shared", Some(effort), stream),
            ]
        );
    }

    let blocked = send("group/blocked", Some("max"), true, false)
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        blocked.headers()["x-magpie-failover-skipped"],
        "backup_skipped:narrow:unsupported_messages_effort"
    );
    assert_eq!(
        take_attempts(),
        [hit("/primary/v1/messages", "original", Some("max"), false)]
    );

    let native = client
        .post(gw.url("/v1/responses"))
        .json(&json!({"model":"narrow/shared","input":"OrcaQA","reasoning":{"effort":"max"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(native.status(), StatusCode::OK);
    assert_eq!(
        take_attempts(),
        [hit("/narrow/v1/responses", "shared", Some("max"), false)]
    );
    upstream_task.abort();
}

#[test]
fn magpie_rust_binary_works_and_redacts_keys() {
    let home = tempfile::tempdir().unwrap();
    let ver_magpie = StdCommand::new(magpie_bin())
        .arg("--version")
        .output()
        .unwrap();
    assert!(ver_magpie.status.success());
    assert_eq!(
        String::from_utf8_lossy(&ver_magpie.stdout).trim(),
        format!("magpie-rust {}", env!("CARGO_PKG_VERSION"))
    );

    // Preset + custom providers with inline and env API keys.
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anthropic",
            "--api-key",
            "sk-ant-inline-secret",
            "--models",
            "claude-opus-5-5,claude-sonnet-4-5",
            "--priority",
            "10",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "deepseek",
            "--api-key",
            "env:DEEPSEEK_API_KEY",
            "--models",
            "deepseek-chat",
            "--priority",
            "20",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &["provider", "add", "ollama", "--models", "qwen2.5-coder"],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "custom-oai",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:9999",
            "--weight",
            "3",
        ],
        &[],
    );

    let list_json = run_ok(
        home.path(),
        &["provider", "list", "--json"],
        &[("DEEPSEEK_API_KEY", "sk-ds-env-secret")],
    );
    assert!(!list_json.contains("sk-ant-inline-secret"));
    assert!(!list_json.contains("sk-ds-env-secret"));
    let items: Value = serde_json::from_str(&list_json).unwrap();
    let arr = items.as_array().unwrap();
    assert_eq!(arr.len(), 4);
    assert_eq!(arr[0]["name"], "anthropic");
    assert_eq!(arr[0]["protocol"], "anthropic");
    assert_eq!(arr[0]["api_key_configured"], true);
    assert_eq!(arr[0]["api_key_source"], "inline");
    assert_eq!(arr[1]["name"], "deepseek");
    assert_eq!(arr[1]["api_key_source"], "env:DEEPSEEK_API_KEY");
    assert_eq!(arr[1]["api_key_configured"], true);

    run_ok(home.path(), &["provider", "remove", "custom-oai"], &[]);
    let after: Value =
        serde_json::from_str(&run_ok(home.path(), &["provider", "list", "--json"], &[])).unwrap();
    assert_eq!(after.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn provider_update_env_never_retries_with_the_old_inline_key() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = Arc::clone(&received);
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move |request: Request| {
            let seen = Arc::clone(&seen);
            async move {
                let key = request
                    .headers()
                    .get("authorization")
                    .map(|v| v.to_str().unwrap().to_owned());
                seen.lock().unwrap().push(key.clone());
                if key.as_deref() == Some("Bearer new-env") {
                    StatusCode::UNAUTHORIZED
                } else {
                    StatusCode::OK
                }
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    let client = http_client();
    for envs in [vec![], vec![("MAGPIE_RUST_TEST_NEW_KEY", "new-env")]] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                "single",
                "--base-url",
                &url,
                "--api-key",
                "old-inline",
            ],
            &[],
        );
        let gateway = RunningGateway::start(home.path(), &[], &envs).await;
        run_ok(
            home.path(),
            &[
                "provider",
                "update",
                "single",
                "--api-key-env",
                "MAGPIE_RUST_TEST_NEW_KEY",
            ],
            &[],
        );
        for gateway in [
            gateway,
            RunningGateway::start(home.path(), &[], &envs).await,
        ] {
            let response = client
                .post(gateway.url("/v1/chat/completions"))
                .json(
                    &json!({"model":"single/alpha","messages":[{"role":"user","content":"hello"}]}),
                )
                .send()
                .await
                .unwrap();
            if !envs.is_empty() {
                assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            }
            let hits = std::mem::take(&mut *received.lock().unwrap());
            if envs.is_empty() {
                assert!(hits.iter().all(Option::is_none), "{hits:?}");
            } else {
                assert_eq!(hits, vec![Some("Bearer new-env".to_owned())]);
            }
        }
    }
    server.abort();
}

#[tokio::test]
async fn provider_update_reloads_registry_probe_but_keeps_explicit_upstream() {
    let home = tempfile::tempdir().unwrap();
    for (name, url, priority) in [
        ("first", "http://127.0.0.1:1", "1"),
        ("second", "http://127.0.0.1:2", "2"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--base-url",
                url,
                "--priority",
                priority,
            ],
            &[],
        );
    }
    let gateway = RunningGateway::start(home.path(), &[], &[]).await;
    let fixed =
        RunningGateway::start(home.path(), &["--upstream", "http://127.0.0.1:3"], &[]).await;
    let client = http_client();
    let status = || async {
        client
            .get(gateway.url("/api/status"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let before = status().await;
    assert_eq!(before["config"]["upstream"], "http://127.0.0.1:1");
    let saved = run_ok(
        home.path(),
        &["provider", "update", "first", "--enabled", "false"],
        &[],
    );
    assert!(saved.contains("primary health probe"));
    let after = status().await;
    assert_eq!(after["config"]["upstream"], "http://127.0.0.1:2");
    assert_eq!(after["upstreams"][0]["url"], after["config"]["upstream"]);
    let pinned: Value = client
        .get(fixed.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pinned["config"]["upstream"], "http://127.0.0.1:3");
    assert_eq!(pinned["upstreams"][0]["url"], pinned["config"]["upstream"]);
    let providers = after["providers"].as_array().unwrap();
    assert_eq!(
        providers.iter().find(|p| p["name"] == "first").unwrap()["enabled"],
        false
    );
    assert_eq!(
        providers.iter().find(|p| p["name"] == "second"),
        before["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "second")
    );
}

#[tokio::test]
async fn registry_only_gateway_rejects_unrouted_models_before_forwarding() {
    let home = tempfile::tempdir().unwrap();
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", upstream.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let upstream_app = {
        let hits = Arc::clone(&hits);
        Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&hits);
            async move {
                hits.fetch_add(1, Ordering::Relaxed);
                let headers = req.headers();
                Json(json!({
                    "id":"msg_mock", "type":"message", "role":"assistant",
                    "model":"m1", "content":[{"type":"text","text":"ok"}],
                    "stop_reason":"end_turn", "usage":{"input_tokens":1,"output_tokens":1},
                    "path":req.uri().path(),
                    "key":headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                    "authorization":headers.get("authorization").and_then(|v| v.to_str().ok())
                }))
            }
        })
    };
    let upstream_task = tokio::spawn(async move {
        axum::serve(upstream, upstream_app).await.unwrap();
    });
    let key = [("RUN58_PROVIDER_KEY", "provider-test-key")];
    for (name, protocol, model) in [("pa", "anthropic", "m1"), ("po", "openai", "m2")] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                protocol,
                "--base-url",
                &format!("{base}/{name}"),
                "--api-key-env",
                key[0].0,
                "--models",
                model,
            ],
            &key,
        );
    }
    let client = http_client();
    let send = |url: String, model: &str| {
        client
            .post(url)
            .header("x-api-key", "client-test-key")
            .bearer_auth("client-test-bearer")
            .json(&json!({"model": model, "messages":[{"role":"user","content":"ok"}]}))
            .send()
    };
    let gateway = RunningGateway::start(home.path(), &[], &key).await;
    for path in ["/v1/messages", "/v1/chat/completions", "/v1/responses"] {
        let response = send(gateway.url(path), "no-such-model").await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(response.headers()["x-should-retry"], "false");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], "unroutable_model", "{path}");
        let message = body["error"]["message"].as_str().unwrap();
        for hint in ["provider list", "magpie-rust claude", "group add"] {
            assert!(message.contains(hint), "{message}");
        }
    }
    assert_eq!(hits.load(Ordering::Relaxed), 0);
    for model in ["m1", "pa/m1"] {
        let response = send(gateway.url("/v1/messages"), model).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["x-magpie-provider"], "pa");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["path"], "/pa/v1/messages");
        assert_eq!(body["key"], "provider-test-key");
        assert!(body["authorization"].is_null());
    }
    drop(gateway);

    for (args, env) in [
        (vec!["--upstream", base.as_str()], vec![]),
        (vec![], vec![("MAGPIE_RUST_UPSTREAM", base.as_str())]),
    ] {
        let explicit = RunningGateway::start(home.path(), &args, &env).await;
        let response = send(explicit.url("/v1/messages"), "no-such-model")
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["path"], "/v1/messages");
        assert_eq!(body["key"], "client-test-key");
        assert_eq!(body["authorization"], "Bearer client-test-bearer");
    }
    assert_eq!(hits.load(Ordering::Relaxed), 4);
    upstream_task.abort();
}

#[tokio::test]
async fn group_failover_429_and_503_cross_protocol_anthropic_to_openai_and_quota_ledger() {
    let home = tempfile::tempdir().unwrap();

    // Mock Anthropic: 1st -> 429, 2nd -> 503, 3rd -> 200 Anthropic message.
    let ant_hits = Arc::new(AtomicUsize::new(0));
    let ant_hits_c = Arc::clone(&ant_hits);
    let ant_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_url = format!("http://{}", ant_listener.local_addr().unwrap());
    let ant_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&ant_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/messages");
                assert_eq!(req.headers()["user-agent"], concat!("magpie-rust/", env!("CARGO_PKG_VERSION")));
                assert_eq!(req.headers()["x-api-key"], "sk-ant-pool-key");
                assert!(!req.headers().contains_key("authorization"));
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                assert_eq!(body["model"], "claude-opus-5-5");
                let n = hits.fetch_add(1, Ordering::SeqCst);
                match n {
                    0 => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"type":"error","error":{"type":"rate_limit_error","message":"rate limited"}})),
                    )
                        .into_response(),
                    1 => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({"type":"error","error":{"type":"overloaded_error","message":"overloaded"}})),
                    )
                        .into_response(),
                    _ => Json(json!({
                        "id": "msg_ant_ok",
                        "type": "message",
                        "role": "assistant",
                        "model": "claude-opus-5-5",
                        "content": [{"type": "text", "text": "from-anthropic"}],
                        "stop_reason": "end_turn",
                        "stop_sequence": null,
                        "usage": {"input_tokens": 11, "output_tokens": 7}
                    }))
                    .into_response(),
                }
            }
        });
        axum::serve(ant_listener, app).await.unwrap();
    });

    // Mock OpenAI Chat: verifies isolated Bearer key and rewritten model, returns Chat JSON.
    let oa_hits = Arc::new(AtomicUsize::new(0));
    let oa_hits_c = Arc::clone(&oa_hits);
    let oa_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_url = format!("http://{}", oa_listener.local_addr().unwrap());
    let oa_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&oa_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/chat/completions");
                assert_eq!(req.headers()["user-agent"], "sample/3");
                assert_eq!(req.headers()["authorization"], "Bearer sk-oa-pool-key");
                assert!(!req.headers().contains_key("x-api-key"));
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                assert_eq!(body["model"], "gpt-5.2");
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "id": "chatcmpl_failover",
                    "object": "chat.completion",
                    "model": "gpt-5.2",
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": "from-openai-failover"},
                        "finish_reason": "stop"
                    }],
                    "usage": {"prompt_tokens": 42, "completion_tokens": 18, "total_tokens": 60}
                }))
                .into_response()
            }
        });
        axum::serve(oa_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anthropic",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_url,
            "--api-key",
            "sk-ant-pool-key",
            "--models",
            "claude-opus-5-5",
            "--priority",
            "10",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai",
            "--protocol",
            "openai",
            "--base-url",
            &oa_url,
            "--api-key-env",
            "TEST_OA_POOL_KEY",
            "--models",
            "gpt-5.2",
            "--priority",
            "20",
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
            "anthropic/claude-opus-5-5,openai/gpt-5.2",
            "--strategy",
            "failover",
        ],
        &[],
    );

    run_ok(
        home.path(),
        &[
            "provider",
            "update",
            "anthropic",
            "--magpie-user-agent",
            "true",
        ],
        &[],
    );

    // Start using the configured pool and group with no explicit passthrough upstream.
    // Enable --shared-idempotency so keyed 503 failover is allowed while unkeyed 503 stays protected.
    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--shared-idempotency"],
        &[("TEST_OA_POOL_KEY", "sk-oa-pool-key")],
    )
    .await;
    let client = http_client();

    let send_msg = |prompt: &str| {
        client
            .post(gw.url("/v1/messages"))
            .header("user-agent", "sample/3")
            .header("x-api-key", "sk-client-dummy-never-forwarded-to-oa")
            .header("anthropic-version", "2023-06-01")
            .json(&json!({
                "model": "group/opus-pool",
                "max_tokens": 64,
                "messages": [{"role": "user", "content": prompt}]
            }))
    };

    // 1st request: Anthropic 429 -> seamless cross-protocol failover to OpenAI (no Idempotency-Key needed)!
    let r1 = send_msg("turn 1").send().await.unwrap();
    assert_eq!(r1.status(), 200);
    assert_eq!(r1.headers()["x-magpie-provider"], "openai");
    assert_eq!(r1.headers()["x-magpie-group"], "opus-pool");
    let b1: Value = r1.json().await.unwrap();
    assert_eq!(b1["type"], "message");
    assert_eq!(b1["content"][0]["text"], "from-openai-failover");
    assert_eq!(b1["usage"]["input_tokens"], 42);
    assert_eq!(b1["usage"]["output_tokens"], 18);

    // 2nd request: Anthropic 503 with Idempotency-Key -> safe cross-protocol failover to OpenAI!
    let r2 = send_msg("turn 2")
        .header("idempotency-key", "turn-2-key")
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), 200);
    assert_eq!(r2.headers()["x-magpie-provider"], "openai");
    let b2: Value = r2.json().await.unwrap();
    assert_eq!(b2["content"][0]["text"], "from-openai-failover");

    // 3rd request: Anthropic recovers -> served directly by Anthropic!
    let r3 = send_msg("turn 3").send().await.unwrap();
    assert_eq!(r3.status(), 200);
    assert_eq!(r3.headers()["x-magpie-provider"], "anthropic");
    let b3: Value = r3.json().await.unwrap();
    assert_eq!(b3["content"][0]["text"], "from-anthropic");

    assert_eq!(ant_hits.load(Ordering::SeqCst), 3);
    assert_eq!(oa_hits.load(Ordering::SeqCst), 2);

    // Verify /api/status exposes full multi-provider fields without leaking secrets.
    for ep in ["/api/status"] {
        let resp = client.get(gw.url(ep)).send().await.unwrap();
        assert_eq!(resp.status(), 200);
        let text = resp.text().await.unwrap();
        assert!(!text.contains("sk-ant-pool-key"));
        assert!(!text.contains("sk-oa-pool-key"));
        assert!(!text.contains("sk-client-dummy"));
        let st: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(st["failover_count"], 2);
        assert_eq!(st["providers"].as_array().unwrap().len(), 2);
        assert_eq!(st["groups"].as_array().unwrap().len(), 1);
        assert_eq!(st["groups"][0]["name"], "opus-pool");
        assert_eq!(
            st["usage_ledger"]["by_provider"]["anthropic"]["status_429"],
            1
        );
        assert_eq!(
            st["usage_ledger"]["by_provider"]["anthropic"]["status_503"],
            1
        );
        assert_eq!(st["usage_ledger"]["by_provider"]["anthropic"]["success"], 1);
        assert_eq!(
            st["usage_ledger"]["by_provider"]["anthropic"]["failovers"],
            2
        );
        assert_eq!(st["usage_ledger"]["by_provider"]["openai"]["success"], 2);
        assert_eq!(
            st["usage_ledger"]["by_provider"]["openai"]["input_tokens"],
            84
        );
        assert_eq!(
            st["usage_ledger"]["by_provider"]["openai"]["output_tokens"],
            36
        );
        assert_eq!(st["usage_ledger"]["by_group"]["opus-pool"]["failovers"], 2);
        assert_eq!(st["usage_ledger"]["by_agent"]["claude"]["success"], 3);
    }

    // Verify CLI `magpie-rust quota` reads the persisted ledger cleanly.
    let quota_json: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(quota_json["totals"]["failovers"], 2);
    assert_eq!(quota_json["totals"]["success"], 3);
    assert_eq!(quota_json["by_provider"]["anthropic"]["status_429"], 1);
    assert_eq!(quota_json["by_provider"]["anthropic"]["status_503"], 1);
    assert!(
        home.path()
            .join(".config/magpie-rust/usage.jsonl")
            .is_file()
    );
    assert!(
        home.path()
            .join(".config/magpie-rust/usage-state.json")
            .is_file()
    );

    let quota_table = run_ok(home.path(), &["quota"], &[]);
    assert!(quota_table.contains("opus-pool"));
    assert!(quota_table.contains("anthropic"));
    assert!(quota_table.contains("openai"));

    ant_task.abort();
    oa_task.abort();
}

#[tokio::test]
async fn group_failover_openai_chat_and_responses_to_anthropic_respects_stateful_boundary() {
    let home = tempfile::tempdir().unwrap();

    // Mock OpenAI always returns 429 on chat and 503 on responses.
    let oa_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_url = format!("http://{}", oa_listener.local_addr().unwrap());
    let oa_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            assert_eq!(req.headers()["authorization"], "Bearer sk-oa-iso");
            assert!(!req.headers().contains_key("x-api-key"));
            match req.uri().path() {
                "/v1/chat/completions" => (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", "0")],
                    Json(json!({"error":{"message":"quota exceeded"},"usage":{
                        "prompt_tokens":12,"completion_tokens":3,
                        "prompt_tokens_details":{"cached_tokens":7},
                        "cache_creation_input_tokens":90000
                    }})),
                )
                    .into_response(),
                _ => (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"error":{"message":"overloaded"}})),
                )
                    .into_response(),
            }
        });
        axum::serve(oa_listener, app).await.unwrap();
    });

    // Mock Anthropic serves Messages JSON, verifying credential isolation.
    let ant_hits = Arc::new(AtomicUsize::new(0));
    let ant_hits_c = Arc::clone(&ant_hits);
    let ant_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_url = format!("http://{}", ant_listener.local_addr().unwrap());
    let ant_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&ant_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/messages");
                assert_eq!(req.headers()["x-api-key"], "sk-ant-iso");
                assert!(!req.headers().contains_key("authorization"));
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "id": "msg_rev_1",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-opus-5-5",
                    "content": [{"type": "text", "text": "ant-backup-reply"}],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {"input_tokens": 15, "output_tokens": 9}
                }))
                .into_response()
            }
        });
        axum::serve(ant_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai",
            "--protocol",
            "openai-responses",
            "--base-url",
            &oa_url,
            "--api-key",
            "sk-oa-iso",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anthropic",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_url,
            "--api-key",
            "sk-ant-iso",
        ],
        &[],
    );
    // Exercise yetone/magpie key=value group syntax!
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "omni-pool",
            "models=openai/gpt-5.2,anthropic/claude-opus-5-5",
            "routing=failover",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--shared-idempotency"],
        &[],
    )
    .await;
    let client = http_client();

    // Chat Completions 429 -> Anthropic failover (no Idempotency-Key needed)!
    let r_chat = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer sk-client-oa")
        .json(&json!({
            "model": "group/omni-pool",
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_chat.status(), 200);
    assert_eq!(r_chat.headers()["x-magpie-provider"], "anthropic");
    let chat_body: Value = r_chat.json().await.unwrap();
    assert_eq!(
        chat_body["choices"][0]["message"]["content"],
        "ant-backup-reply"
    );

    let status = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let providers = &status["usage_ledger"]["by_provider"];
    assert_eq!(providers["openai"]["input_tokens"], 12);
    assert_eq!(providers["openai"]["output_tokens"], 3);
    assert_eq!(providers["openai"]["cache_read_tokens"], 7);
    assert_eq!(providers["openai"]["cache_write_tokens"], 0);
    assert_eq!(providers["anthropic"]["input_tokens"], 15);
    assert_eq!(providers["anthropic"]["output_tokens"], 9);

    // Stateless Responses 503 WITHOUT Idempotency-Key MUST NOT replay!
    let r_resp_unkeyed = client
        .post(gw.url("/v1/responses"))
        .header("authorization", "Bearer sk-client-oa")
        .json(&json!({
            "model": "group/omni-pool",
            "input": "hello unkeyed"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_resp_unkeyed.status(), 503);
    assert!(
        r_resp_unkeyed
            .headers()
            .get("x-magpie-failover-skipped")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("requires_idempotency_or_failover_on_5xx"))
    );
    assert_eq!(ant_hits.load(Ordering::SeqCst), 1);

    // Stateless Responses 503 WITH Idempotency-Key -> Anthropic failover!
    let r_resp = client
        .post(gw.url("/v1/responses"))
        .header("authorization", "Bearer sk-client-oa")
        .header("idempotency-key", "resp-key-1")
        .json(&json!({
            "model": "group/omni-pool",
            "input": "hello stateless"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_resp.status(), 200);
    assert_eq!(r_resp.headers()["x-magpie-provider"], "anthropic");
    let resp_body: Value = r_resp.json().await.unwrap();
    assert_eq!(resp_body["status"], "completed");
    assert_eq!(
        resp_body["output"][0]["content"][0]["text"],
        "ant-backup-reply"
    );
    assert_eq!(ant_hits.load(Ordering::SeqCst), 2);

    // Stateful Responses (`previous_response_id`) MUST NOT fail over to Anthropic,
    // and must expose why the Anthropic backup was skipped!
    let r_stateful = client
        .post(gw.url("/v1/responses"))
        .header("authorization", "Bearer sk-client-oa")
        .header("idempotency-key", "resp-stateful-key")
        .json(&json!({
            "model": "group/omni-pool",
            "previous_response_id": "resp_prev_123",
            "input": "continue"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_stateful.status(), 503);
    assert_eq!(
        r_stateful.headers()["x-magpie-skipped-targets"],
        "anthropic:unsupported_stateful_responses"
    );
    assert!(
        r_stateful.headers()["x-magpie-failover-skipped"]
            .to_str()
            .unwrap()
            .contains("anthropic:unsupported_stateful_responses")
    );
    assert_eq!(ant_hits.load(Ordering::SeqCst), 2);

    oa_task.abort();
    ant_task.abort();
}

#[tokio::test]
async fn group_round_robin_distributes_by_weight() {
    let home = tempfile::tempdir().unwrap();

    let spawn_mock = |label: &'static str| async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let app = Router::new().fallback(move || async move {
                Json(json!({
                    "id": format!("id_{label}"),
                    "object": "chat.completion",
                    "model": label,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": label}, "finish_reason": "stop"}]
                }))
            });
            axum::serve(listener, app).await.unwrap();
        });
        (url, task)
    };

    let (u1, t1) = spawn_mock("p1").await;
    let (u2, t2) = spawn_mock("p2").await;

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p1",
            "--base-url",
            &u1,
            "--weight",
            "2",
            "--api-key",
            "k1",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p2",
            "--base-url",
            &u2,
            "--weight",
            "1",
            "--api-key",
            "k2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "rr-pool",
            "models=p1/m1,p2/m2",
            "routing=round-robin",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let mut seen = Vec::new();
    for i in 0..6 {
        let resp = client
            .post(gw.url("/v1/chat/completions"))
            .json(&json!({
                "model": "group/rr-pool",
                "messages": [{"role": "user", "content": format!("msg {i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        seen.push(
            resp.headers()["x-magpie-provider"]
                .to_str()
                .unwrap()
                .to_owned(),
        );
    }
    assert_eq!(seen.iter().filter(|p| p.as_str() == "p1").count(), 4);
    assert_eq!(seen.iter().filter(|p| p.as_str() == "p2").count(), 2);

    t1.abort();
    t2.abort();
}

#[tokio::test]
async fn agent_shortcuts_profiles_hot_reload_and_lossless_restore() {
    let home = tempfile::tempdir().unwrap();

    // Seed original user configs for all 4 agents to verify byte-exact restoration.
    let claude_path = home.path().join(".claude/settings.json");
    let codex_path = home.path().join(".codex/config.toml");
    let opencode_path = home.path().join(".config/opencode/opencode.json");
    let gemini_path = home.path().join(".gemini/settings.json");
    for p in [&claude_path, &codex_path, &opencode_path, &gemini_path] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
    }
    let orig_claude = r#"{"theme":"light","env":{"KEEP":"1"}}"#;
    let orig_codex = "model = \"orig-codex\"\nmodel_reasoning_effort = \"high\"\n";
    let orig_opencode = r#"{"theme":"clean","model":"openai/orig"}"#;
    let orig_gemini = r#"{"theme":"light"}"#;
    fs::write(&claude_path, orig_claude).unwrap();
    fs::write(&codex_path, orig_codex).unwrap();
    fs::write(&opencode_path, orig_opencode).unwrap();
    fs::write(&gemini_path, orig_gemini).unwrap();

    // Two mock providers to observe live hot-reload switching across profiles.
    let spawn_echo = |tag: &'static str, is_ant: bool| async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let app = Router::new().fallback(move || async move {
                if is_ant {
                    Json(json!({
                        "id": format!("msg_{tag}"),
                        "type": "message",
                        "role": "assistant",
                        "model": tag,
                        "content": [{"type": "text", "text": tag}],
                        "stop_reason": "end_turn",
                        "stop_sequence": null
                    }))
                    .into_response()
                } else {
                    Json(json!({
                        "id": format!("chat_{tag}"),
                        "object": "chat.completion",
                        "model": tag,
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": tag}, "finish_reason": "stop"}]
                    }))
                    .into_response()
                }
            });
            axum::serve(listener, app).await.unwrap();
        });
        (url, task)
    };

    let (ant_url, t_ant) = spawn_echo("work-ant", true).await;
    let (ds_url, t_ds) = spawn_echo("budget-ds", false).await;

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "anthropic",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_url,
            "--api-key",
            "sk-ant",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "deepseek",
            "--protocol",
            "openai",
            "--base-url",
            &ds_url,
            "--api-key",
            "sk-ds",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "work-pool",
            "--models",
            "anthropic/claude-opus-5-5,deepseek/deepseek-chat",
        ],
        &[],
    );

    // Use yetone/magpie direct agent shortcuts + `save work`.
    run_ok(home.path(), &["claude", "group/work-pool"], &[]);
    run_ok(home.path(), &["codex", "deepseek/deepseek-chat"], &[]);
    run_ok(home.path(), &["opencode", "deepseek/deepseek-chat"], &[]);
    run_ok(home.path(), &["gemini", "deepseek/deepseek-chat"], &[]);
    run_ok(home.path(), &["save", "work"], &[]);

    // Verify all 4 files were patched while keeping original user keys intact.
    let c_doc: Value = serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(c_doc["env"]["KEEP"], "1");
    assert_eq!(c_doc["env"]["ANTHROPIC_MODEL"], "group/work-pool");
    assert!(
        fs::read_to_string(&codex_path)
            .unwrap()
            .contains("deepseek/deepseek-chat")
    );
    let oc_doc: Value = serde_json::from_str(&fs::read_to_string(&opencode_path).unwrap()).unwrap();
    assert_eq!(oc_doc["model"], "magpie-rust/deepseek/deepseek-chat");
    let g_doc: Value = serde_json::from_str(&fs::read_to_string(&gemini_path).unwrap()).unwrap();
    assert_eq!(g_doc["model"]["name"], "deepseek/deepseek-chat");
    assert_eq!(g_doc["security"]["auth"]["selectedType"], "gemini-api-key");
    let g_env = fs::read_to_string(home.path().join(".gemini/.env")).unwrap();
    assert!(g_env.contains("GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:8787"));

    // Re-bind for budget profile and save via `profile save budget`.
    run_ok(
        home.path(),
        &["use", "claude", "deepseek/deepseek-chat"],
        &[],
    );
    run_ok(home.path(), &["profile", "save", "budget"], &[]);

    // Switch back to `work` using 1-arg `use work` shortcut!
    run_ok(home.path(), &["use", "work"], &[]);
    let c_doc2: Value = serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(c_doc2["env"]["ANTHROPIC_MODEL"], "group/work-pool");

    // Start gateway and test agent_routes + hot-reload profile switching without restarting!
    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    // Under `work`, claude -> group/work-pool -> anthropic!
    let r_work = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "claude-default",
            "max_tokens": 32,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_work.status(), 200);
    assert_eq!(r_work.headers()["x-magpie-provider"], "anthropic");
    let w_body: Value = r_work.json().await.unwrap();
    assert_eq!(w_body["content"][0]["text"], "work-ant");

    // Switch live profile to `budget` (claude -> deepseek/deepseek-chat) while gateway stays up!
    // Sleep briefly so filesystem mtime advances on coarse-mtime filesystems.
    tokio::time::sleep(Duration::from_millis(20)).await;
    run_ok(home.path(), &["use", "budget"], &[]);

    let r_budget = client
        .post(gw.url("/v1/messages"))
        .json(&json!({
            "model": "claude-default",
            "max_tokens": 32,
            "messages": [{"role": "user", "content": "hi budget"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_budget.status(), 200);
    assert_eq!(r_budget.headers()["x-magpie-provider"], "deepseek");
    let b_body: Value = r_budget.json().await.unwrap();
    assert_eq!(b_body["content"][0]["text"], "budget-ds");

    // Estimated tokens must be recorded since mock omitted `usage`!
    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["active_profile"], "budget");
    assert_eq!(status["agent_routes"]["claude"], "deepseek/deepseek-chat");
    assert!(
        status["usage_ledger"]["totals"]["estimated_input_tokens"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        status["usage_ledger"]["totals"]["estimated_output_tokens"]
            .as_u64()
            .unwrap()
            > 0
    );

    // `quota --reset` clears persisted usage ledger.
    run_ok(home.path(), &["quota", "--reset"], &[]);
    let after_reset: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(after_reset["totals"]["requests"], 0);

    // `disconnect all` restores every single agent config byte-for-byte!
    run_ok(home.path(), &["disconnect", "all"], &[]);
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), orig_claude);
    assert_eq!(fs::read_to_string(&codex_path).unwrap(), orig_codex);
    assert_eq!(fs::read_to_string(&opencode_path).unwrap(), orig_opencode);
    assert_eq!(fs::read_to_string(&gemini_path).unwrap(), orig_gemini);

    t_ant.abort();
    t_ds.abort();
}

#[tokio::test]
async fn group_failover_on_connect_error_and_402_quota_but_never_on_400() {
    let home = tempfile::tempdir().unwrap();

    // Dead port to simulate connection failure.
    let dead_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_url = format!("http://{}", dead_listener.local_addr().unwrap());
    drop(dead_listener);

    // Flaky provider: 1st -> 402 quota exhausted, 2nd -> 400 invalid request (must NOT fail over!).
    let flaky_hits = Arc::new(AtomicUsize::new(0));
    let flaky_hits_c = Arc::clone(&flaky_hits);
    let flaky_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let flaky_url = format!("http://{}", flaky_listener.local_addr().unwrap());
    let flaky_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&flaky_hits_c);
            async move {
                if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                    use std::io::Write;
                    let mut encoder =
                        flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                    encoder
                        .write_all(br#"{"error":{"message":"monthly quota exhausted"}}"#)
                        .unwrap();
                    (
                        StatusCode::PAYMENT_REQUIRED,
                        [
                            ("content-type", "application/json"),
                            ("content-encoding", "X-GZIP"),
                        ],
                        encoder.finish().unwrap(),
                    )
                        .into_response()
                } else {
                    (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"error":{"message":"invalid parameter"}})),
                    )
                        .into_response()
                }
            }
        });
        axum::serve(flaky_listener, app).await.unwrap();
    });

    // Healthy backup provider.
    let ok_hits = Arc::new(AtomicUsize::new(0));
    let ok_hits_c = Arc::clone(&ok_hits);
    let ok_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ok_url = format!("http://{}", ok_listener.local_addr().unwrap());
    let ok_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&ok_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "id": "chat_ok",
                    "object": "chat.completion",
                    "model": "backup-m",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "backup-ok"}, "finish_reason": "stop"}]
                }))
            }
        });
        axum::serve(ok_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "dead",
            "--base-url",
            &dead_url,
            "--api-key",
            "k",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "flaky",
            "--base-url",
            &flaky_url,
            "--api-key",
            "k",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "backup",
            "--base-url",
            &ok_url,
            "--api-key",
            "k",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "conn-pool",
            "--models",
            "dead/m,backup/backup-m",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "quota-pool",
            "--models",
            "flaky/m,backup/backup-m",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    // 1) Connection error fails over to backup.
    let r_conn = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "group/conn-pool", "messages": [{"role": "user", "content": "a"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r_conn.status(), 200);
    assert_eq!(r_conn.headers()["x-magpie-provider"], "backup");

    // 2) 402 quota exhausted fails over to backup.
    let r_quota = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "group/quota-pool", "messages": [{"role": "user", "content": "b"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r_quota.status(), 200);
    assert_eq!(r_quota.headers()["x-magpie-provider"], "backup");
    assert_eq!(ok_hits.load(Ordering::SeqCst), 2);

    // 3) 400 invalid request does NOT fail over to backup!
    let r_bad = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "group/quota-pool", "messages": [{"role": "user", "content": "c"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r_bad.status(), 400);
    assert_eq!(ok_hits.load(Ordering::SeqCst), 2);

    flaky_task.abort();
    ok_task.abort();
}

#[tokio::test]
async fn direct_provider_model_sse_bridge_and_cli_list_commands() {
    let home = tempfile::tempdir().unwrap();

    // Mock OpenAI SSE server.
    let oa_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_url = format!("http://{}", oa_listener.local_addr().unwrap());
    let oa_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            assert_eq!(req.uri().path(), "/v1/chat/completions");
            assert_eq!(req.headers()["authorization"], "Bearer sk-sse-oa");
            let body: Value =
                serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap()).unwrap();
            assert_eq!(body["model"], "gpt-5.2");
            assert_eq!(body["stream"], true);
            let sse = concat!(
                "data: {\"id\":\"chat_sse\",\"model\":\"gpt-5.2\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"hello \"}}]}\n\n",
                "data: {\"id\":\"chat_sse\",\"model\":\"gpt-5.2\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"world\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"id\":\"chat_sse\",\"model\":\"gpt-5.2\",\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":6,\"total_tokens\":18}}\n\n",
                "data: [DONE]\n\n"
            );
            axum::response::Response::builder()
                .status(StatusCode::OK)
                .header(axum::http::header::CONTENT_TYPE, "text/event-stream")
                .body(axum::body::Body::from(sse))
                .unwrap()
        });
        axum::serve(oa_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openai",
            "--protocol",
            "openai",
            "--base-url",
            &oa_url,
            "--api-key",
            "sk-sse-oa",
            "--models",
            "gpt-5.2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &["group", "add", "g1", "--models", "openai/gpt-5.2"],
        &[],
    );
    run_ok(home.path(), &["claude", "openai/gpt-5.2", "--no-wire"], &[]);
    run_ok(home.path(), &["save", "default-scene"], &[]);

    // Human-readable list / inspect commands all succeed cleanly.
    assert!(run_ok(home.path(), &["provider", "list"], &[]).contains("openai"));
    assert!(run_ok(home.path(), &["group", "list"], &[]).contains("group/g1"));
    assert!(run_ok(home.path(), &["profile", "list"], &[]).contains("default-scene"));
    assert!(run_ok(home.path(), &["claude"], &[]).contains("openai/gpt-5.2"));

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    // Direct `<provider>/<model>` SSE streaming from Anthropic Messages client -> OpenAI Chat!
    let resp = client
        .post(gw.url("/v1/messages"))
        .header("x-api-key", "sk-ant-client-unused")
        .json(&json!({
            "model": "openai/gpt-5.2",
            "max_tokens": 64,
            "stream": true,
            "messages": [{"role": "user", "content": "say hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["x-magpie-provider"], "openai");
    let sse_text = resp.text().await.unwrap();
    assert!(sse_text.contains("event: message_start"), "{sse_text}");
    assert!(sse_text.contains("hello "), "{sse_text}");
    assert!(sse_text.contains("world"), "{sse_text}");
    assert!(sse_text.contains("event: message_stop"), "{sse_text}");

    // Verify streaming token usage was persisted to the usage ledger.
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(quota["by_provider"]["openai"]["success"], 1);
    assert_eq!(quota["by_provider"]["openai"]["input_tokens"], 12);
    assert_eq!(quota["by_provider"]["openai"]["output_tokens"], 6);

    oa_task.abort();
}

fn load_client_fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/clients")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[tokio::test]
async fn claude_code_fixture_query_string_uses_group_routing_and_503_failover() {
    let home = tempfile::tempdir().unwrap();
    let fixture = load_client_fixture("claude_code_first.json");
    let fixture_path = fixture["path"].as_str().unwrap();
    assert_eq!(fixture_path, "/v1/messages?beta=true");

    // Default upstream should NEVER be hit when routing to group/g-ant!
    let default_hits = Arc::new(AtomicUsize::new(0));
    let default_hits_c = Arc::clone(&default_hits);
    let default_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let default_url = format!("http://{}", default_listener.local_addr().unwrap());
    let default_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |_req: Request| {
            let hits = Arc::clone(&default_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::NOT_FOUND,
                    Json(json!({"error":{"message":"model group/g-ant not found"}})),
                )
                    .into_response()
            }
        });
        axum::serve(default_listener, app).await.unwrap();
    });

    // Primary Anthropic returns 503, verifying `?beta=true` is forwarded verbatim.
    let ant1_hits = Arc::new(AtomicUsize::new(0));
    let ant1_hits_c = Arc::clone(&ant1_hits);
    let ant1_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant1_url = format!("http://{}", ant1_listener.local_addr().unwrap());
    let ant1_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&ant1_hits_c);
            async move {
                assert_eq!(req.uri().path_and_query().unwrap().as_str(), "/v1/messages?beta=true");
                let body = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(v["model"], "claude-opus-4-6");
                hits.fetch_add(1, Ordering::SeqCst);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(json!({"type":"error","error":{"type":"overloaded_error","message":"overloaded"}})),
                )
                    .into_response()
            }
        });
        axum::serve(ant1_listener, app).await.unwrap();
    });

    // Backup Anthropic returns 200 SSE, verifying `?beta=true` is forwarded verbatim.
    let ant2_hits = Arc::new(AtomicUsize::new(0));
    let ant2_hits_c = Arc::clone(&ant2_hits);
    let ant2_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant2_url = format!("http://{}", ant2_listener.local_addr().unwrap());
    let ant2_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&ant2_hits_c);
            async move {
                assert_eq!(req.uri().path_and_query().unwrap().as_str(), "/v1/messages?beta=true");
                let body = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(v["model"], "claude-sonnet-4-6");
                hits.fetch_add(1, Ordering::SeqCst);
                let sse = concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ant2\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":20,\"output_tokens\":1}}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"backup-ok\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":4}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                );
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response()
            }
        });
        axum::serve(ant2_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant1",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant1_url,
            "--api-key",
            "sk-ant-1",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant2",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant2_url,
            "--api-key",
            "sk-ant-2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "g-ant",
            "models=ant1/claude-opus-4-6,ant2/claude-sonnet-4-6",
            "routing=failover",
        ],
        &[],
    );
    run_ok(home.path(), &["claude", "group/g-ant"], &[]);
    let claude_cfg: Value = serde_json::from_str(
        &std::fs::read_to_string(home.path().join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(claude_cfg["env"]["ANTHROPIC_MODEL"], "group/g-ant");

    let gw = RunningGateway::start(
        home.path(),
        &[
            "--upstream",
            &default_url,
            "--duplicate-window-ms",
            "0",
            "--failover-on-5xx",
        ],
        &[],
    )
    .await;
    let client = http_client();

    let mut body = fixture["body"].clone();
    body["model"] = json!("group/g-ant");
    let resp = client
        .post(gw.url(fixture_path))
        .header("x-api-key", "sk-client")
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["x-magpie-provider"], "ant2");
    assert_eq!(resp.headers()["x-magpie-group"], "g-ant");
    let text = resp.text().await.unwrap();
    assert!(text.contains("backup-ok"), "{text}");
    assert_eq!(default_hits.load(Ordering::SeqCst), 0);
    assert_eq!(ant1_hits.load(Ordering::SeqCst), 1);
    assert_eq!(ant2_hits.load(Ordering::SeqCst), 1);

    default_task.abort();
    ant1_task.abort();
    ant2_task.abort();
}

#[tokio::test]
async fn claude_code_and_codex_0179_cross_protocol_sse_failover_and_skip_diagnostics() {
    let home = tempfile::tempdir().unwrap();
    let claude_first = load_client_fixture("claude_code_first.json");
    let claude_tool_result = load_client_fixture("claude_code_tool_result.json");
    let codex_first = load_client_fixture("codex_first.json");
    let codex_tool_result = load_client_fixture("codex_tool_result.json");

    // 1) Claude Code (/v1/messages?beta=true, array system, cache_control, thinking, metadata,
    //    context_management, output_config, tools, stream:true) -> Anthropic 503 -> OpenAI Chat SSE!
    let ant_fail_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_fail_url = format!("http://{}", ant_fail_listener.local_addr().unwrap());
    let ant_fail_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            let status = if req.headers().contains_key("x-test-429") {
                StatusCode::TOO_MANY_REQUESTS
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            };
            (
                status,
                Json(json!({"type":"error","error":{"type":"overloaded_error","message":"down"}})),
            )
                .into_response()
        });
        axum::serve(ant_fail_listener, app).await.unwrap();
    });

    let oa_backup_hits = Arc::new(AtomicUsize::new(0));
    let oa_backup_hits_c = Arc::clone(&oa_backup_hits);
    let oa_backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_backup_url = format!("http://{}", oa_backup_listener.local_addr().unwrap());
    let oa_backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&oa_backup_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/chat/completions");
                assert_eq!(req.headers()["authorization"], "Bearer sk-oa-cc");
                assert!(!req.headers().contains_key("x-api-key"));
                let body = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(v["model"], "gpt-5.5");
                assert!(matches!(
                    v["reasoning_effort"].as_str(),
                    Some("high" | "xhigh")
                ), "{v}");
                assert!(v.get("thinking").is_none());
                assert!(v.get("metadata").is_none());
                assert!(v.get("context_management").is_none());
                assert!(v.get("output_config").is_none());
                assert!(v.get("cache_control").is_none());
                assert_eq!(v["messages"][0]["role"], "system");
                assert!(
                    v["messages"][0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("fixture system prompt")
                );
                assert!(v["tools"].as_array().unwrap().len() >= 2);
                hits.fetch_add(1, Ordering::SeqCst);

                let sse = concat!(
                    "data: {\"id\":\"chatcmpl_cc\",\"model\":\"gpt-5.5\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"hello from openai\"},\"finish_reason\":null}]}\n\n",
                    "data: {\"id\":\"chatcmpl_cc\",\"model\":\"gpt-5.5\",\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":30,\"completion_tokens\":8}}\n\n",
                    "data: [DONE]\n\n",
                );
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response()
            }
        });
        axum::serve(oa_backup_listener, app).await.unwrap();
    });

    // 2) Codex CLI 0.179.0 (/v1/responses with reasoning:{effort:"medium"},
    //    include:["reasoning.encrypted_content"], text:{verbosity:"low"}, prompt_cache_key,
    //    client_metadata, stream:true) -> OpenAI 503 -> Anthropic Messages SSE (with thinking block)!
    let oa_fail_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_fail_url = format!("http://{}", oa_fail_listener.local_addr().unwrap());
    let oa_fail_task = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error":{"message":"openai down"}})),
            )
                .into_response()
        });
        axum::serve(oa_fail_listener, app).await.unwrap();
    });

    let ant_backup_hits = Arc::new(AtomicUsize::new(0));
    let ant_backup_hits_c = Arc::clone(&ant_backup_hits);
    let ant_backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_backup_url = format!("http://{}", ant_backup_listener.local_addr().unwrap());
    let ant_backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&ant_backup_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/messages");
                assert_eq!(req.headers()["x-api-key"], "sk-ant-codex");
                assert!(!req.headers().contains_key("authorization"));
                let body = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
                let v: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(v["model"], "claude-opus-4-6");
                // Claude 4.6 thinks adaptively: the level goes as itself.
                assert_eq!(v["thinking"], json!({"type": "adaptive"}));
                assert_eq!(v["output_config"], json!({"effort": "medium"}));
                assert!(v.get("include").is_none());
                assert!(v.get("prompt_cache_key").is_none());
                assert!(v.get("client_metadata").is_none());
                assert!(v.get("text").is_none());
                hits.fetch_add(1, Ordering::SeqCst);

                // Emit an Anthropic thinking block at index 0 BEFORE text block at index 1!
                let sse = concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_cdx\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":25,\"output_tokens\":1}}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"pondering...\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello from anthropic\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":9}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                );
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response()
            }
        });
        axum::serve(ant_backup_listener, app).await.unwrap();
    });

    for args in [
        vec![
            "provider",
            "add",
            "ant-fail",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_fail_url,
            "--api-key",
            "sk-ant-fail",
        ],
        vec![
            "provider",
            "add",
            "oa-backup",
            "--protocol",
            "openai",
            "--base-url",
            &oa_backup_url,
            "--api-key",
            "sk-oa-cc",
        ],
        vec![
            "provider",
            "add",
            "oa-fail",
            "--protocol",
            "openai-responses",
            "--base-url",
            &oa_fail_url,
            "--api-key",
            "sk-oa-fail",
        ],
        vec![
            "provider",
            "add",
            "ant-backup",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_backup_url,
            "--api-key",
            "sk-ant-codex",
        ],
        vec![
            "group",
            "add",
            "cc-cross",
            "models=ant-fail/claude-opus-4-6,oa-backup/gpt-5.5",
            "routing=failover",
        ],
        vec![
            "group",
            "add",
            "cdx-cross",
            "models=oa-fail/gpt-5.5,ant-backup/claude-opus-4-6",
            "routing=failover",
        ],
    ] {
        run_ok(home.path(), &args, &[]);
    }

    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--failover-on-5xx"],
        &[],
    )
    .await;
    let client = http_client();

    // Test both claude_code_first.json and claude_code_tool_result.json on /v1/messages?beta=true!
    for (idx, fixture) in [&claude_first, &claude_tool_result].into_iter().enumerate() {
        let mut body = fixture["body"].clone();
        body["model"] = json!("group/cc-cross");
        let resp = client
            .post(gw.url(fixture["path"].as_str().unwrap()))
            .header("x-api-key", "sk-client-cc")
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "claude fixture {idx}");
        assert_eq!(resp.headers()["x-magpie-provider"], "oa-backup");
        assert_eq!(resp.headers()["x-magpie-group"], "cc-cross");
        let sse = resp.text().await.unwrap();
        assert!(sse.contains("event: message_start"), "{sse}");
        assert!(sse.contains("hello from openai"), "{sse}");
        assert!(sse.contains("event: message_stop"), "{sse}");
    }
    assert_eq!(oa_backup_hits.load(Ordering::SeqCst), 2);

    let mut high_fidelity = claude_first["body"].clone();
    high_fidelity["model"] = json!("group/cc-cross");
    high_fidelity["output_config"]["effort"] = json!("xhigh");
    let response = client
        .post(gw.url("/v1/messages?beta=true"))
        .header("x-api-key", "sk-client-cc")
        .header("anthropic-version", "2023-06-01")
        .json(&high_fidelity)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-magpie-provider"], "oa-backup");
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("event: message_stop")
    );
    assert_eq!(oa_backup_hits.load(Ordering::SeqCst), 3);

    // Test both codex_first.json and codex_tool_result.json on /v1/responses!
    for (idx, fixture) in [&codex_first, &codex_tool_result].into_iter().enumerate() {
        let mut body = fixture["body"].clone();
        body["model"] = json!("group/cdx-cross");
        let resp = client
            .post(gw.url(fixture["path"].as_str().unwrap()))
            .header("authorization", "Bearer sk-client-cdx")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "codex fixture {idx}");
        assert_eq!(resp.headers()["x-magpie-provider"], "ant-backup");
        assert_eq!(resp.headers()["x-magpie-group"], "cdx-cross");
        let sse = resp.text().await.unwrap();
        assert!(sse.contains("event: response.created"), "{sse}");
        assert!(
            sse.contains("response.reasoning_summary_text.delta")
                && sse.contains("\"delta\":\"pondering...\""),
            "thinking block must map to Responses reasoning summary item: {sse}"
        );
        assert!(
            sse.contains("\"output_index\":0") && sse.contains("\"output_index\":1"),
            "reasoning (0) and message (1) must use contiguous output_index: {sse}"
        );
        assert!(sse.contains("hello from anthropic"), "{sse}");
        assert!(sse.contains("event: response.completed"), "{sse}");
    }
    assert_eq!(ant_backup_hits.load(Ordering::SeqCst), 2);

    // Non-silent skip diagnostics: an Anthropic request with an audio block has no Chat equivalent.
    // Primary returns 429; response MUST expose x-magpie-skipped-targets and x-magpie-failover-skipped.
    let r_audio = client
        .post(gw.url("/v1/messages?beta=true"))
        .header("x-api-key", "sk-client-cc")
        .header("x-test-429", "1")
        .json(&json!({
            "model": "group/cc-cross",
            "max_tokens": 64,
            "messages": [{"role": "user", "content": [{"type": "audio", "source": {"type": "base64", "media_type": "audio/wav", "data": "AA=="}}]}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_audio.status(), 429);
    assert_eq!(
        r_audio.headers()["x-magpie-skipped-targets"],
        "oa-backup:unsupported_messages_content"
    );
    assert!(
        r_audio.headers()["x-magpie-failover-skipped"]
            .to_str()
            .unwrap()
            .contains("oa-backup:unsupported_messages_content")
    );
    assert_eq!(oa_backup_hits.load(Ordering::SeqCst), 3);

    ant_fail_task.abort();
    oa_backup_task.abort();
    oa_fail_task.abort();
    ant_backup_task.abort();
}

#[tokio::test]
async fn group_5xx_failover_requires_idempotency_or_explicit_opt_in() {
    let home = tempfile::tempdir().unwrap();
    let status_seq = Arc::new(AtomicUsize::new(0));
    let status_seq_c = Arc::clone(&status_seq);
    let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_url = format!("http://{}", primary_listener.local_addr().unwrap());
    let primary_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let seq = Arc::clone(&status_seq_c);
            async move {
                let code = req
                    .headers()
                    .get("x-force-status")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or_else(|| {
                        let _ = seq.fetch_add(1, Ordering::SeqCst);
                        503
                    });
                (
                    StatusCode::from_u16(code).unwrap(),
                    Json(json!({"error":{"message":"primary error"}})),
                )
                    .into_response()
            }
        });
        axum::serve(primary_listener, app).await.unwrap();
    });

    let backup_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits_c = Arc::clone(&backup_hits);
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup_listener.local_addr().unwrap());
    let backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let hits = Arc::clone(&backup_hits_c);
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({
                    "id": "msg_b",
                    "type": "message",
                    "role": "assistant",
                    "model": "m2",
                    "content": [{"type": "text", "text": "backup"}],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {"input_tokens": 5, "output_tokens": 3}
                }))
                .into_response()
            }
        });
        axum::serve(backup_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            &primary_url,
            "--api-key",
            "k1",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p2",
            "--protocol",
            "anthropic",
            "--base-url",
            &backup_url,
            "--api-key",
            "k2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "safe-g",
            "models=p1/m1,p2/m2",
            "routing=failover",
        ],
        &[],
    );

    let client = http_client();
    let make_body = || {
        json!({
            "model": "group/safe-g",
            "max_tokens": 32,
            "messages": [{"role": "user", "content": "ping"}]
        })
    };

    // 1. Default gateway: 500/502/503/504 MUST NOT replay POST; 429 MUST fail over automatically.
    {
        let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
        for code in [500u16, 502, 503, 504] {
            let r = client
                .post(gw.url("/v1/messages"))
                .header("x-force-status", code.to_string())
                .json(&make_body())
                .send()
                .await
                .unwrap();
            assert_eq!(r.status().as_u16(), code);
            assert!(
                r.headers()["x-magpie-failover-skipped"]
                    .to_str()
                    .unwrap()
                    .contains("requires_idempotency_or_failover_on_5xx")
            );
        }
        assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

        let r429 = client
            .post(gw.url("/v1/messages"))
            .header("x-force-status", "429")
            .json(&make_body())
            .send()
            .await
            .unwrap();
        assert_eq!(r429.status(), 200);
        assert_eq!(r429.headers()["x-magpie-provider"], "p2");
        assert_eq!(backup_hits.load(Ordering::SeqCst), 1);
    }

    // 2. With --shared-idempotency: 503 requires non-empty Idempotency-Key.
    {
        let gw = RunningGateway::start(
            home.path(),
            &["--duplicate-window-ms", "0", "--shared-idempotency"],
            &[],
        )
        .await;
        let r_no_key = client
            .post(gw.url("/v1/messages"))
            .header("x-force-status", "503")
            .json(&make_body())
            .send()
            .await
            .unwrap();
        assert_eq!(r_no_key.status(), 503);
        assert_eq!(backup_hits.load(Ordering::SeqCst), 1);

        let r_with_key = client
            .post(gw.url("/v1/messages"))
            .header("x-force-status", "503")
            .header("idempotency-key", "idem-503-ok")
            .json(&make_body())
            .send()
            .await
            .unwrap();
        assert_eq!(r_with_key.status(), 200);
        assert_eq!(r_with_key.headers()["x-magpie-provider"], "p2");
        assert_eq!(backup_hits.load(Ordering::SeqCst), 2);
    }

    // 3. With explicit --failover-on-5xx: 503 fails over even without Idempotency-Key.
    {
        let gw = RunningGateway::start(
            home.path(),
            &["--duplicate-window-ms", "0", "--failover-on-5xx"],
            &[],
        )
        .await;
        let r_opt_in = client
            .post(gw.url("/v1/messages"))
            .header("x-force-status", "503")
            .json(&make_body())
            .send()
            .await
            .unwrap();
        assert_eq!(r_opt_in.status(), 200);
        assert_eq!(r_opt_in.headers()["x-magpie-provider"], "p2");
        assert_eq!(backup_hits.load(Ordering::SeqCst), 3);
    }

    primary_task.abort();
    backup_task.abort();
}

#[tokio::test]
async fn v071_media_strict_web_search_stateful_sessions_and_real_usage_quota() {
    let home = tempfile::tempdir().unwrap();
    let claude_first = load_client_fixture("claude_code_first.json");
    let codex_first = load_client_fixture("codex_first.json");

    // Mock OpenAI Responses primary:
    // - Turn 1 (no previous_response_id) returns 200 SSE with response id "resp_turn1" + real usage
    // - Turn 2 (with previous_response_id == "resp_turn1") returns 429 to force cross-protocol failover to Anthropic!
    // - Requests with model "gpt-5.5-m2r" (Anthropic -> OpenAI Responses) return reasoning + text (JSON & SSE)
    let oa_resp_hits = Arc::new(AtomicUsize::new(0));
    let oa_resp_hits_c = Arc::clone(&oa_resp_hits);
    let oa_resp_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_resp_url = format!("http://{}", oa_resp_listener.local_addr().unwrap());
    let oa_resp_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let hits = Arc::clone(&oa_resp_hits_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/responses");
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 4 << 20).await.unwrap())
                        .unwrap();
                hits.fetch_add(1, Ordering::SeqCst);

                if body["model"] == "gpt-5.5-m2r" {
                    // Verify image + PDF + web_search_preview bridged from Claude Code!
                    assert_eq!(body["tools"][0]["type"], "web_search_preview");
                    assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
                    assert_eq!(body["input"][0]["content"][2]["type"], "input_file");
                    if body["stream"] == true {
                        let sse = concat!(
                            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_m2r_sse\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-5.5-m2r\",\"output\":[]}}\n\n",
                            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"id\":\"rs_1\",\"status\":\"in_progress\",\"summary\":[]}}\n\n",
                            "event: response.reasoning_summary_part.added\ndata: {\"type\":\"response.reasoning_summary_part.added\",\"item_id\":\"rs_1\",\"output_index\":0,\"summary_index\":0,\"part\":{\"type\":\"summary_text\",\"text\":\"\"}}\n\n",
                            "event: response.reasoning_summary_text.delta\ndata: {\"type\":\"response.reasoning_summary_text.delta\",\"item_id\":\"rs_1\",\"output_index\":0,\"summary_index\":0,\"delta\":\"inspecting image\"}\n\n",
                            "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"reasoning\",\"id\":\"rs_1\",\"status\":\"completed\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"inspecting image\"}]}}\n\n",
                            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"type\":\"message\",\"id\":\"msg_r1\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_r1\",\"output_index\":1,\"content_index\":0,\"delta\":\"saw png and pdf\"}\n\n",
                            "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"type\":\"message\",\"id\":\"msg_r1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"saw png and pdf\",\"annotations\":[]}]}}\n\n",
                            "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_m2r_sse\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-5.5-m2r\",\"output\":[{\"type\":\"reasoning\",\"id\":\"rs_1\",\"status\":\"completed\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"inspecting image\"}]},{\"type\":\"message\",\"id\":\"msg_r1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"saw png and pdf\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":55,\"output_tokens\":19,\"total_tokens\":74}}}\n\n",
                        );
                        return (
                            [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                            sse,
                        )
                            .into_response();
                    }
                    return Json(json!({
                        "id": "resp_m2r_json",
                        "object": "response",
                        "status": "completed",
                        "model": "gpt-5.5-m2r",
                        "output": [
                            {"type": "reasoning", "id": "rs_j1", "status": "completed", "summary": [{"type": "summary_text", "text": "json thought"}]},
                            {"type": "message", "id": "msg_j1", "status": "completed", "role": "assistant", "content": [{"type": "output_text", "text": "json reply", "annotations": []}]}
                        ],
                        "usage": {"input_tokens": 33, "output_tokens": 11, "total_tokens": 44}
                    }))
                    .into_response();
                }

                // Stateful Turn 2 fails with 429 so gateway expands previous_response_id and fails over to Anthropic!
                if body.get("previous_response_id").is_some()
                    || body.get("conversation").is_some()
                    || body.get("background").and_then(Value::as_bool) == Some(true)
                    || body["tools"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|t| t["type"] == "file_search"))
                {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error": {"message": "rate limited"}})),
                    )
                        .into_response();
                }

                // Turn 1 succeeds on OpenAI Responses SSE and gets recorded in SessionStore!
                let sse = concat!(
                    "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_turn1\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-5.5\",\"output\":[]}}\n\n",
                    "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_t1\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_t1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Secret 7788 stored.\"}\n\n",
                    "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_t1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Secret 7788 stored.\",\"annotations\":[]}]}}\n\n",
                    "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_turn1\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-5.5\",\"output\":[{\"type\":\"message\",\"id\":\"msg_t1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Secret 7788 stored.\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":14,\"output_tokens\":6,\"total_tokens\":20}}}\n\n",
                );
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response()
            }
        });
        axum::serve(oa_resp_listener, app).await.unwrap();
    });

    // Mock OpenAI Chat server: checks auto-injected stream_options.include_usage and image/PDF translation.
    let oa_chat_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let oa_chat_url = format!("http://{}", oa_chat_listener.local_addr().unwrap());
    let oa_chat_task = tokio::spawn(async move {
        let app = Router::new().fallback(|req: Request| async move {
            assert_eq!(req.uri().path(), "/v1/chat/completions");
            let body: Value =
                serde_json::from_slice(&to_bytes(req.into_body(), 4 << 20).await.unwrap()).unwrap();
            if body["model"] == "chat-no-usage" {
                // Omit usage intentionally to verify bytes/4 fallback + estimated=true marker!
                return Json(json!({
                    "id": "chat_est",
                    "object": "chat.completion",
                    "model": "chat-no-usage",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "estimated reply"}, "finish_reason": "stop"}]
                }))
                .into_response();
            }
            // Pool streaming Chat request without client stream_options MUST have include_usage=true injected!
            if body["stream"] == true {
                assert_eq!(body["stream_options"]["include_usage"], true);
                let sse = concat!(
                    "data: {\"id\":\"chat_inc\",\"model\":\"gpt-chat\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"hmm\",\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: {\"id\":\"chat_inc\",\"model\":\"gpt-chat\",\"choices\":[],\"usage\":{\"prompt_tokens\":21,\"completion_tokens\":9,\"total_tokens\":30}}\n\n",
                    "data: [DONE]\n\n",
                );
                return (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
                    .into_response();
            }
            // Anthropic image + PDF bridged to Chat JSON
            let parts = body["messages"][0]["content"].as_array().unwrap();
            assert!(parts.iter().any(|p| p["type"] == "image_url"));
            assert!(parts.iter().any(|p| p["type"] == "file"));
            Json(json!({
                "id": "chat_media",
                "object": "chat.completion",
                "model": "gpt-chat",
                "choices": [{"index": 0, "message": {"role": "assistant", "reasoning_content": "chat think", "content": "chat media ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 40, "completion_tokens": 12, "total_tokens": 52}
            }))
            .into_response()
        });
        axum::serve(oa_chat_listener, app).await.unwrap();
    });

    // Mock Anthropic backup: verifies expanded previous_response_id history, strict/json_schema system constraint,
    // web_search_20250305, input_image/input_file, and emits thinking + server_tool_use + text with real usage!
    let ant_seen_bodies = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let ant_seen_c = Arc::clone(&ant_seen_bodies);
    let ant_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ant_url = format!("http://{}", ant_listener.local_addr().unwrap());
    let ant_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let seen = Arc::clone(&ant_seen_c);
            async move {
                assert_eq!(req.uri().path(), "/v1/messages");
                let body: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 4 << 20).await.unwrap())
                        .unwrap();
                seen.lock().unwrap().push(body.clone());
                if body["stream"] == true {
                    let sse = concat!(
                        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ant_chain\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-4-6\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":60,\"output_tokens\":1}}}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"checking history\"}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"server_tool_use\",\"id\":\"srv_ws1\",\"name\":\"web_search\",\"input\":{\"query\":\"magpie\"}}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"web_search_tool_result\",\"tool_use_id\":\"srv_ws1\",\"content\":[]}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":3,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":3,\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"code\\\":7788}\"}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":3}\n\n",
                        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":17}}\n\n",
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                    );
                    return (
                        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                        sse,
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "msg_ant_json",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-opus-4-6",
                    "content": [
                        {"type": "thinking", "thinking": "brief plan"},
                        {"type": "text", "text": "{\"ok\":true}"}
                    ],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {"input_tokens": 28, "output_tokens": 12}
                }))
                .into_response()
            }
        });
        axum::serve(ant_listener, app).await.unwrap();
    });

    for args in [
        vec![
            "provider",
            "add",
            "oa-resp",
            "--protocol",
            "openai-responses",
            "--base-url",
            &oa_resp_url,
            "--api-key",
            "sk-oa-r",
        ],
        vec![
            "provider",
            "add",
            "oa-chat",
            "--protocol",
            "openai",
            "--base-url",
            &oa_chat_url,
            "--api-key",
            "sk-oa-c",
        ],
        vec![
            "provider",
            "add",
            "ant",
            "--protocol",
            "anthropic",
            "--base-url",
            &ant_url,
            "--api-key",
            "sk-ant-b",
        ],
        vec![
            "group",
            "add",
            "codex-chain",
            "models=oa-resp/gpt-5.5,ant/claude-opus-4-6",
            "routing=failover",
        ],
    ] {
        run_ok(home.path(), &args, &[]);
    }

    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--persist-sessions"],
        &[],
    )
    .await;
    let client = http_client();

    // A) Codex 0.179.0 Turn 1 on OpenAI Responses (store: true) -> recorded in local SessionStore!
    let mut t1 = codex_first["body"].clone();
    t1["model"] = json!("group/codex-chain");
    t1["store"] = json!(true);
    t1["input"] = json!([{
        "type": "message",
        "role": "user",
        "content": [{"type": "input_text", "text": "Remember secret code 7788"}]
    }]);
    let r_t1 = client
        .post(gw.url("/v1/responses"))
        .header("authorization", "Bearer sk-client")
        .json(&t1)
        .send()
        .await
        .unwrap();
    assert_eq!(r_t1.status(), 200);
    assert_eq!(r_t1.headers()["x-magpie-provider"], "oa-resp");
    let t1_sse = r_t1.text().await.unwrap();
    assert!(t1_sse.contains("resp_turn1"), "{t1_sse}");

    // B) Codex 0.179.0 Turn 2 with previous_response_id="resp_turn1" + image + PDF + strict=true +
    //    text.format json_schema + web_search_preview -> OpenAI 429 -> seamless failover to Anthropic!
    let mut t2 = codex_first["body"].clone();
    t2["model"] = json!("group/codex-chain");
    t2["store"] = json!(true);
    t2["previous_response_id"] = json!("resp_turn1");
    t2["text"] = json!({
        "verbosity": "low",
        "format": {
            "type": "json_schema",
            "name": "secret_code",
            "strict": true,
            "schema": {"type": "object", "properties": {"code": {"type": "integer"}}, "required": ["code"]}
        }
    });
    t2["tools"] = json!([
        {"type": "web_search_preview"},
        {"type": "function", "name": "exec_command", "strict": true, "parameters": {"type": "object", "properties": {"cmd": {"type": "string"}}, "required": ["cmd"]}}
    ]);
    t2["input"] = json!([{
        "type": "message",
        "role": "user",
        "content": [
            {"type": "input_text", "text": "What was the secret code?"},
            {"type": "input_image", "image_url": "data:image/png;base64,iVBORw0KGgo="},
            {"type": "input_file", "filename": "note.pdf", "file_data": "data:application/pdf;base64,JVBERi0xLjQ="}
        ]
    }]);
    let r_t2 = client
        .post(gw.url("/v1/responses"))
        .header("authorization", "Bearer sk-client")
        .json(&t2)
        .send()
        .await
        .unwrap();
    assert_eq!(r_t2.status(), 200);
    assert_eq!(r_t2.headers()["x-magpie-provider"], "ant");
    let t2_sse = r_t2.text().await.unwrap();
    assert!(
        t2_sse.contains("response.reasoning_summary_text.delta"),
        "{t2_sse}"
    );
    assert!(
        t2_sse.contains("response.web_search_call.completed"),
        "{t2_sse}"
    );
    assert!(t2_sse.contains("7788"), "{t2_sse}");
    assert!(t2_sse.contains("event: response.completed"), "{t2_sse}");

    // Verify Anthropic received the expanded 3-message history + media + strict/schema + web_search_20250305!
    {
        let seen = ant_seen_bodies.lock().unwrap();
        let req = &seen[0];
        let msgs = req["messages"].as_array().unwrap();
        assert_eq!(
            msgs.len(),
            3,
            "must expand turn1 user + turn1 assistant + turn2 user: {req}"
        );
        assert_eq!(msgs[0]["content"][0]["text"], "Remember secret code 7788");
        assert_eq!(msgs[1]["content"][0]["text"], "Secret 7788 stored.");
        assert_eq!(msgs[2]["content"][1]["type"], "image");
        assert_eq!(msgs[2]["content"][2]["type"], "document");
        assert_eq!(req["tools"][0]["type"], "web_search_20250305");
        assert!(req["system"].as_str().unwrap().contains("secret_code"));
        assert!(
            req["system"]
                .as_str()
                .unwrap()
                .contains("Tool Schema Constraint")
        );
    }

    // C) Non-equivalent server tool (file_search) & background=true stay visibly skipped!
    for (req_body, expected_skip) in [
        (
            json!({"model": "group/codex-chain", "input": "hi", "background": true}),
            "ant:unsupported_stateful_responses",
        ),
        (
            json!({"model": "group/codex-chain", "input": "hi", "tools": [{"type": "file_search"}]}),
            "ant:unsupported_responses_tool",
        ),
    ] {
        let r = client
            .post(gw.url("/v1/responses"))
            .header("authorization", "Bearer sk-client")
            .json(&req_body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 429);
        assert_eq!(r.headers()["x-magpie-skipped-targets"], expected_skip);
    }

    // D) Claude Code -> OpenAI Responses (image + PDF + web_search_20250305, SSE & JSON) with reverse reasoning -> thinking!
    let mut cc = claude_first["body"].clone();
    cc["model"] = json!("oa-resp/gpt-5.5-m2r");
    cc["tools"] = json!([{"type": "web_search_20250305", "name": "web_search"}]);
    cc["messages"] = json!([{
        "role": "user",
        "content": [
            {"type": "text", "text": "describe"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}},
            {"type": "document", "title": "doc", "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0xLjQ="}}
        ]
    }]);
    let r_m2r = client
        .post(gw.url("/v1/messages?beta=true"))
        .header("x-api-key", "sk-cc")
        .json(&cc)
        .send()
        .await
        .unwrap();
    assert_eq!(r_m2r.status(), 200);
    let m2r_sse = r_m2r.text().await.unwrap();
    assert!(m2r_sse.contains("\"type\":\"thinking_delta\""), "{m2r_sse}");
    assert!(m2r_sse.contains("inspecting image"), "{m2r_sse}");
    assert!(m2r_sse.contains("saw png and pdf"), "{m2r_sse}");

    // E) Pool Chat SSE without stream_options -> gateway injects include_usage=true & records REAL usage (estimated=false)!
    let r_chat_sse = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "oa-chat/gpt-chat",
            "stream": true,
            "messages": [{"role": "user", "content": "ping"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_chat_sse.status(), 200);
    let _ = r_chat_sse.text().await.unwrap();

    // F) Chat JSON omitting usage -> falls back to bytes/4 and marks estimated=true!
    let r_est = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "oa-chat/chat-no-usage",
            "messages": [{"role": "user", "content": "estimate me"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_est.status(), 200);
    let _ = r_est.text().await.unwrap();

    // Verify persisted session store file exists and /api/status reports safe session counts.
    assert!(
        home.path()
            .join(".config/magpie-rust/responses-sessions.json")
            .is_file()
    );
    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status["sessions"]["responses"].as_u64().unwrap() >= 2);
    assert_eq!(status["sessions"]["persisted"], true);

    // Verify quota ledger: real usage on ant (60 in, 17 out, estimated=false) and oa-resp (14+55=69 in, 6+19=25 out, estimated=false),
    // while oa-chat has 1 real (21/9) + 1 estimated (estimated=true, estimated_requests=1).
    let quota_json: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--json"], &[])).unwrap();
    assert_eq!(quota_json["by_provider"]["ant"]["input_tokens"], 60);
    assert_eq!(quota_json["by_provider"]["ant"]["output_tokens"], 17);
    assert_eq!(quota_json["by_provider"]["ant"]["estimated"], false);
    assert_eq!(quota_json["by_provider"]["oa-resp"]["input_tokens"], 69);
    assert_eq!(quota_json["by_provider"]["oa-resp"]["output_tokens"], 25);
    assert_eq!(quota_json["by_provider"]["oa-resp"]["estimated"], false);
    assert_eq!(quota_json["by_provider"]["oa-chat"]["estimated"], true);
    assert_eq!(
        quota_json["by_provider"]["oa-chat"]["estimated_requests"],
        1
    );
    assert!(
        quota_json["by_provider"]["oa-chat"]["input_tokens"]
            .as_u64()
            .unwrap()
            > 21
    );

    let quota_table = run_ok(home.path(), &["quota"], &[]);
    assert!(quota_table.contains("EST"), "{quota_table}");
    assert!(quota_table.contains("~"), "{quota_table}");

    oa_resp_task.abort();
    oa_chat_task.abort();
    ant_task.abort();
}

#[tokio::test]
async fn magpie_task_id_and_failover_on_5xx_new_and_legacy_aliases() {
    let home = tempfile::tempdir().unwrap();
    let seen_task_headers = Arc::new(std::sync::Mutex::new(Vec::<bool>::new()));
    let seen_c = Arc::clone(&seen_task_headers);

    let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_url = format!("http://{}", primary_listener.local_addr().unwrap());
    let primary_task = tokio::spawn(async move {
        let app = Router::new().fallback(move || async move {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"error": {"message": "overloaded"}})),
            )
                .into_response()
        });
        axum::serve(primary_listener, app).await.unwrap();
    });

    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup_listener.local_addr().unwrap());
    let backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |headers: axum::http::HeaderMap| {
            let seen = Arc::clone(&seen_c);
            async move {
                let leaked = headers.contains_key("x-magpie-task-id");
                seen.lock().unwrap().push(leaked);
                Json(json!({
                    "id": "msg_ok",
                    "type": "message",
                    "role": "assistant",
                    "model": "m2",
                    "content": [{"type": "text", "text": "ok"}],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {"input_tokens": 4, "output_tokens": 2}
                }))
                .into_response()
            }
        });
        axum::serve(backup_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            &primary_url,
            "--api-key",
            "k1",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p2",
            "--protocol",
            "anthropic",
            "--base-url",
            &backup_url,
            "--api-key",
            "k2",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "g5xx",
            "models=p1/m1,p2/m2",
            "routing=failover",
        ],
        &[],
    );

    let client = http_client();
    let body = json!({
        "model": "group/g5xx",
        "max_tokens": 16,
        "messages": [{"role": "user", "content": "hi"}]
    });

    // MAGPIE_RUST_FAILOVER_ON_5XX enables 5xx failover, and X-Magpie-Task-Id enforces
    // per-task request budgets and is stripped before forwarding upstream.
    for (env_key, task_header) in [("MAGPIE_RUST_FAILOVER_ON_5XX", "x-magpie-task-id")] {
        let gw = RunningGateway::start(
            home.path(),
            &["--duplicate-window-ms", "0", "--max-task-requests", "1"],
            &[(env_key, "true")],
        )
        .await;
        let first = client
            .post(gw.url("/v1/messages"))
            .header(task_header, "task-alias-1")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(first.status(), 200, "env={env_key} header={task_header}");

        let second = client
            .post(gw.url("/v1/messages"))
            .header(task_header, "task-alias-1")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(second.status(), 400, "second request must hit task budget");
        let err: Value = second.json().await.unwrap();
        assert_eq!(err["error"]["code"], "task_requests_exceeded");
        assert!(
            err["error"]["message"]
                .as_str()
                .unwrap()
                .contains("X-Magpie-Task-Id")
        );
    }

    let leaked = seen_task_headers.lock().unwrap();
    assert_eq!(leaked.len(), 1);
    assert!(leaked.iter().all(|was_leaked| !was_leaked));

    primary_task.abort();
    backup_task.abort();
}

#[tokio::test]
async fn subscription_passthrough_forwards_auth_verbatim_never_logs_and_fails_over_on_429() {
    let home = tempfile::tempdir().unwrap();
    let secret_sub_token = "Bearer oauth-sub-secret-never-log-or-leak-9911";

    // Official same-protocol mock upstream (returns 200 normally, 429 when x-force-429 is sent).
    let seen_sub_auth = Arc::new(std::sync::Mutex::new(Vec::<Option<String>>::new()));
    let seen_sub_models = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen_sub_auth_c = Arc::clone(&seen_sub_auth);
    let seen_sub_models_c = Arc::clone(&seen_sub_models);
    let sub_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sub_url = format!("http://{}", sub_listener.local_addr().unwrap());
    let sub_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
            let auth_log = Arc::clone(&seen_sub_auth_c);
            let model_log = Arc::clone(&seen_sub_models_c);
            async move {
                assert_eq!(headers.get("cookie").unwrap(), "session=local");
                auth_log.lock().unwrap().push(
                    headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned),
                );
                if let Ok(v) = serde_json::from_slice::<Value>(&body)
                    && let Some(m) = v["model"].as_str()
                {
                    model_log.lock().unwrap().push(m.to_owned());
                }
                if headers.get("x-force-429").is_some() {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"type": "error", "error": {"type": "rate_limit_error", "message": "429"}})),
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "msg_sub",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-sonnet-4-5",
                    "content": [{"type": "text", "text": "from-sub"}],
                    "stop_reason": "end_turn",
                    "stop_sequence": null,
                    "usage": {"input_tokens": 11, "output_tokens": 7}
                }))
                .into_response()
            }
        });
        axum::serve(sub_listener, app).await.unwrap();
    });

    // API-key fallback provider (OpenAI-compatible, like DeepSeek / OpenRouter).
    let seen_backup_auth = Arc::new(std::sync::Mutex::new(
        Vec::<(Option<String>, Option<String>)>::new(),
    ));
    let seen_backup_auth_c = Arc::clone(&seen_backup_auth);
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup_listener.local_addr().unwrap());
    let backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |headers: axum::http::HeaderMap| {
            let log = Arc::clone(&seen_backup_auth_c);
            async move {
                log.lock().unwrap().push((
                    headers
                        .get(axum::http::header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned),
                    headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned),
                ));
                Json(json!({
                    "id": "chatcmpl_fb",
                    "object": "chat.completion",
                    "model": "deepseek-chat",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "from-api-key-backup"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 10, "completion_tokens": 5}
                }))
                .into_response()
            }
        });
        axum::serve(backup_listener, app).await.unwrap();
    });

    // 1. Add passthrough provider (rejects combining --auth passthrough with --api-key).
    let bad = std::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .arg("--home")
        .arg(home.path())
        .args([
            "provider",
            "add",
            "bad-pass",
            "--protocol",
            "anthropic",
            "--base-url",
            &sub_url,
            "--auth",
            "passthrough",
            "--api-key",
            "sk-nope",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "claude-sub",
            "--protocol",
            "anthropic",
            "--base-url",
            &sub_url,
            "--auth",
            "passthrough",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "deepseek-fb",
            "--protocol",
            "openai",
            "--base-url",
            &backup_url,
            "--api-key",
            "sk-backup-only-key",
        ],
        &[],
    );
    // Also verify free-route presets (ollama, gemini, openrouter) work cleanly.
    run_ok(home.path(), &["provider", "add", "ollama"], &[]);
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "gemini",
            "--api-key-env",
            "GEMINI_API_KEY",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "openrouter",
            "--api-key-env",
            "OPENROUTER_API_KEY",
        ],
        &[],
    );

    // Build failover group: subscription passthrough first, API-key backup on 429.
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "sub-seatbelt",
            "models=claude-sub/*,deepseek-fb/deepseek-chat",
            "routing=failover",
        ],
        &[],
    );
    // Bind claude with `passthrough` shortcut (verifying lossless wiring without ANTHROPIC_MODEL override)
    // then re-bind to group/sub-seatbelt via --no-wire so Claude sends its own model name.
    run_ok(home.path(), &["claude", "passthrough"], &[]);
    let claude_cfg = std::fs::read_to_string(home.path().join(".claude/settings.json")).unwrap();
    assert!(claude_cfg.contains("ANTHROPIC_BASE_URL"), "{claude_cfg}");
    assert!(
        !claude_cfg.contains("ANTHROPIC_MODEL"),
        "passthrough wiring must not force ANTHROPIC_MODEL: {claude_cfg}"
    );
    run_ok(
        home.path(),
        &["claude", "group/sub-seatbelt", "--no-wire"],
        &[],
    );

    // Start gateway and collect stderr to assert zero credential leaks in logs.
    let mut gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let req_body = json!({
        "model": "claude-sonnet-4-5",
        "max_tokens": 32,
        "messages": [{"role": "user", "content": "hello"}]
    });

    // 2. Normal request: client Authorization reaches passthrough upstream verbatim, original model preserved.
    let r1 = client
        .post(gw.url("/v1/messages"))
        .header("cookie", "session=local")
        .header("authorization", secret_sub_token)
        .header("x-magpie-task-id", "sub-task-1")
        .json(&req_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), 200);
    assert_eq!(r1.headers()["x-magpie-provider"], "claude-sub");
    let j1: Value = r1.json().await.unwrap();
    assert_eq!(j1["content"][0]["text"], "from-sub");

    // 3. 429 on subscription upstream: automatically fails over to API-key backup without leaking client auth!
    let r2 = client
        .post(gw.url("/v1/messages"))
        .header("cookie", "session=local")
        .header("authorization", secret_sub_token)
        .header("x-force-429", "1")
        .header("x-magpie-task-id", "sub-task-1")
        .json(&req_body)
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), 200);
    assert_eq!(r2.headers()["x-magpie-provider"], "deepseek-fb");
    let j2: Value = r2.json().await.unwrap();
    assert_eq!(j2["content"][0]["text"], "from-api-key-backup");

    // 4. Cross-protocol passthrough must fail closed (never forward OpenAI client auth to Anthropic passthrough).
    let r_cross = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", secret_sub_token)
        .json(&json!({
            "model": "claude-sub/claude-sonnet-4-5",
            "messages": [{"role": "user", "content": "cross"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_cross.status(), 401);

    // Verify passthrough upstream received exact client Authorization and preserved model name.
    assert_eq!(
        *seen_sub_auth.lock().unwrap(),
        vec![
            Some(secret_sub_token.to_owned()),
            Some(secret_sub_token.to_owned()),
        ]
    );
    assert_eq!(
        *seen_sub_models.lock().unwrap(),
        vec!["claude-sonnet-4-5", "claude-sonnet-4-5"]
    );

    // Verify API-key backup received ONLY its own API key and NEVER the client's subscription token.
    assert_eq!(
        *seen_backup_auth.lock().unwrap(),
        vec![(Some("Bearer sk-backup-only-key".to_owned()), None),]
    );

    // Verify client Authorization NEVER landed on disk (magpie.json, usage.jsonl) or in /api/status or stderr logs!
    let magpie_json =
        std::fs::read_to_string(home.path().join(".config/magpie-rust/magpie.json")).unwrap();
    assert!(!magpie_json.contains(secret_sub_token));
    assert!(!magpie_json.contains("oauth-sub-secret"));
    let status_text = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!status_text.contains(secret_sub_token));
    assert!(!status_text.contains("oauth-sub-secret"));
    for _ in 0..8 {
        if let Ok(Ok(Some(line))) =
            tokio::time::timeout(Duration::from_millis(50), gw._events.next_line()).await
        {
            assert!(!line.contains(secret_sub_token), "leaked in log: {line}");
            assert!(!line.contains("oauth-sub-secret"), "leaked in log: {line}");
        } else {
            break;
        }
    }

    sub_task.abort();
    backup_task.abort();
}

#[tokio::test]
async fn codex_opus_55_native_efforts_and_streaming_tools() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = Arc::clone(&seen);
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let captured = Arc::clone(&captured);
            async move {
                let path = req.uri().path().to_owned();
                let bytes = to_bytes(req.into_body(), 1 << 20).await.unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                captured.lock().unwrap().push((path.clone(), body));
                if path == "/v1/responses" {
                    return Json(json!({"id":"resp_test","model":"gpt-5.5","status":"completed","output":[]}))
                        .into_response();
                }
                let stream = concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_test\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5-5\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":12,\"output_tokens\":1}}}\n\n",
                    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool_test\",\"name\":\"lookup\",\"input\":{}}}\n\n",
                    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"id\\\":1}\"}}\n\n",
                    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":9}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                );
                ([(axum::http::header::CONTENT_TYPE, "text/event-stream")], stream).into_response()
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    for (provider, protocol, model) in [
        ("tripo-claude", "anthropic", "claude-opus-5-5"),
        ("openai", "openai-responses", "gpt-5.5"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                provider,
                "--protocol",
                protocol,
                "--base-url",
                &upstream,
                "--api-key",
                "synthetic",
                "--models",
                model,
            ],
            &[],
        );
    }
    let config = home.path().join(".config/magpie-rust/magpie.json");
    let mut registry: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    let levels = ["low", "medium", "high", "xhigh", "max"];
    let imported = json!({"levels":["low","medium","high","xhigh","max","ultra"]});
    registry["providers"]["tripo-claude"]["model_caps"]["claude-opus-5-5"] = imported.clone();
    registry["providers"]["openai"]["model_caps"]["gpt-5.5"] = imported.clone();
    fs::write(config, serde_json::to_vec(&registry).unwrap()).unwrap();
    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let catalog: Value = client
        .get(gw.url("/v1/models"))
        .header("user-agent", "codex")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rows = catalog["data"].as_array().unwrap();
    let row = |id: &str| rows.iter().find(|row| row["id"] == id).unwrap();
    let opus = row("tripo-claude/claude-opus-5-5");
    assert_eq!(opus["reasoning_levels"], json!(levels));
    assert_eq!(
        opus["supported_reasoning_levels"],
        json!(levels.map(|effort| json!({"effort":effort})))
    );
    assert_eq!(
        row("openai/gpt-5.5")["reasoning_levels"],
        imported["levels"]
    );

    let mut request = json!({
        "model":"tripo-claude/claude-opus-5-5", "stream":true, "input":"synthetic",
        "max_output_tokens":1024, "tools":[{"type":"function","name":"lookup","parameters":{"type":"object"}}],
        "reasoning":{"effort":"low"}
    });
    for (index, effort) in levels.iter().enumerate() {
        request["reasoning"]["effort"] = json!(effort);
        let response = client
            .post(gw.url("/v1/responses"))
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let stream = response.text().await.unwrap();
        let terminal: Value = serde_json::from_str(
            stream
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .next_back()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(terminal["type"], "response.completed");
        let result = &terminal["response"];
        assert_eq!(result["model"], "claude-opus-5-5");
        assert_eq!(result["output"][0]["call_id"], "tool_test");
        assert_eq!(result["output"][0]["arguments"], "{\"id\":1}");
        assert_eq!(
            result["usage"],
            json!({"input_tokens":12,"output_tokens":9,"total_tokens":21})
        );
        let requests = seen.lock().unwrap();
        let (path, body) = &requests[index];
        assert_eq!(path, "/v1/messages");
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["max_tokens"], 1024);
        assert_eq!(body["thinking"], json!({"type":"adaptive"}));
        assert_eq!(body["output_config"], json!({"effort":effort}));
        assert_eq!(body["tools"][0]["name"], "lookup");
    }
    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let usage = &status["usage_ledger"]["by_provider"]["tripo-claude"];
    assert_eq!(usage["success"], 5);
    assert_eq!(usage["input_tokens"], 60);
    assert_eq!(usage["output_tokens"], 45);
    request["reasoning"]["effort"] = json!("ultra");
    let response = client
        .post(gw.url("/v1/responses"))
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()["x-should-retry"], "false");
    let error: Value = response.json().await.unwrap();
    let message = error["error"]["message"].as_str().unwrap();
    assert!(message.contains("ultra") && message.contains("max"));
    assert_eq!(seen.lock().unwrap().len(), 5);

    request["stream"] = json!(false);
    request["model"] = json!("openai/gpt-5.5");
    let response = client
        .post(gw.url("/v1/responses"))
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    request["model"] = json!("gpt-5.5");
    assert_eq!(
        seen.lock().unwrap()[5],
        ("/v1/responses".to_owned(), request)
    );
    server.abort();
}

#[tokio::test]
async fn v080_models_discovery_claude_context_opencode_codex_namespace_and_gemini_bridge() {
    let home = tempfile::tempdir().unwrap();
    let seen_bodies: Arc<std::sync::Mutex<Vec<Value>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen_c = Arc::clone(&seen_bodies);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move |request: axum::extract::Request| {
            let seen = Arc::clone(&seen_c);
            async move {
                let bytes = axum::body::to_bytes(request.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap();
                let stream = body["stream"].as_bool().unwrap_or(false);
                seen.lock().unwrap().push(body);
                if stream {
                    let sse = concat!(
                        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5-5\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n",
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"pong\"}}\n\n",
                        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
                        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":1}}\n\n",
                        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                    );
                    (
                        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                        sse,
                    )
                        .into_response()
                } else {
                    Json(json!({
                        "id": "msg_1",
                        "type": "message",
                        "role": "assistant",
                        "model": "claude-opus-5-5",
                        "content": [{"type": "text", "text": "pong"}],
                        "stop_reason": "end_turn",
                        "stop_sequence": null,
                        "usage": {"input_tokens": 10, "output_tokens": 1}
                    }))
                    .into_response()
                }
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "lumina",
            "--protocol",
            "anthropic",
            "--base-url",
            &upstream_url,
            "--api-key",
            "sk-ant-mock",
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
            "opus",
            "models=lumina/claude-opus-5-5",
            "routing=failover",
        ],
        &[],
    );

    // Claude Code binding writes gateway model discovery, context window, and modelPicker behavesAs,
    // and disconnect restores original settings.json byte-for-byte.
    let claude_path = home.path().join(".claude/settings.json");
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    let orig_claude = "{\n  \"theme\": \"dark\"\n}\n";
    fs::write(&claude_path, orig_claude).unwrap();
    run_ok(home.path(), &["claude", "group/opus"], &[]);
    let wired: Value = serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(wired["env"]["ANTHROPIC_MODEL"], "group/opus");
    assert_eq!(
        wired["env"]["CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY"],
        "1"
    );
    assert_eq!(wired["env"]["CLAUDE_CODE_MAX_CONTEXT_TOKENS"], "200000");
    assert_eq!(wired["modelPicker"]["options"][0]["model"], "group/opus");
    assert_eq!(
        wired["modelPicker"]["options"][0]["behavesAs"],
        "claude-opus-5-5"
    );
    run_ok(home.path(), &["disconnect", "claude"], &[]);
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), orig_claude);

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    // 1. GET /v1/models in Anthropic format and OpenAI format lists provider/model and group/name.
    let ant_models: Value = client
        .get(gw.url("/v1/models?limit=1000"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ant_models["has_more"], false);
    let ant_ids: Vec<&str> = ant_models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(ant_ids.contains(&"lumina/claude-opus-5-5"), "{ant_models}");
    assert!(ant_ids.contains(&"group/opus"), "{ant_models}");
    assert_eq!(ant_models["data"][0]["type"], "model");

    let oa_models: Value = client
        .get(gw.url("/v1/models"))
        .bearer_auth("local")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oa_models["object"], "list");
    let oa_ids: Vec<&str> = oa_models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert!(oa_ids.contains(&"lumina/claude-opus-5-5"), "{oa_models}");
    assert!(oa_ids.contains(&"group/opus"), "{oa_models}");

    // 2. OpenCode Chat Completions with cache_control translates cleanly to Anthropic.
    let oc_resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "magpie-rust/lumina/claude-opus-5-5",
            "max_tokens": 32,
            "messages": [
                {"role": "system", "content": "Be brief.", "cache_control": {"type": "ephemeral"}},
                {"role": "user", "content": "Reply with pong", "cache_control": {"type": "ephemeral"}}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(oc_resp.status(), 200);
    let oc_json: Value = oc_resp.json().await.unwrap();
    assert_eq!(oc_json["choices"][0]["message"]["content"], "pong");

    // 3. Codex Responses with `type: "namespace"` tools flattens child function tools.
    let cx_resp = client
        .post(gw.url("/v1/responses"))
        .json(&json!({
            "model": "lumina/claude-opus-5-5",
            "stream": false,
            "input": [{"type": "message", "id": "msg_1", "role": "user", "content": [{"type": "input_text", "text": "Reply with pong"}]}],
            "tools": [
                {
                    "type": "namespace",
                    "name": "message_user",
                    "description": "Ask user",
                    "tools": [{
                        "type": "function",
                        "name": "ask",
                        "description": "Ask question",
                        "strict": false,
                        "parameters": {"type": "object", "properties": {"q": {"type": "string"}}}
                    }]
                }
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(cx_resp.status(), 200);
    let cx_json: Value = cx_resp.json().await.unwrap();
    assert_eq!(cx_json["output"][0]["content"][0]["text"], "pong");

    // 4. Gemini GenerateContent (non-streaming JSON and streaming SSE) translates to Anthropic.
    let gm_json_resp = client
        .post(gw.url("/v1beta/models/lumina/claude-opus-5-5:generateContent"))
        .json(&json!({
            "systemInstruction": {"parts": [{"text": "Be concise."}]},
            "contents": [{"role": "user", "parts": [{"text": "Reply with pong"}]}],
            "generationConfig": {"maxOutputTokens": 32}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(gm_json_resp.status(), 200);
    let gm_json: Value = gm_json_resp.json().await.unwrap();
    assert_eq!(
        gm_json["candidates"][0]["content"]["parts"][0]["text"],
        "pong"
    );
    assert_eq!(gm_json["candidates"][0]["finishReason"], "STOP");

    let gm_sse_resp = client
        .post(gw.url("/v1beta/models/lumina/claude-opus-5-5:streamGenerateContent?alt=sse"))
        .json(&json!({
            "contents": [{"role": "user", "parts": [{"text": "Reply with pong"}]}],
            "tools": [{"functionDeclarations": [{"name": "ping", "description": "Ping", "parameters": {"type": "OBJECT", "properties": {"x": {"type": "STRING"}}}}]}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(gm_sse_resp.status(), 200);
    let gm_sse_text = gm_sse_resp.text().await.unwrap();
    assert!(gm_sse_text.contains("\"text\":\"pong\""), "{gm_sse_text}");
    assert!(
        gm_sse_text.contains("\"finishReason\":\"STOP\""),
        "{gm_sse_text}"
    );

    server.abort();
}

#[tokio::test]
async fn truncated_anthropic_sse_eof_aborts_client_stream_without_replay_and_marks_quota_failed() {
    use axum::routing::post;
    use futures_util::StreamExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let home = tempfile::TempDir::new().unwrap();
    let primary_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));

    let p_hits = Arc::clone(&primary_hits);
    let primary_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_url = format!("http://{}", primary_listener.local_addr().unwrap());
    let primary_srv = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            post(move || {
                let p_hits = Arc::clone(&p_hits);
                async move {
                    p_hits.fetch_add(1, Ordering::SeqCst);
                    // Clean HTTP 200 SSE EOF after 2 events without `message_stop`.
                    let partial_sse = concat!(
                        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_trunc\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-opus-5-5\",\"content\":[],\"usage\":{\"input_tokens\":12,\"output_tokens\":1}}}\n\n",
                        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n"
                    );
                    (
                        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                        partial_sse,
                    )
                        .into_response()
                }
            }),
        );
        axum::serve(primary_listener, app).await.unwrap();
    });

    let b_hits = Arc::clone(&backup_hits);
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup_listener.local_addr().unwrap());
    let backup_srv = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            post(move || {
                let b_hits = Arc::clone(&b_hits);
                async move {
                    b_hits.fetch_add(1, Ordering::SeqCst);
                    Json(json!({
                        "id": "msg_backup",
                        "type": "message",
                        "role": "assistant",
                        "content": [{"type": "text", "text": "backup"}]
                    }))
                    .into_response()
                }
            }),
        );
        axum::serve(backup_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ant1",
            "--protocol",
            "anthropic",
            "--base-url",
            &primary_url,
            "--api-key",
            "sk-ant-1",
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
            "ant2",
            "--protocol",
            "anthropic",
            "--base-url",
            &backup_url,
            "--api-key",
            "sk-ant-2",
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
            "ant-pool",
            "--models",
            "ant1/claude-opus-5-5,ant2/claude-opus-5-5",
            "--strategy",
            "failover",
        ],
        &[],
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    let resp = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({
            "model": "group/ant-pool",
            "max_tokens": 16,
            "stream": true,
            "messages": [{"role": "user", "content": "hi"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let mut stream = resp.bytes_stream();
    let mut saw_err = false;
    let mut received = Vec::new();
    while let Some(item) = stream.next().await {
        match item {
            Ok(bytes) => received.extend_from_slice(&bytes),
            Err(_) => {
                saw_err = true;
                break;
            }
        }
    }
    assert!(
        saw_err,
        "client must observe stream error on truncated Anthropic SSE, got clean EOF: {}",
        String::from_utf8_lossy(&received)
    );
    assert_eq!(primary_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        backup_hits.load(Ordering::SeqCst),
        0,
        "must not replay mid-stream truncation to backup upstream"
    );

    // Gateway stays healthy and quota records the truncated stream as an error, not success.
    let hz = client.get(gw.url("/healthz")).send().await.unwrap();
    assert_eq!(hz.status(), 200);

    tokio::time::sleep(Duration::from_millis(150)).await;
    let quota_out = run_ok(home.path(), &["quota", "--json"], &[]);
    let quota: Value = serde_json::from_str(&quota_out).unwrap();
    assert_eq!(quota["totals"]["requests"], 1, "{quota}");
    assert_eq!(quota["totals"]["errors"], 1, "{quota}");
    assert_eq!(quota["totals"]["success"], 0, "{quota}");

    primary_srv.abort();
    backup_srv.abort();
}

#[tokio::test]
async fn slow_upstream_header_timeout_returns_readable_504_without_replay() {
    use axum::routing::post;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let home = tempfile::TempDir::new().unwrap();
    let slow_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));

    let s_hits = Arc::clone(&slow_hits);
    let slow_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let slow_url = format!("http://{}", slow_listener.local_addr().unwrap());
    let slow_srv = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            post(move || {
                let s_hits = Arc::clone(&s_hits);
                async move {
                    s_hits.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    Json(json!({"id": "too_late"})).into_response()
                }
            }),
        );
        axum::serve(slow_listener, app).await.unwrap();
    });

    let b_hits = Arc::clone(&backup_hits);
    let backup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup_listener.local_addr().unwrap());
    let backup_srv = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            post(move || {
                let b_hits = Arc::clone(&b_hits);
                async move {
                    b_hits.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"id": "backup_should_not_run"})).into_response()
                }
            }),
        );
        axum::serve(backup_listener, app).await.unwrap();
    });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "slow1",
            "--protocol",
            "anthropic",
            "--base-url",
            &slow_url,
            "--api-key",
            "sk-slow",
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
            "bak2",
            "--protocol",
            "anthropic",
            "--base-url",
            &backup_url,
            "--api-key",
            "sk-bak",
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
            "slow-pool",
            "--models",
            "slow1/claude-opus-5-5,bak2/claude-opus-5-5",
            "--strategy",
            "failover",
        ],
        &[],
    );

    let gw = RunningGateway::start(
        home.path(),
        &["--duplicate-window-ms", "0", "--upstream-timeout-secs", "1"],
        &[],
    )
    .await;
    let client = http_client();

    let resp = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({
            "model": "group/slow-pool",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "slow"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 504);
    assert_eq!(resp.headers()["x-should-retry"], "false");
    assert_eq!(resp.headers()["x-magpie-provider"], "slow1");
    assert_eq!(resp.headers()["x-magpie-group"], "slow-pool");
    assert_eq!(
        resp.headers()["x-magpie-failover-skipped"],
        "header_timeout:requires_idempotency_or_failover_on_5xx"
    );
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"]["type"], "api_error", "{body}");
    assert_eq!(body["error"]["code"], "header_timeout", "{body}");
    let msg = body["error"]["message"].as_str().unwrap_or("");
    assert!(msg.contains("1s") && msg.contains("504"), "{msg}");
    assert!(msg.contains("not replayed"), "{msg}");

    assert_eq!(slow_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        backup_hits.load(Ordering::SeqCst),
        0,
        "header timeout must not replay POST without --failover-on-5xx"
    );

    // Also verify cross-protocol bridge (OpenAI /v1/chat/completions -> Anthropic slow1/bak2)
    // attaches x-magpie-failover-skipped and x-should-retry=false on 504.
    let cross_resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("authorization", "Bearer local")
        .json(&json!({
            "model": "group/slow-pool",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "slow-cross"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_resp.status(), 504);
    assert_eq!(cross_resp.headers()["x-should-retry"], "false");
    assert_eq!(cross_resp.headers()["x-magpie-provider"], "slow1");
    assert_eq!(cross_resp.headers()["x-magpie-group"], "slow-pool");
    assert_eq!(
        cross_resp.headers()["x-magpie-failover-skipped"],
        "header_timeout:requires_idempotency_or_failover_on_5xx"
    );
    assert_eq!(slow_hits.load(Ordering::SeqCst), 2);
    assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

    // Verify legacy --upstream + --fallback header_timeout also exposes x-magpie-failover-skipped.
    let legacy_home = tempfile::TempDir::new().unwrap();
    let legacy_gw = RunningGateway::start(
        legacy_home.path(),
        &[
            "--upstream",
            &slow_url,
            "--fallback",
            &backup_url,
            "--duplicate-window-ms",
            "0",
            "--upstream-timeout-secs",
            "1",
        ],
        &[],
    )
    .await;
    let legacy_resp = client
        .post(legacy_gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({
            "model": "claude-opus-5-5",
            "max_tokens": 16,
            "messages": [{"role": "user", "content": "slow-legacy"}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(legacy_resp.status(), 504);
    assert_eq!(legacy_resp.headers()["x-should-retry"], "false");
    assert_eq!(
        legacy_resp.headers()["x-magpie-failover-skipped"],
        "header_timeout:requires_idempotency_or_failover_on_5xx"
    );
    assert_eq!(slow_hits.load(Ordering::SeqCst), 3);
    assert_eq!(backup_hits.load(Ordering::SeqCst), 0);

    slow_srv.abort();
    backup_srv.abort();
}

#[tokio::test]
async fn quota_reset_while_gateway_running_clears_memory_and_survives_concurrent_traffic() {
    use axum::routing::post;

    // Include Chinese characters and spaces in HOME to cover non-ASCII lock/epoch paths.
    let base_tmp = tempfile::Builder::new()
        .prefix("测试 quota 重置 ")
        .tempdir()
        .unwrap();
    let home = base_tmp.path();

    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", upstream_listener.local_addr().unwrap());
    let upstream_srv = tokio::spawn(async move {
        let app = Router::new().route(
            "/v1/messages",
            post(|Json(body): Json<Value>| async move {
                let model = body["model"].as_str().unwrap_or("m");
                if model == "fail-model" {
                    return (
                        axum::http::StatusCode::BAD_REQUEST,
                        Json(json!({"type": "error", "error": {"type": "invalid_request_error", "message": "boom"}})),
                    )
                        .into_response();
                }
                Json(json!({
                    "id": "msg_ok",
                    "type": "message",
                    "role": "assistant",
                    "model": model,
                    "content": [{"type": "text", "text": "ok"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 10, "output_tokens": 5}
                }))
                .into_response()
            }),
        );
        axum::serve(upstream_listener, app).await.unwrap();
    });

    run_ok(
        home,
        &[
            "provider",
            "add",
            "m1",
            "--protocol",
            "anthropic",
            "--base-url",
            &upstream_url,
            "--api-key",
            "sk-m1",
            "--models",
            "fail-model,ok-model,phase1,phase2",
        ],
        &[],
    );

    let gw = RunningGateway::start(home, &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();

    // Part 1: exact reproduction — 2 failing requests -> quota --reset -> 1 succeeding request.
    for _ in 0..2 {
        let resp = client
            .post(gw.url("/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .header("x-api-key", "local")
            .json(&json!({"model": "m1/fail-model", "max_tokens": 8, "messages": [{"role": "user", "content": "err"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let q_before: Value = serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    assert_eq!(q_before["totals"]["requests"], 2, "{q_before}");
    assert_eq!(q_before["totals"]["errors"], 2, "{q_before}");

    let reset_out = run_ok(home, &["quota", "--reset"], &[]);
    assert!(
        reset_out.contains("Cleared local usage ledger."),
        "{reset_out}"
    );

    // Immediately after reset (before any new request), both quota --json and /api/status are empty.
    let q_empty: Value = serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    assert_eq!(q_empty["totals"]["requests"], 0, "{q_empty}");
    let status_empty: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        status_empty["usage_ledger"]["totals"]["requests"], 0,
        "{status_empty}"
    );

    // Send 1 new request: ledger must have ONLY this 1 request (no resurrection of old 2 errors).
    let resp_after = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({"model": "m1/ok-model", "max_tokens": 8, "messages": [{"role": "user", "content": "ok"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_after.status(), 200);
    tokio::time::sleep(Duration::from_millis(100)).await;

    let q_after: Value = serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    assert_eq!(q_after["totals"]["requests"], 1, "{q_after}");
    assert_eq!(q_after["totals"]["success"], 1, "{q_after}");
    assert_eq!(q_after["totals"]["errors"], 0, "{q_after}");
    assert_eq!(q_after["totals"]["input_tokens"], 10, "{q_after}");
    assert_eq!(q_after["totals"]["output_tokens"], 5, "{q_after}");
    let jsonl_path = q_after["jsonl_path"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(jsonl_path).unwrap().lines().count(),
        1,
        "usage.jsonl must contain only the single post-reset event"
    );

    // Part 2: concurrent requests interleaved with quota --reset, followed by post-reset requests.
    let mut handles = Vec::new();
    for i in 0..40 {
        let c = client.clone();
        let url = gw.url("/v1/messages");
        handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", "local")
                .json(&json!({"model": "m1/phase1", "max_tokens": 8, "messages": [{"role": "user", "content": format!("c-{i}")}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let _ = r.bytes().await.unwrap();
        }));
    }
    let home_reset = home.to_path_buf();
    let reset_task = tokio::task::spawn_blocking(move || {
        for _ in 0..3 {
            run_ok(&home_reset, &["quota", "--reset"], &[]);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    for h in handles {
        h.await.unwrap();
    }
    reset_task.await.unwrap();

    // Send 10 cleanly-separated post-reset requests (`phase2`); none may be lost or double-counted.
    let mut post_handles = Vec::new();
    for i in 0..10 {
        let c = client.clone();
        let url = gw.url("/v1/messages");
        post_handles.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", "local")
                .json(&json!({"model": "m1/phase2", "max_tokens": 8, "messages": [{"role": "user", "content": format!("p2-{i}")}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 200);
            let _ = r.bytes().await.unwrap();
        }));
    }
    for h in post_handles {
        h.await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(150)).await;

    let q_conc: Value = serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    let status_conc: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let total_reqs = q_conc["totals"]["requests"].as_u64().unwrap();
    let p1_reqs = q_conc["by_target"]["m1/phase1"]["requests"]
        .as_u64()
        .unwrap_or(0);
    let p2_reqs = q_conc["by_target"]["m1/phase2"]["requests"]
        .as_u64()
        .unwrap_or(0);
    let jsonl_lines = fs::read_to_string(jsonl_path).unwrap().lines().count() as u64;

    assert_eq!(
        p2_reqs, 10,
        "all 10 post-reset requests must be counted exactly once: {q_conc}"
    );
    assert!(
        p1_reqs <= 40,
        "phase1 count cannot exceed sent requests: {q_conc}"
    );
    assert_eq!(
        total_reqs,
        p1_reqs + p2_reqs,
        "totals must match phase1 + phase2: {q_conc}"
    );
    assert_eq!(
        total_reqs, jsonl_lines,
        "usage-state.json must match usage.jsonl line count"
    );
    assert_eq!(
        status_conc["usage_ledger"]["totals"]["requests"].as_u64(),
        Some(total_reqs),
        "/api/status must match quota --json"
    );
    assert_eq!(q_conc["totals"]["input_tokens"], total_reqs * 10);
    assert_eq!(q_conc["totals"]["output_tokens"], total_reqs * 5);

    upstream_srv.abort();
}

#[cfg(unix)]
#[test]
fn status_reads_without_creating_a_lock_in_a_read_only_config_directory() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().unwrap();
    let upstream = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", upstream.local_addr().unwrap());
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = probe.local_addr().unwrap().to_string();
    let env = [("MAGPIE_RUST_LISTEN", listen.as_str())];
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "alpha",
            "--base-url",
            &base,
            "--auth",
            "passthrough",
        ],
        &env,
    );
    let dir = home.path().join(".config/magpie-rust");
    let registry = dir.join("magpie.json");
    let before = fs::read(&registry).unwrap();
    let lock = dir.join("magpie-rust.lock");
    assert!(!lock.exists());
    let stale_version = dir.join("magpie-rust.version");
    fs::write(&stale_version, "old").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let run = |args: &[&str]| run_bin(magpie_bin(), home.path(), args, &env);
    let human = run(&["status", "--offline"]);
    let json = run(&["status", "--json", "--offline"]);
    let down = run(&["down"]);
    let add = run(&["provider", "add", "beta", "--base-url", &base]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();

    for out in [&human, &json] {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(
        String::from_utf8(human.stdout)
            .unwrap()
            .contains("without the background lock")
    );
    let data: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(data["providers"][0]["name"], "alpha");
    assert_eq!(data["running"], false);
    assert!(
        data["status_lock_notice"]
            .as_str()
            .unwrap()
            .contains("without the background lock")
    );
    assert!(!down.status.success());
    assert!(!add.status.success());
    assert!(!lock.exists());
    assert_eq!(fs::read(&registry).unwrap(), before);
    assert_eq!(fs::read_to_string(stale_version).unwrap(), "old");
    run_ok(
        home.path(),
        &["provider", "add", "beta", "--base-url", &base],
        &env,
    );
    let recovered: Value = serde_json::from_str(&run_ok(
        home.path(),
        &["status", "--json", "--offline"],
        &env,
    ))
    .unwrap();
    assert!(recovered.get("status_lock_notice").is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn read_only_config_dir_forwards_logs_readable_error_and_recovers_after_chmod() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::Builder::new()
        .prefix("magpie-ro-")
        .tempdir()
        .unwrap();
    let home = tmp.path();
    let cfg_dir = home.join(".config").join("magpie-rust");

    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let app = Router::new().fallback(|_req: Request| async move {
        (
            StatusCode::OK,
            Json(json!({
                "id": "msg_ro",
                "type": "message",
                "role": "assistant",
                "model": "claude-opus-5-5",
                "content": [{"type": "text", "text": "ok"}],
                "stop_reason": "end_turn",
                "usage": {"input_tokens": 12, "output_tokens": 4}
            })),
        )
            .into_response()
    });
    let upstream_srv = tokio::spawn(async move {
        axum::serve(upstream_listener, app).await.unwrap();
    });

    run_ok(
        home,
        &[
            "provider",
            "add",
            "ro-p",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key-env",
            "RO_TEST_KEY",
            "--models",
            "claude-opus-5-5",
        ],
        &[],
    );
    run_ok(home, &["claude", "ro-p/claude-opus-5-5"], &[]);

    let magpie_json_path = cfg_dir.join("magpie.json");
    let magpie_json_before = fs::read(&magpie_json_path).unwrap();

    // Start gateway while config directory is read-only (555), before usage.jsonl/usage.lock exist.
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();

    let mut gw = RunningGateway::start(
        home,
        &["--duplicate-window-ms", "0"],
        &[("RO_TEST_KEY", "sk-ro-test-key")],
    )
    .await;
    let client = reqwest::Client::new();

    // Request 1 while directory is chmod 555: must still forward HTTP 200 and emit a readable ledger write warning.
    let resp1 = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({"model": "claude-opus-5-5", "max_tokens": 8, "messages": [{"role": "user", "content": "ro-1"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp1.status(), 200);
    let _ = resp1.bytes().await.unwrap();

    let mut saw_ledger_warn = false;
    for _ in 0..20 {
        if let Ok(Ok(Some(line))) =
            timeout(Duration::from_millis(500), gw._events.next_line()).await
        {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "usage_ledger_write_failed"
            {
                let err_msg = v["error"].as_str().unwrap_or("");
                assert!(
                    !err_msg.contains(".tmp"),
                    "ledger error must not expose tempfile path: {line}"
                );
                assert!(err_msg.contains("MAGPIE_RUST_HOME"), "{line}");
                saw_ledger_warn = true;
                break;
            }
        } else {
            break;
        }
    }
    assert!(
        saw_ledger_warn,
        "expected structured usage_ledger_write_failed event on stderr under chmod 555"
    );

    // CLI write while directory is 555 must return only target magpie.json path + OS error (never `.tmp*`).
    let add_ro = run_bin(
        magpie_bin(),
        home,
        &[
            "provider",
            "add",
            "blocked-p",
            "--base-url",
            "http://127.0.0.1:9",
        ],
        &[],
    );
    assert!(!add_ro.status.success());
    let add_err = String::from_utf8_lossy(&add_ro.stderr);
    assert!(add_err.contains("MAGPIE_RUST_HOME"), "{add_err}");
    let prefix = format!("cannot write {}: ", magpie_json_path.display());
    let suffix = add_err
        .split_once(&prefix)
        .map(|(_, rest)| rest.trim())
        .unwrap_or_else(|| panic!("expected `{prefix}` in error, got: {add_err}"));
    assert!(
        suffix.contains("Permission denied") || suffix.contains("os error 13"),
        "expected OS permission error after target path, got: {add_err}"
    );
    assert!(
        !add_err.contains(".tmp") && !add_err.contains("at path"),
        "error must not include tempfile path suffix, got: {add_err}"
    );
    assert_eq!(fs::read(&magpie_json_path).unwrap(), magpie_json_before);

    // `quota --reset` while directory is 555 must also avoid leaking `.tmp*` paths.
    let reset_ro = run_bin(magpie_bin(), home, &["quota", "--reset"], &[]);
    assert!(!reset_ro.status.success());
    let reset_err = String::from_utf8_lossy(&reset_ro.stderr);
    assert!(
        !reset_err.contains(".tmp") && !reset_err.contains("at path"),
        "quota --reset error must not include tempfile path suffix, got: {reset_err}"
    );

    // Restore write permissions (chmod 755); subsequent request must flush both events cleanly and acquire usage.lock.
    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o755)).unwrap();

    let resp2 = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({"model": "claude-opus-5-5", "max_tokens": 8, "messages": [{"role": "user", "content": "rw-2"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), 200);
    let _ = resp2.bytes().await.unwrap();

    let q_after: Value = serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    let status_after: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let jsonl_lines = fs::read_to_string(cfg_dir.join("usage.jsonl"))
        .unwrap()
        .lines()
        .count() as u64;

    assert!(cfg_dir.join("usage.lock").exists());
    assert_eq!(q_after["totals"]["requests"], 2);
    assert_eq!(status_after["usage_ledger"]["totals"]["requests"], 2);
    assert_eq!(jsonl_lines, 2);
    assert_eq!(q_after["totals"]["input_tokens"], 24);
    assert_eq!(q_after["totals"]["output_tokens"], 8);
    assert_eq!(fs::read(&magpie_json_path).unwrap(), magpie_json_before);

    // Verify live quota --reset works after recovery through the lazily-acquired lock.
    run_ok(home, &["quota", "--reset"], &[]);
    let resp3 = client
        .post(gw.url("/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .header("x-api-key", "local")
        .json(&json!({"model": "claude-opus-5-5", "max_tokens": 8, "messages": [{"role": "user", "content": "rw-3"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp3.status(), 200);
    let _ = resp3.bytes().await.unwrap();

    let q_post_reset: Value =
        serde_json::from_str(&run_ok(home, &["quota", "--json"], &[])).unwrap();
    let jsonl_post_reset = fs::read_to_string(cfg_dir.join("usage.jsonl"))
        .unwrap()
        .lines()
        .count() as u64;
    assert_eq!(q_post_reset["totals"]["requests"], 1);
    assert_eq!(jsonl_post_reset, 1);

    upstream_srv.abort();
}

#[tokio::test]
async fn gateway_survives_broken_stderr_and_syncs_live_quota_on_recovery() {
    let tmp = tempfile::TempDir::new().unwrap();
    let home = tmp.path();
    let cfg_dir = home.join(".config").join("magpie-rust");
    fs::create_dir_all(&cfg_dir).unwrap();

    let upstream_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_srv = tokio::spawn(async move {
        let app = Router::new().fallback(|| async {
            (
                StatusCode::OK,
                Json(json!({
                    "id": "msg_stderr_ok",
                    "type": "message",
                    "role": "assistant",
                    "model": "claude-opus-5-5",
                    "content": [{"type": "text", "text": "ok"}],
                    "stop_reason": "end_turn",
                    "usage": {"input_tokens": 11, "output_tokens": 5}
                })),
            )
        });
        axum::serve(upstream_listener, app).await.unwrap();
    });

    run_ok(
        home,
        &[
            "provider",
            "add",
            "dead-p",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key-env",
            "DEAD_KEY",
            "--models",
            "claude-opus-5-5",
        ],
        &[],
    );
    run_ok(
        home,
        &[
            "provider",
            "add",
            "ok-p",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key-env",
            "OK_KEY",
            "--models",
            "claude-opus-5-5",
        ],
        &[],
    );
    run_ok(
        home,
        &[
            "group",
            "add",
            "stderr-pool",
            "models=dead-p/claude-opus-5-5,ok-p/claude-opus-5-5",
            "routing=failover",
        ],
        &[],
    );
    run_ok(home, &["claude", "group/stderr-pool"], &[]);

    // Reserve a free port and launch `serve` with a piped stderr whose reader we
    // immediately close (simulating EPIPE / ENOSPC stderr write failures).
    let probe_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let gw_addr = probe_listener.local_addr().unwrap();
    drop(probe_listener);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Also make config dir read-only so `usage_ledger_write_failed` fires while
        // `LedgerState` mutex is held, exercising both failover + ledger stderr logs.
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();
    }

    let mut child = tokio::process::Command::new(magpie_bin())
        .args([
            "serve",
            "--listen",
            &gw_addr.to_string(),
            "--upstream",
            &format!("http://{upstream_addr}"),
            "--duplicate-window-ms",
            "0",
        ])
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env("DEAD_KEY", "sk-dead")
        .env("OK_KEY", "sk-ok")
        .env_remove("MAGPIE_RUST_CONFIG")
        .env_remove("MAGPIE_RUST_HOME")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    // Immediately drop the stderr reader so every stderr write from the gateway fails.
    drop(child.stderr.take());

    let client = http_client();
    let health_url = format!("http://{gw_addr}/healthz");
    let mut ready = false;
    for _ in 0..80 {
        if client
            .get(&health_url)
            .send()
            .await
            .is_ok_and(|r| r.status() == 200)
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "gateway with closed stderr failed to become ready");

    // Send 3 requests that each trigger failover (`History` mutex stderr log),
    // `request` stderr log, `response_usage` stderr log, and (on unix)
    // `usage_ledger_write_failed` stderr log while `LedgerState` mutex is held.
    for i in 0..3 {
        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .header("x-api-key", "local")
            .json(&json!({
                "model": "claude-opus-5-5",
                "max_tokens": 8,
                "messages": [{"role": "user", "content": format!("stderr-fail-{i}")}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "request {i} failed under broken stderr");
        let _ = resp.bytes().await.unwrap();
    }

    // `quota --json` queries the running gateway and must report live counts even while
    // disk writes were blocked.
    let listen_env = gw_addr.to_string();
    let q_live: Value = serde_json::from_str(&run_ok(
        home,
        &["quota", "--json"],
        &[("MAGPIE_RUST_LISTEN", listen_env.as_str())],
    ))
    .unwrap();
    assert_eq!(q_live["totals"]["success"], 3);
    assert_eq!(q_live["totals"]["failovers"], 3);
    assert_eq!(q_live["totals"]["input_tokens"], 33);
    assert_eq!(q_live["totals"]["output_tokens"], 15);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Restore writability and run `quota --json` without sending another request:
        // the `/api/status` probe must flush pending events cleanly to disk.
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o755)).unwrap();
        let q_flushed: Value = serde_json::from_str(&run_ok(
            home,
            &["quota", "--json"],
            &[("MAGPIE_RUST_LISTEN", listen_env.as_str())],
        ))
        .unwrap();
        assert_eq!(q_flushed["totals"]["success"], 3);
        let jsonl_text = fs::read_to_string(cfg_dir.join("usage.jsonl")).unwrap();
        let valid_lines = jsonl_text
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).is_ok())
            .count();
        assert_eq!(valid_lines, 6); // 3 failovers + 3 completions
        let state_on_disk: Value =
            serde_json::from_str(&fs::read_to_string(cfg_dir.join("usage-state.json")).unwrap())
                .unwrap();
        assert_eq!(state_on_disk["totals"]["success"], 3);
    }

    let _ = child.kill().await;
    upstream_srv.abort();
}

#[tokio::test]
async fn user_agent_on_loopback() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let app = Router::new().fallback(move |request: Request| {
        let tx = tx.clone();
        async move {
            tx.send(request.into_parts().0.headers).await.unwrap();
            Json(json!({
                "id":"chatcmpl_mock", "object":"chat.completion", "model":"alpha",
                "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}
            }))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "plain",
            "--base-url",
            &url,
            "--api-key",
            "synthetic",
        ],
        &[],
    );
    let path = home.path().join(".config/magpie-rust/magpie.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for name in ["private", "custom", "unique"] {
        let mut provider = config["providers"]["plain"].clone();
        provider["name"] = json!(name);
        provider["magpie_user_agent"] = json!(true);
        if name == "custom" {
            provider["user_agent"] = json!("configured/2");
        }
        if name == "unique" {
            provider["base_url"] = json!(format!("{url}/other/"));
            provider["user_agent"] = json!("unique/1");
        }
        config["providers"][name] = provider;
    }
    fs::write(path, serde_json::to_vec(&config).unwrap()).unwrap();
    for value in ["false", "true"] {
        run_ok(
            home.path(),
            &[
                "provider",
                "update",
                "private",
                "--magpie-user-agent",
                value,
            ],
            &[],
        );
    }
    let other = format!("{url}/other");
    let gateway = RunningGateway::start(
        home.path(),
        &["--upstream", &url, "--anthropic-upstream", &other],
        &[],
    )
    .await;
    let client = http_client();
    let own = concat!("magpie-rust/", env!("CARGO_PKG_VERSION"));
    for (name, route, ua, expected) in [
        ("", "/v1/chat/completions", "caller/1", own),
        ("", "/v1/messages", "caller/1", "unique/1"),
        ("plain", "/v1/chat/completions", "caller/1", "caller/1"),
        ("private", "/v1/chat/completions", "caller/1", own),
        ("custom", "/v1/chat/completions", "caller/1", "configured/2"),
        ("plain", "/v1/chat/completions", "magpie-router/1", own),
        ("plain", "/v1/chat/completions", "", own),
        ("plain", "/v1/messages", "caller/2", "caller/2"),
    ] {
        let mut req = client
            .post(gateway.url(route))
            .header("x-magpie-user-agent", "spoof/1");
        if !ua.is_empty() {
            req = req.header("user-agent", ua);
        }
        let model = if name.is_empty() {
            "unlisted".to_owned()
        } else {
            format!("{name}/alpha")
        };
        let response = req.json(&json!({"model":model,"max_tokens":16,"messages":[{"role":"user","content":"hello"}]})).send().await.unwrap();
        assert!(
            response.status().is_success(),
            "{}",
            response.text().await.unwrap()
        );
        let headers = timeout(Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(headers["user-agent"], expected);
        assert_eq!(headers.get_all("user-agent").iter().count(), 1);
        assert!(!headers.contains_key("x-magpie-user-agent"));
    }
    server.abort();
}

#[tokio::test]
async fn bridge_group_reports_last_failure_and_attempt_count() {
    let home = tempfile::tempdir().unwrap();
    let mut tasks = Vec::new();
    for name in ["alpha", "beta"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tasks.push(tokio::spawn(async move {
            let app = Router::new().fallback(|| async {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({"error":{"message":"rate limit exceeded sk-private"}})),
                )
            });
            axum::serve(listener, app).await.unwrap()
        }));
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                "anthropic",
                "--base-url",
                &url,
                "--api-key",
                "sk-test",
            ],
            &[],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "pool",
            "models=alpha/claude-a,beta/claude-b",
            "routing=failover",
        ],
        &[],
    );
    let mut gw = RunningGateway::start(home.path(), &[], &[]).await;
    let response=http_client().post(gw.url("/v1/chat/completions")).json(&json!({"model":"group/pool","messages":[{"role":"user","content":"hi"}],"stream":true})).send().await.unwrap();
    assert_eq!(response.status(), 429);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["code"], "upstream_status");
    let msg = body["error"]["message"].as_str().unwrap();
    assert!(
        msg.contains("2 attempted group members")
            && msg.contains("429")
            && msg.contains("rate limit exceeded")
            && !msg.contains("sk-"),
        "{msg}"
    );
    for (i, name) in ["alpha", "beta"].iter().enumerate() {
        let event = timeout(Duration::from_secs(3), async {
            loop {
                let line = gw._events.next_line().await.unwrap().unwrap();
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "upstream_attempt"
                {
                    break v;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(event["attempt"], i + 1);
        assert_eq!(event["member"], *name);
        assert_eq!(event["status"], 429);
        assert_eq!(event["content_type"], "application/json");
        assert!(!event.to_string().contains("sk-"));
    }
    for task in tasks {
        task.abort()
    }
}

#[tokio::test]
async fn wildcard_usage_tracks_each_outbound_model_across_restarts() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(|Json(request): Json<Value>| async move {
        match request["model"].as_str().unwrap() {
            "claude-sonnet-4-6" => Json(json!({
                "model":"other-model","usage":{"input_tokens":12,"output_tokens":4}
            })).into_response(),
            "stream-model" => (
                [("content-type", "text/event-stream")],
                "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":2}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
            ).into_response(),
            "busy-model" => StatusCode::TOO_MANY_REQUESTS.into_response(),
            _ => StatusCode::BAD_REQUEST.into_response(),
        }
    });
    let upstream = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "fixture",
            "--protocol",
            "anthropic",
            "--base-url",
            &addr,
            "--api-key",
            "synthetic",
        ],
        &[],
    );
    run_ok(home.path(), &["claude", "fixture/*", "--no-wire"], &[]);
    run_ok(
        home.path(),
        &[
            "price",
            "set",
            "fixture/claude-sonnet-4-6",
            "--input",
            "10",
            "--output",
            "20",
        ],
        &[],
    );
    let mut gw = RunningGateway::start(home.path(), &[], &[]).await;
    let client = http_client();
    for (model, code) in [
        ("claude-sonnet-4-6", 200),
        ("stream-model", 200),
        ("busy-model", 429),
    ] {
        let response = client
            .post(gw.url("/agent/claude/v1/messages"))
            .json(&json!({
                "model":model,"max_tokens":32,"stream":model=="stream-model",
                "messages":[{"role":"user","content":"fixture"}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), code);
        response.bytes().await.unwrap();
    }
    for restart in [false, true] {
        if restart {
            gw._process.kill().await.unwrap();
            gw = RunningGateway::start(home.path(), &[], &[]).await;
        }
        let status: Value = client
            .get(gw.url("/api/status?flush=1"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let targets = &status["usage_ledger"]["by_target"];
        assert_eq!(
            targets["fixture/claude-sonnet-4-6"]["input_tokens"], 12,
            "{targets}"
        );
        let cost = targets["fixture/claude-sonnet-4-6"]["cost_usd"]
            .as_f64()
            .unwrap();
        assert!((cost - 0.0002).abs() < 1e-9);
        assert_eq!(targets["fixture/stream-model"]["unpriced_requests"], 1);
        assert_eq!(targets["fixture/busy-model"]["status_429"], 1);
        assert_eq!(targets["fixture/stream-model"]["input_tokens"], 7);
        assert_eq!(targets["fixture/stream-model"]["output_tokens"], 2);
        assert_eq!(targets["fixture/busy-model"]["requests"], 1);
        assert_eq!(targets.as_object().unwrap().len(), 3);
    }
    upstream.abort();
}

#[tokio::test]
async fn provider_aliases_share_the_original_account_and_preserve_selected_models() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = Arc::clone(&hits);
    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let observed = Arc::clone(&observed);
            async move {
                let path = req.uri().path().to_owned();
                let credential = req
                    .headers()
                    .get(if path == "/v1/messages" {
                        "x-api-key"
                    } else {
                        "authorization"
                    })
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                let value: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                observed.lock().unwrap().push((
                    credential,
                    value["model"].as_str().unwrap().to_owned(),
                    value["reasoning"]["effort"]
                        .as_str()
                        .or_else(|| value["output_config"]["effort"].as_str())
                        .map(str::to_owned),
                ));
                Json(json!({"status":"completed","model":value["model"]}))
            }
        });
        axum::serve(listener, app).await.unwrap();
    });

    for (name, protocol, key) in [
        ("codex-oauth", "openai-responses", "synthetic-personal"),
        ("tripo-sub2", "openai-responses", "synthetic-company"),
        ("tripo-claude", "anthropic", "synthetic-messages"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                protocol,
                "--base-url",
                &addr,
                "--api-key",
                key,
            ],
            &[],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "claude-failover",
            "--models",
            "tripo-claude/claude-opus-5-5",
        ],
        &[],
    );
    run_ok(home.path(), &["claude", "tripo-claude/*", "--no-wire"], &[]);
    let config = home.path().join(".config/magpie-rust/magpie.json");
    let before: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();

    run_ok(
        home.path(),
        &["provider", "alias", "add", "codex", "codex-oauth"],
        &[],
    );
    let mut after: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(
        after.as_object_mut().unwrap().remove("provider_aliases"),
        Some(json!({"codex":"codex-oauth"}))
    );
    assert_eq!(after, before);
    let rejected = run_bin(
        magpie_bin(),
        home.path(),
        &["provider", "alias", "add", "chain", "codex"],
        &[],
    );
    assert!(!rejected.status.success());
    assert_eq!(
        serde_json::from_str::<Value>(&run_ok(
            home.path(),
            &["provider", "alias", "list", "--json"],
            &[],
        ))
        .unwrap(),
        json!({"codex":"codex-oauth"})
    );

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let response = |model: &'static str, effort: &'static str| {
        client
            .post(gw.url("/v1/responses"))
            .json(&json!({"model":model,"input":"synthetic","reasoning":{"effort":effort}}))
            .send()
    };
    let messages = |model: &'static str| {
        client
            .post(gw.url("/agent/claude/v1/messages"))
            .json(&json!({
                "model":model,"max_tokens":32,"output_config":{"effort":"medium"},
                "messages":[{"role":"user","content":"synthetic"}]
            }))
            .send()
    };

    for (model, provider, effort) in [
        ("codex/gpt-6.2-sol", "codex-oauth", "low"),
        ("magpie-rust/codex/gpt-6.3-astra", "codex-oauth", "medium"),
        ("tripo-sub2/gpt-6.2-sol", "tripo-sub2", "high"),
    ] {
        let res = response(model, effort).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["x-magpie-provider"], provider);
    }
    for model in ["claude-sonnet-4-6", "group/claude-failover"] {
        let res = messages(model).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["x-magpie-provider"], "tripo-claude");
    }

    let add_shadow = [
        "provider",
        "add",
        "codex",
        "--protocol",
        "openai-responses",
        "--base-url",
        &addr,
        "--api-key",
        "synthetic-explicit",
    ];
    run_ok(home.path(), &add_shadow, &[]);
    let res = response("codex/gpt-6.2-sol", "low").await.unwrap();
    assert_eq!(res.headers()["x-magpie-provider"], "codex");
    let mut disabled = add_shadow.to_vec();
    disabled.push("--disabled");
    run_ok(home.path(), &disabled, &[]);
    let res = response("codex/gpt-6.2-sol", "low").await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.text().await.unwrap().contains("provider_disabled"));
    run_ok(home.path(), &["provider", "remove", "codex"], &[]);
    run_ok(home.path(), &["provider", "remove", "codex-oauth"], &[]);
    let res = messages("codex/gpt-6.2-sol").await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(res.text().await.unwrap().contains("unknown_provider"));
    run_ok(home.path(), &["provider", "alias", "remove", "codex"], &[]);
    let reg: Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
    assert!(reg.get("provider_aliases").is_none());
    let hits = hits.lock().unwrap();
    assert_eq!(
        *hits,
        [
            ("Bearer synthetic-personal", "gpt-6.2-sol", "low"),
            ("Bearer synthetic-personal", "gpt-6.3-astra", "medium"),
            ("Bearer synthetic-company", "gpt-6.2-sol", "high"),
            ("synthetic-messages", "claude-sonnet-4-6", "medium"),
            ("synthetic-messages", "claude-opus-5-5", "medium"),
            ("Bearer synthetic-explicit", "gpt-6.2-sol", "low"),
        ]
        .map(|(key, model, effort)| (
            key.to_owned(),
            model.to_owned(),
            Some(effort.to_owned())
        ))
    );
    upstream.abort();
}

#[tokio::test]
async fn bound_messages_group_preserves_only_allowed_primary_models_and_keeps_its_backup() {
    let home = tempfile::tempdir().unwrap();
    let primary = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let primary_url = format!("http://{}", primary.local_addr().unwrap());
    let backup = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup.local_addr().unwrap());
    let primary_models = Arc::new(std::sync::Mutex::new(Vec::new()));
    let primary_seen = primary_models.clone();
    let primary_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let primary_seen = primary_seen.clone();
            async move {
                assert_eq!(req.uri().path(), "/v1/messages");
                assert_eq!(req.headers()["x-api-key"], "synthetic-lumina");
                let value: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                let model = value["model"].as_str().unwrap();
                let marker = value["messages"][0]["content"].as_str().unwrap();
                primary_seen.lock().unwrap().push(model.to_owned());
                match marker {
                    "quota" => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"type":"error","error":{"type":"rate_limit_error","message":"synthetic quota"}})),
                    )
                        .into_response(),
                    "validation" => (
                        StatusCode::BAD_REQUEST,
                        Json(json!({"type":"error","error":{"type":"invalid_request_error","message":"synthetic validation"}})),
                    )
                        .into_response(),
                    "cut-tool" => (
                        [("content-type", "text/event-stream")],
                        concat!(
                            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_tool\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":[],\"usage\":{\"input_tokens\":2,\"output_tokens\":0}}}\n\n",
                            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool_synthetic\",\"name\":\"Read\",\"input\":{}}}\n\n",
                            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\"}}\n\n",
                        ),
                    )
                        .into_response(),
                    _ => Json(json!({"type":"message","model":model,"role":"assistant",
                        "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn",
                        "usage":{"input_tokens":2,"output_tokens":1}}))
                        .into_response(),
                }
            }
        });
        axum::serve(primary, app).await.unwrap();
    });
    let backup_models = Arc::new(std::sync::Mutex::new(Vec::new()));
    let backup_seen = backup_models.clone();
    let backup_task = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let backup_seen = backup_seen.clone();
            async move {
                assert_eq!(req.uri().path(), "/v1/responses");
                assert_eq!(req.headers()["authorization"], "Bearer synthetic-sub2");
                let value: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                let model = value["model"].as_str().unwrap();
                backup_seen.lock().unwrap().push(model.to_owned());
                Json(json!({
                    "id":"resp_backup","object":"response","status":"completed","model":model,
                    "output":[{"type":"message","id":"msg_backup","role":"assistant","status":"completed",
                    "content":[{"type":"output_text","text":"backup","annotations":[]}]}],
                    "usage":{"input_tokens":3,"output_tokens":1,"total_tokens":4}
                }))
            }
        });
        axum::serve(backup, app).await.unwrap();
    });
    let models = ["claude-sonnet-4-6", "claude-opus-5-5", "claude-haiku-4-5"];
    for (name, protocol, base_url, key, offered) in [
        (
            "tripo-claude",
            "anthropic",
            primary_url,
            "synthetic-lumina",
            models.join(","),
        ),
        (
            "tripo-sub2",
            "openai-responses",
            backup_url,
            "synthetic-sub2",
            "gpt-6.2-sol".to_owned(),
        ),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                protocol,
                "--base-url",
                &base_url,
                "--api-key",
                key,
                "--models",
                &offered,
            ],
            &[],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "claude-failover",
            "--models",
            "tripo-claude/claude-opus-5-5,tripo-sub2/gpt-6.2-sol",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &["claude", "group/claude-failover", "--no-wire"],
        &[],
    );
    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let send = |model: &str, marker: &str, stream: bool| {
        client
            .post(gw.url("/agent/claude/v1/messages"))
            .json(&json!({"model": model, "stream": stream, "max_tokens":32,
                "tools":[{"name":"Read","input_schema":{"type":"object"}}],
                "messages":[{"role":"user","content":marker}]}))
            .send()
    };
    assert_eq!(
        send(models[0], "before-opt-in", false)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["model"],
        models[1]
    );
    let wrong = run_bin(
        magpie_bin(),
        home.path(),
        &[
            "group",
            "agent-models",
            "claude-failover",
            "--models",
            "unlisted-model",
        ],
        &[],
    );
    assert!(!wrong.status.success());
    run_ok(
        home.path(),
        &[
            "group",
            "agent-models",
            "claude-failover",
            "--models",
            &models.join(","),
        ],
        &[],
    );

    for model in models {
        let direct = send(model, "ok", false).await.unwrap();
        assert_eq!(direct.headers()["x-magpie-provider"], "tripo-claude");
        assert_eq!(direct.json::<Value>().await.unwrap()["model"], model);
        let fallback = send(model, "quota", false).await.unwrap();
        assert_eq!(fallback.status(), StatusCode::OK);
        assert_eq!(fallback.headers()["x-magpie-provider"], "tripo-sub2");
        assert_eq!(fallback.headers()["x-magpie-failover-reason"], "http_429");
        assert_eq!(
            fallback.json::<Value>().await.unwrap()["model"],
            "gpt-6.2-sol"
        );
    }
    let unknown = send("unlisted-model", "ok", false).await.unwrap();
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    assert!(
        unknown
            .text()
            .await
            .unwrap()
            .contains("agent_model_not_allowed")
    );
    let bad = send(models[0], "validation", false).await.unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    assert_eq!(bad.headers()["x-magpie-provider"], "tripo-claude");
    let started = send(models[0], "cut-tool", true).await.unwrap();
    assert_eq!(started.headers()["x-magpie-provider"], "tripo-claude");
    let mut started = started;
    let mut events = Vec::new();
    while let Ok(Some(chunk)) = started.chunk().await {
        events.extend_from_slice(&chunk);
    }
    assert!(String::from_utf8_lossy(&events).contains("tool_synthetic"));
    assert!(!String::from_utf8_lossy(&events).contains("message_stop"));

    let explicit = send("group/claude-failover", "ok", false).await.unwrap();
    assert_eq!(explicit.json::<Value>().await.unwrap()["model"], models[1]);
    let explicit = send("tripo-claude/claude-haiku-4-5", "ok", false)
        .await
        .unwrap();
    assert_eq!(explicit.json::<Value>().await.unwrap()["model"], models[2]);
    let st: Value = client
        .get(gw.url("/api/status?flush=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ledger = &st["usage_ledger"]["by_target"];
    for model in models {
        let target = &ledger[format!("tripo-claude/{model}")];
        assert!(target["requests"].as_u64().unwrap() >= 2);
        assert!(target["input_tokens"].as_u64().unwrap() >= 2);
    }
    assert_eq!(ledger["tripo-sub2/gpt-6.2-sol"]["requests"], 3);
    assert_eq!(ledger["tripo-sub2/gpt-6.2-sol"]["input_tokens"], 9);
    assert_eq!(*backup_models.lock().unwrap(), vec!["gpt-6.2-sol"; 3]);

    run_ok(
        home.path(),
        &["group", "agent-models", "claude-failover", "--clear"],
        &[],
    );
    assert_eq!(
        send(models[0], "after-rollback", false)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["model"],
        models[1]
    );
    assert_eq!(
        *primary_models.lock().unwrap(),
        [
            models[1], models[0], models[0], models[1], models[1], models[2], models[2], models[0],
            models[0], models[1], models[2], models[1]
        ]
    );
    primary_task.abort();
    backup_task.abort();
}

#[tokio::test]
async fn explicit_model_group_alias_does_not_change_plain_company_or_subscription_requests() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(std::sync::Mutex::new(Vec::new()));
    let requests = hits.clone();
    let upstream = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            let requests = requests.clone();
            async move {
                let company = req.headers()["authorization"] == "Bearer synthetic-sub2";
                let value: Value =
                    serde_json::from_slice(&to_bytes(req.into_body(), 1 << 20).await.unwrap())
                        .unwrap();
                let model = value["model"].as_str().unwrap();
                let input = value["input"].as_str().unwrap();
                requests.lock().unwrap().push((company, model.to_owned()));
                match (company, input) {
                    (false, "quota") => (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({"error":{"type":"rate_limit_error","message":"synthetic"}})),
                    )
                        .into_response(),
                    (false, "cut") => {
                        let data = concat!(
                            "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_cut\",\"status\":\"in_progress\",\"output\":[]}}\n\n",
                            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_cut\",\"role\":\"assistant\",\"content\":[]}}\n\n",
                            "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"item_id\":\"msg_cut\",\"delta\":\"partial-synthetic\"}\n\n"
                        );
                        let chunks = async_stream::stream! {
                            yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(data.as_bytes()));
                            tokio::time::sleep(Duration::from_millis(75)).await;
                        };
                        ([("content-type", "text/event-stream")], axum::body::Body::from_stream(chunks))
                            .into_response()
                    }
                    _ => Json(json!({"id":"resp_ok","object":"response","status":"completed",
                        "model":model,"output":[],"usage":{"input_tokens":3,"output_tokens":1,"total_tokens":4}}))
                        .into_response(),
                }
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    for (name, key) in [
        ("codex-oauth", "synthetic-personal"),
        ("tripo-sub2", "synthetic-sub2"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                "openai-responses",
                "--base-url",
                &addr,
                "--api-key",
                key,
            ],
            &[],
        );
    }
    run_ok(
        home.path(),
        &["provider", "alias", "add", "codex", "codex-oauth"],
        &[],
    );
    for (name, members) in [
        ("same", "codex-oauth/gpt-6.2-sol,tripo-sub2/gpt-6.2-sol"),
        ("wrong", "codex-oauth/gpt-6.2-sol,tripo-sub2/gpt-6.3-astra"),
    ] {
        run_ok(
            home.path(),
            &["group", "add", name, "--models", members],
            &[],
        );
    }
    let wrong = run_bin(
        magpie_bin(),
        home.path(),
        &["provider", "alias", "group", "codex/gpt-6.2-sol", "wrong"],
        &[],
    );
    assert!(!wrong.status.success());

    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let client = http_client();
    let send = |model: &str, input: &str, stream: bool| {
        client.post(gw.url("/v1/responses"))
            .json(&json!({"model":model,"input":input,"stream":stream,"reasoning":{"effort":"medium"}}))
            .send()
    };
    assert_eq!(
        send("codex/gpt-6.2-sol", "quota", false)
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    run_ok(
        home.path(),
        &["provider", "alias", "group", "codex/gpt-6.2-sol", "same"],
        &[],
    );
    let fallback = send("codex/gpt-6.2-sol", "quota", false).await.unwrap();
    assert_eq!(fallback.status(), StatusCode::OK);
    assert_eq!(fallback.headers()["x-magpie-provider"], "tripo-sub2");
    assert_eq!(fallback.headers()["x-magpie-failover-reason"], "http_429");
    assert_eq!(
        fallback.json::<Value>().await.unwrap()["model"],
        "gpt-6.2-sol"
    );

    let company = send("tripo-sub2/gpt-6.2-sol", "quota", false)
        .await
        .unwrap();
    assert_eq!(company.headers()["x-magpie-provider"], "tripo-sub2");
    assert_eq!(company.status(), StatusCode::OK);
    let plain = send("codex/gpt-6.3-astra", "quota", false).await.unwrap();
    assert_eq!(plain.status(), StatusCode::TOO_MANY_REQUESTS);
    let mut started = send("codex/gpt-6.2-sol", "cut", true).await.unwrap();
    assert_eq!(started.headers()["x-magpie-provider"], "codex-oauth");
    let mut partial = Vec::new();
    while let Ok(Some(chunk)) = started.chunk().await {
        partial.extend_from_slice(&chunk);
    }
    assert!(String::from_utf8_lossy(&partial).contains("partial-synthetic"));
    assert!(!String::from_utf8_lossy(&partial).contains("response.completed"));

    let st: Value = client
        .get(gw.url("/api/status?flush=1"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ledger = &st["usage_ledger"]["by_target"];
    assert_eq!(ledger["tripo-sub2/gpt-6.2-sol"]["requests"], 2);
    assert_eq!(ledger["tripo-sub2/gpt-6.2-sol"]["input_tokens"], 6);
    assert_eq!(ledger["codex-oauth/gpt-6.2-sol"]["status_429"], 2);
    assert_eq!(ledger["codex-oauth/gpt-6.3-astra"]["status_429"], 1);

    run_ok(home.path(), &["group", "remove", "same"], &[]);
    let stale = send("codex/gpt-6.2-sol", "quota", false).await.unwrap();
    assert_eq!(stale.status(), StatusCode::BAD_REQUEST);
    assert!(
        stale
            .text()
            .await
            .unwrap()
            .contains("invalid_model_group_alias")
    );
    run_ok(
        home.path(),
        &["provider", "alias", "remove", "codex/gpt-6.2-sol"],
        &[],
    );
    assert_eq!(
        send("codex/gpt-6.2-sol", "quota", false)
            .await
            .unwrap()
            .status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        *hits.lock().unwrap(),
        [
            (false, "gpt-6.2-sol"),
            (false, "gpt-6.2-sol"),
            (true, "gpt-6.2-sol"),
            (true, "gpt-6.2-sol"),
            (false, "gpt-6.3-astra"),
            (false, "gpt-6.2-sol"),
            (false, "gpt-6.2-sol")
        ]
        .map(|(company, model)| (company, model.to_owned()))
    );
    upstream.abort();
}

#[tokio::test]
async fn compact_routes_prefixed_model_to_the_requested_responses_provider() {
    let home = tempfile::tempdir().unwrap();
    let mut servers = Vec::new();
    for (name, model) in [("primaryqa", "first"), ("secondqa", "second")] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = format!("http://{}", listener.local_addr().unwrap());
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                "openai-responses",
                "--base-url",
                &addr,
                "--api-key",
                "synthetic",
                "--models",
                model,
            ],
            &[],
        );
        servers.push(tokio::spawn(async move {
            let app = Router::new().fallback(move |req: Request| async move {
                let path = req.uri().path().to_owned();
                let body = axum::body::to_bytes(req.into_body(), 8192).await.unwrap();
                let value: Value = serde_json::from_slice(&body).unwrap();
                Json(json!({"selected":name,"routed_model":value["model"],"path":path,"input":value["input"],"usage":{"input_tokens":12,"output_tokens":3,"total_tokens":15}}))
            });
            axum::serve(listener,app).await.unwrap();
        }));
    }
    let gw = RunningGateway::start(home.path(), &[], &[]).await;
    let input = json!([{"type":"compaction","encrypted_content":"synthetic"}]);
    for path in ["/v1/responses/compact", "/agent/codex/v1/responses/compact"] {
        let payload = json!({"model":"secondqa/second","input":input});
        let request = http_client().post(gw.url(path));
        let request = if path.starts_with("/agent/") {
            request
                .header("content-encoding", "zstd")
                .header("content-type", "application/json")
                .body(zstd::bulk::compress(&serde_json::to_vec(&payload).unwrap(), 1).unwrap())
        } else {
            request.json(&payload)
        };
        let resp = request.send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let data: Value = resp.json().await.unwrap();
        assert_eq!(data["routed_model"], "second");
        assert_eq!(data["selected"], "secondqa");
        assert_eq!(data["path"], "/v1/responses/compact");
        assert_eq!(data["input"], input);
    }
    let resp = http_client()
        .post(gw.url("/v1/responses/compact"))
        .json(&json!({"model":"primaryqa/first","input":input}))
        .send()
        .await
        .unwrap();
    let data: Value = resp.json().await.unwrap();
    assert_eq!(data["selected"], "primaryqa");
    assert_eq!(data["routed_model"], "first");
    let status: Value = http_client()
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let targets = &status["usage_ledger"]["by_target"];
    assert_eq!(targets["secondqa/second"]["requests"], 2);
    assert_eq!(targets["secondqa/second"]["input_tokens"], 24);
    assert_eq!(targets["secondqa/second"]["output_tokens"], 6);
    assert_eq!(targets["primaryqa/first"]["requests"], 1);
    for server in servers {
        server.abort();
    }
}

#[tokio::test]
async fn zstd_codex_bursts_preserve_plain_requests_and_bill_each_turn_once() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let hits = calls.clone();
    let server = tokio::spawn(async move {
        let app=Router::new().fallback(move |req:Request| {
            let hits=hits.clone();
            async move {
                assert!(!req.headers().contains_key("content-encoding"));
                let body=to_bytes(req.into_body(),512*1024).await.unwrap();
                let request:Value=serde_json::from_slice(&body).unwrap();
                assert_eq!(request["model"],"qa");
                hits.fetch_add(1,Ordering::SeqCst);
                Json(json!({"id":"resp_qa","object":"response","status":"completed","model":"qa","output":[],"usage":{"input_tokens":2,"output_tokens":1,"total_tokens":3}}))
            }
        });
        axum::serve(listener, app).await.unwrap();
    });
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "qa",
            "--protocol",
            "openai-responses",
            "--base-url",
            &base,
            "--api-key",
            "synthetic",
            "--models",
            "qa",
        ],
        &[],
    );
    let gw = RunningGateway::start(home.path(), &["--max-request-bytes", "524288"], &[]).await;
    let http = http_client();
    let url = gw.url("/v1/responses");
    let mut expected = 0;
    // Two large, poorly compressible frames nearly exhaust the shared
    // wire budget. The precise number accepted depends on socket scheduling.
    let mut seed = 505_u32;
    let noise: String = (0..470_000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            char::from(b'A' + ((seed >> 24) % 26) as u8)
        })
        .collect();
    let mut refused = 0;
    for concurrency in [2, 4, 8, 16, 1] {
        let start = Arc::new(tokio::sync::Barrier::new(concurrency + 1));
        let mut batch = tokio::task::JoinSet::new();
        for i in 0..=concurrency {
            let size = if i == concurrency {
                16
            } else if i % 2 == 0 {
                34600
            } else {
                413600
            };
            let content = if concurrency == 16 && i < concurrency {
                noise.clone()
            } else {
                "x".repeat(size)
            };
            let body = json!({"model":"qa/qa","input":format!("{concurrency}-{i}-{content}")});
            let req = http.post(&url).header("content-type", "application/json");
            let req = if i == concurrency {
                req.json(&body)
            } else {
                req.header("content-encoding", "zstd")
                    .body(zstd::bulk::compress(&serde_json::to_vec(&body).unwrap(), 1).unwrap())
            };
            let barrier = start.clone();
            batch.spawn(async move {
                barrier.wait().await;
                let response = req.send().await.unwrap();
                if response.status() == StatusCode::SERVICE_UNAVAILABLE {
                    assert!(concurrency == 16 && i < concurrency);
                    assert_eq!(response.headers()["x-should-retry"], "true");
                    assert_eq!(response.headers()["retry-after"], "1");
                    let rejected: Value = response.json().await.unwrap();
                    assert_eq!(rejected["error"]["code"], "request_decoder_busy");
                    return false;
                }
                assert_eq!(response.status(), StatusCode::OK);
                response.bytes().await.unwrap();
                true
            });
        }
        while let Some(done) = batch.join_next().await {
            if done.unwrap() {
                expected += 1;
            } else {
                refused += 1;
            }
        }
    }
    assert_eq!(calls.load(Ordering::SeqCst), expected);
    let status: Value = http
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let local = status["recent_requests"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["reason"] == "request_decoder_busy")
        .count();
    assert_eq!(local, refused);
    let totals = &status["usage_ledger"]["totals"];
    assert_eq!(totals["upstream_attempts"], expected);
    assert_eq!(totals["client_requests"], expected);
    assert_eq!(totals["input_tokens"], expected * 2);
    assert_eq!(totals["output_tokens"], expected);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_connection_test_pins_a_saved_slot_and_accounts_for_one_attempt() {
    use std::sync::atomic::AtomicBool;

    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/gateway", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let limited = Arc::new(AtomicBool::new(false));
    let app = Router::new().fallback({
        let seen = seen.clone();
        let limited = limited.clone();
        move |req: Request| {
            let seen = seen.clone();
            let limited = limited.clone();
            async move {
                let (parts, body) = req.into_parts();
                let body = to_bytes(body, 2048).await.unwrap();
                let payload: Value = serde_json::from_slice(&body).unwrap();
                let slot = match parts.headers.get("authorization").unwrap().as_bytes() {
                    b"Bearer fixture-private-first" => 1,
                    b"Bearer fixture-private-second" => 2,
                    _ => 0,
                };
                seen.lock()
                    .unwrap()
                    .push((slot, parts.uri.path().to_owned(), payload));
                if limited.load(Ordering::Relaxed) {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(json!({
                            "error": "fixture-private-error"
                        })),
                    )
                } else {
                    (
                        StatusCode::OK,
                        Json(json!({
                            "model": "fixture-model",
                            "status": "completed",
                            "output": [{
                                "type": "message", "role": "assistant", "status": "completed",
                                "content": [{"type": "output_text", "text": "fixture-private-output"}],
                            }],
                            "usage": {"input_tokens": 12, "output_tokens": 4}
                        })),
                    )
                }
            }
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "pool",
            "--protocol",
            "openai-responses",
            "--base-url",
            &url,
            "--models",
            "fixture-model",
            "--api-key",
            "fixture-private-first",
            "--api-keys",
            "fixture-private-second",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "price",
            "set",
            "pool/fixture-model",
            "--input",
            "10",
            "--output",
            "20",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "standby",
            "--protocol",
            "openai-responses",
            "--base-url",
            &url,
            "--models",
            "fixture-model",
            "--api-key",
            "fixture-private-backup",
            "--quota-limit",
            "1",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "configured-backup",
            "--models",
            "pool/fixture-model,standby/fixture-model",
        ],
        &[],
    );
    run_ok(
        home.path(),
        &["codex", "group/configured-backup", "--no-wire"],
        &[],
    );
    let cfg = home.path().join(".config/magpie-rust/magpie.json");
    let saved = fs::read(&cfg).unwrap();
    let probe = |name, model, slot, envs: &[(&str, &str)]| {
        run_bin(
            magpie_bin(),
            home.path(),
            &[
                "provider",
                "test",
                name,
                "--model",
                model,
                "--key-slot",
                slot,
            ],
            envs,
        )
    };

    for slot in ["1", "2"] {
        let output = probe("pool", "fixture-model", slot, &[]);
        assert!(output.status.success(), "{:?}", output.status);
        assert!(!String::from_utf8_lossy(&output.stdout).contains("fixture-private"));
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(data["key_slot"].as_u64(), slot.parse().ok());
        assert_eq!(data["ok"], true);
        assert_eq!(data["ledger_persisted"], true);
        assert_eq!(data["usage_estimated"], false);
        assert_eq!(data["input_tokens"], 12);
        assert_eq!(data["output_tokens"], 4);
        assert!((data["cost_usd"].as_f64().unwrap() - 0.0002).abs() < 1e-9);
    }
    limited.store(true, Ordering::Relaxed);
    let output = probe(
        "pool",
        "fixture-model",
        "1",
        &[("MAGPIE_RUST_RETRIES", "4")],
    );
    assert!(!output.status.success());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("fixture-private"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("fixture-private"));
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["status"], 429);
    assert_eq!(result["error"], "rate_limited");
    assert_eq!(result["cost_usd"].as_f64(), Some(0.0));
    assert_eq!(fs::read(&cfg).unwrap(), saved);

    assert!(!probe("pool", "missing-model", "1", &[]).status.success());
    assert!(!probe("pool", "fixture-model", "3", &[]).status.success());
    assert!(
        !probe("missing-provider", "fixture-model", "1", &[])
            .status
            .success()
    );
    assert!(
        !probe(
            "pool",
            "fixture-model",
            "1",
            &[("MAGPIE_RUST_MAX_REQUEST_BYTES", "1")]
        )
        .status
        .success()
    );
    let over_budget = probe("standby", "fixture-model", "1", &[]);
    assert!(!over_budget.status.success());
    assert!(String::from_utf8_lossy(&over_budget.stderr).contains("provider budget"));
    let gateway = RunningGateway::start(home.path(), &[], &[]).await;
    let active = probe("pool", "fixture-model", "1", &[]);
    assert!(!active.status.success());
    assert!(String::from_utf8_lossy(&active.stderr).contains("inactive gateway"));
    #[cfg(windows)]
    {
        let online = run_bin(
            magpie_bin(),
            home.path(),
            &[
                "provider",
                "test",
                "pool",
                "--online",
                "--model",
                "fixture-model",
                "--key-slot",
                "1",
            ],
            &[],
        );
        assert!(!online.status.success());
        assert!(online.stdout.is_empty());
        assert!(String::from_utf8_lossy(&online.stderr).contains("unsupported"));
        let response = http_client()
            .post(gateway.url("/api/provider/test"))
            .json(&json!({"provider":"pool","model":"fixture-model","key_slot":1}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    drop(gateway);

    run_ok(
        home.path(),
        &["provider", "update", "pool", "--enabled", "false"],
        &[],
    );
    assert!(!probe("pool", "fixture-model", "1", &[]).status.success());
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "ambiguous",
            "--protocol",
            "openai-responses",
            "--base-url",
            &url,
            "--models",
            "fixture-model",
            "--api-key",
            "fixture-private-first",
            "--api-keys",
            "env:UNSET_FIXTURE_PROBE_KEY",
        ],
        &[],
    );
    assert!(
        !probe("ambiguous", "fixture-model", "1", &[])
            .status
            .success()
    );

    let hits = seen.lock().unwrap();
    assert_eq!(
        hits.iter().map(|(slot, _, _)| *slot).collect::<Vec<_>>(),
        [1, 2, 1]
    );
    for (_, path, payload) in &*hits {
        assert_eq!(path, "/gateway/v1/responses");
        assert_eq!(payload["model"], "fixture-model");
        assert_eq!(payload["max_output_tokens"], 16);
        assert_eq!(payload["store"], false);
        assert_eq!(payload["stream"], false);
    }
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--offline", "--json"], &[])).unwrap();
    assert_eq!(quota["totals"]["requests"], 3);
    assert_eq!(quota["totals"]["errors"], 1);
    assert_eq!(quota["totals"]["output_tokens"], 8);
    assert_eq!(quota["by_account"]["pool (key1/2)"]["requests"], 2);
    assert_eq!(quota["by_account"]["pool (key2/2)"]["requests"], 1);
    assert_eq!(quota["by_account"]["pool (key1/2)"]["errors"], 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_connection_test_distinguishes_completion_usage_and_model_identity() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let fixture = Arc::new(std::sync::Mutex::new((String::new(), Value::Null)));
    let hits = Arc::new(AtomicUsize::new(0));
    let app = Router::new().fallback({
        let fixture = fixture.clone();
        let hits = hits.clone();
        move |request: Request| {
            let fixture = fixture.clone();
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::Relaxed);
                let (route, payload) = &*fixture.lock().unwrap();
                assert_eq!(request.uri().path(), route);
                Json(payload.clone())
            }
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let ledger = home.path().join(".config/magpie-rust/usage.jsonl");
    let mut expected_hits = 0;

    for (provider, model, snapshot, route, output_key, answer, non_answer, usage) in [
        (
            "anthropic",
            "claude-sonnet-4-5",
            "claude-sonnet-4-5-20250929",
            "/v1/messages",
            "content",
            json!({"type": "message", "role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "fixture-private-answer"}]}),
            json!([{"type": "thinking", "thinking": "fixture-private-reasoning"}, {"type": "text", "text": " "}]),
            json!({"input_tokens": 7, "output_tokens": 4, "cache_read_input_tokens": 3}),
        ),
        (
            "openai",
            "gpt-4o",
            "gpt-4o-2024-08-06",
            "/v1/chat/completions",
            "choices",
            json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "fixture-private-answer"}}]}),
            json!([{"finish_reason": "stop", "message": {"role": "assistant", "content": " ", "tool_calls": [{"type": "function"}]}}]),
            json!({"prompt_tokens": 10, "completion_tokens": 4, "prompt_tokens_details": {"cached_tokens": 3}}),
        ),
        (
            "openai-responses",
            "gpt-4.1",
            "gpt-4.1-2025-04-14",
            "/v1/responses",
            "output",
            json!({"status": "completed", "output": [{"type": "message", "role": "assistant", "status": "completed", "content": [{"type": "output_text", "text": "fixture-private-answer"}]}]}),
            json!([{"type": "reasoning"}, {"type": "function_call"}, {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": " "}]}]),
            json!({"input_tokens": 10, "output_tokens": 4, "input_tokens_details": {"cached_tokens": 3}}),
        ),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                provider,
                "--protocol",
                provider,
                "--base-url",
                &url,
                "--models",
                model,
                "--api-key",
                "fixture-private-key",
            ],
            &[],
        );
        for priced_model in [model, snapshot] {
            run_ok(
                home.path(),
                &[
                    "price",
                    "set",
                    &format!("{provider}/{priced_model}"),
                    "--input",
                    "10",
                    "--output",
                    "20",
                ],
                &[],
            );
        }
        for case in [
            "exact",
            "empty",
            "non_answer",
            "failed",
            "incomplete",
            "wrong",
            "missing",
            "alias",
            "no_usage",
            "partial_usage",
            "total_only",
        ] {
            let mut response = answer.clone();
            response["model"] = json!(model);
            response["usage"] = usage.clone();
            match case {
                "empty" => response[output_key] = json!([]),
                "non_answer" => response[output_key] = non_answer.clone(),
                "failed" => response["status"] = json!("failed"),
                "incomplete" => match provider {
                    "anthropic" => response["stop_reason"] = json!("max_tokens"),
                    "openai" => response["choices"][0]["finish_reason"] = json!("length"),
                    _ => response["status"] = json!("incomplete"),
                },
                "wrong" => response["model"] = json!("fixture-private-other-model"),
                "missing" => {
                    response.as_object_mut().unwrap().remove("model");
                }
                "alias" => response["model"] = json!(format!("{provider}/{snapshot}")),
                "no_usage" => {
                    response.as_object_mut().unwrap().remove("usage");
                }
                "partial_usage" => response["usage"] = json!({"output_tokens": 4}),
                "total_only" => response["usage"] = json!({"total_tokens": 14}),
                _ => {}
            }
            *fixture.lock().unwrap() = (route.into(), response);
            let output = run_bin(
                magpie_bin(),
                home.path(),
                &[
                    "provider",
                    "test",
                    provider,
                    "--model",
                    model,
                    "--key-slot",
                    "1",
                ],
                &[],
            );
            let label = format!("{provider} {case}");
            let completed = !matches!(case, "empty" | "non_answer" | "failed" | "incomplete");
            let verified = !matches!(case, "wrong" | "missing");
            let complete_usage = !matches!(case, "no_usage" | "partial_usage" | "total_only");
            let priced = verified && complete_usage;
            let ok = completed && verified;
            assert_eq!(output.status.success(), ok, "{label}");
            for stream in [&output.stdout, &output.stderr] {
                assert!(
                    !String::from_utf8_lossy(stream).contains("fixture-private"),
                    "{label}"
                );
            }
            let data: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(data["ok"], ok, "{label}");
            assert_eq!(data["connected"], true, "{label}");
            assert_eq!(data["status"], 200, "{label}");
            assert_eq!(data["completed"], completed, "{label}");
            assert_eq!(data["usage_reported"], case != "no_usage", "{label}");
            assert_eq!(data["usage_complete"], complete_usage, "{label}");
            assert_eq!(data["model_verified"], verified, "{label}");
            assert_eq!(
                data["model_status"],
                match case {
                    "alias" => "recognized_alias",
                    "wrong" => "mismatch",
                    "missing" => "missing",
                    _ => "exact",
                },
                "{label}"
            );
            assert_eq!(data["priced"], priced, "{label}");
            assert_eq!(data["cost_usd"].is_number(), priced, "{label}");
            let input = if complete_usage { 10 } else { 0 };
            let output = if matches!(case, "no_usage" | "total_only") {
                0
            } else {
                4
            };
            let cache_read = if complete_usage { 3 } else { 0 };
            assert_eq!(data["input_tokens"], input, "{label}");
            assert_eq!(data["output_tokens"], output, "{label}");
            assert_eq!(data["cache_read_tokens"], cache_read, "{label}");
            assert_eq!(data["usage_estimated"], false, "{label}");
            let reported_total = (case == "total_only").then_some(14);
            assert_eq!(
                data["reported_total_tokens"],
                json!(reported_total),
                "{label}"
            );

            expected_hits += 1;
            assert_eq!(hits.load(Ordering::Relaxed), expected_hits, "{label}");
            let contents = fs::read_to_string(&ledger).unwrap();
            let mut events = contents.lines();
            let event: Value = serde_json::from_str(events.next_back().unwrap()).unwrap();
            assert_eq!(events.count() + 1, expected_hits, "{label}");
            assert_eq!(event["failed"], !ok, "{label}");
            assert_eq!(event["model"], data["verified_model"], "{label}");
            assert_eq!(event["request_model"], model, "{label}");
            assert_eq!(event["input_tokens"], input, "{label}");
            assert_eq!(event["output_tokens"], output, "{label}");
            assert_eq!(event["cache_read_tokens"], cache_read, "{label}");
            assert_eq!(event["estimated"], false, "{label}");
            assert_eq!(
                event["reported_total_tokens"],
                json!(reported_total),
                "{label}"
            );
            if verified && complete_usage {
                assert_eq!(event["priced"], true, "{label}");
                assert!(event["cost_usd"].as_f64().unwrap() > 0.0, "{label}");
            } else if case != "no_usage" {
                assert_eq!(event["priced"], false, "{label}");
                assert_eq!(event["cost_usd"], 0.0, "{label}");
            }
        }
    }
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--offline", "--json"], &[])).unwrap();
    assert_eq!(quota["totals"]["unpriced_requests"], 12);
    server.abort();
}

#[tokio::test]
async fn claude_direct_tool_history_reaches_backup_during_primary_cooldown() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let primary = Arc::new(AtomicUsize::new(0));
    let backup = Arc::new(AtomicUsize::new(0));
    let (a, b) = (primary.clone(), backup.clone());
    let app=Router::new().fallback(move |req:Request|{
        let (a,b)=(a.clone(),b.clone());
        async move {
            if req.uri().path()=="/v1/messages" {
                a.fetch_add(1,Ordering::SeqCst);
                return (StatusCode::TOO_MANY_REQUESTS,[("retry-after","900")],Json(json!({"error":{"type":"rate_limit_error"}}))).into_response();
            }
            assert_eq!(req.uri().path(),"/v1/responses");
            let body:Value=serde_json::from_slice(&to_bytes(req.into_body(),65536).await.unwrap()).unwrap();
            assert_eq!(body["model"],"sol");
            if b.fetch_add(1,Ordering::SeqCst)>0 {
                let inputs=body["input"].as_array().unwrap();
                let call=inputs.iter().find(|x|x["type"]=="function_call").unwrap();
                assert_eq!(call["call_id"],"call_qa");
                assert_eq!(call["name"],"lookup");
                assert!(!call.to_string().contains("caller"));
                assert_eq!(serde_json::from_str::<Value>(call["arguments"].as_str().unwrap()).unwrap(),json!({"x":7}));
                assert!(inputs.iter().any(|x|x["type"]=="function_call_output" && x["call_id"]=="call_qa"));
            }
            Json(json!({"id":"resp_qa","object":"response","status":"completed","model":"sol",
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"ok"}]}],
                "usage":{"input_tokens":3,"output_tokens":2}})).into_response()
        }
    });
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (name, proto, model) in [
        ("first", "anthropic", "opus"),
        ("second", "openai-responses", "sol"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                proto,
                "--base-url",
                &url,
                "--api-key",
                "fixture",
                "--models",
                model,
            ],
            &[],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "mixed",
            "models=first/opus,second/sol",
            "routing=failover",
        ],
        &[],
    );
    let gw = RunningGateway::start(home.path(), &["--duplicate-window-ms", "0"], &[]).await;
    let http = http_client();
    let send = |body: &Value| {
        http.post(gw.url("/v1/messages?beta=true"))
            .json(body)
            .send()
    };
    let mut body = json!({"model":"group/mixed","max_tokens":32,"messages":[{"role":"user","content":"check"}]});
    let warm = send(&body).await.unwrap();
    assert_eq!(warm.status(), 200);
    warm.bytes().await.unwrap();
    body["messages"].as_array_mut().unwrap().extend([
        json!({"role":"assistant","content":[{"type":"tool_use","id":"call_qa","name":"lookup","input":{"x":7},"caller":{"type":"direct"}}]}),
        json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call_qa","content":"ok"}]})
    ]);
    let resumed = send(&body).await.unwrap();
    assert_eq!(resumed.status(), 200);
    assert_eq!(resumed.headers()["x-magpie-provider"], "second");
    assert_eq!(
        resumed.json::<Value>().await.unwrap()["content"][0]["text"],
        "ok"
    );
    body["messages"][1]["content"][0]["caller"] = json!({"type":"direct","extra":"private"});
    let denied = send(&body).await.unwrap();
    assert_eq!(denied.status(), 429);
    assert!(denied.headers().contains_key("retry-after"));
    let error = denied.json::<Value>().await.unwrap();
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unsupported_messages_content")
    );
    assert!(!error.to_string().contains("private"));
    assert_eq!(primary.load(Ordering::SeqCst), 1);
    assert_eq!(backup.load(Ordering::SeqCst), 2);
    let status: Value = http
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ledger = &status["usage_ledger"];
    assert_eq!(ledger["totals"]["upstream_attempts"], 3);
    assert_eq!(ledger["totals"]["client_requests"], 2);
    assert_eq!(ledger["totals"]["status_429"], 1);
    assert_eq!(ledger["by_provider"]["first"]["upstream_attempts"], 1);
    assert_eq!(ledger["by_provider"]["second"]["upstream_attempts"], 2);
    task.abort();
}

// The service can read a whole POST and then disappear without returning a status.
// TCP health probes connect with no payload and must not count as attempts.
#[tokio::test]
async fn lost_headers_respect_group_replay_permission_and_count_actual_sends() {
    use tokio::io::AsyncReadExt;
    let primary = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", primary.local_addr().unwrap());
    let received = Arc::new(AtomicUsize::new(0));
    let hits = received.clone();
    let disconnect = tokio::spawn(async move {
        loop {
            let (socket, _) = primary.accept().await.unwrap();
            let mut input = BufReader::new(socket);
            let mut size = None;
            let mut line = String::new();
            loop {
                line.clear();
                if input.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some(len) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    size = Some(len.trim().parse::<usize>().unwrap());
                }
            }
            if let Some(size) = size {
                let mut bytes = vec![0; size];
                input.read_exact(&mut bytes).await.unwrap();
                assert_eq!(
                    serde_json::from_slice::<Value>(&bytes).unwrap()["model"],
                    "main"
                );
                hits.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let backup = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let backup_url = format!("http://{}", backup.local_addr().unwrap());
    let forwarded = Arc::new(AtomicUsize::new(0));
    let count = forwarded.clone();
    let service = tokio::spawn(async move {
        let app = Router::new().fallback(move |req: Request| {
            count.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(req.headers()["x-api-key"], "mock-b");
                let message: Value = serde_json::from_slice(&to_bytes(req.into_body(), 4096).await.unwrap()).unwrap();
                assert_eq!(message["model"], "alt");
                Json(json!({"id":"msg_b","type":"message","role":"assistant","model":"alt",
                    "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":1}}))
            }
        });
        axum::serve(backup, app).await.unwrap();
    });
    let client = http_client();
    let mut backups = 0;
    for (index, (flags, key, switch)) in [
        (&[][..], None, false),
        (&[][..], Some("turn"), false),
        (&["--shared-idempotency"][..], None, false),
        (&["--shared-idempotency"][..], Some("turn"), true),
        (&["--failover-on-5xx"][..], None, true),
    ]
    .into_iter()
    .enumerate()
    {
        let home = tempfile::tempdir().unwrap();
        for (name, base, token) in [("one", &url, "mock-a"), ("two", &backup_url, "mock-b")] {
            run_ok(
                home.path(),
                &[
                    "provider",
                    "add",
                    name,
                    "--protocol",
                    "anthropic",
                    "--base-url",
                    base,
                    "--api-key",
                    token,
                ],
                &[],
            );
        }
        run_ok(
            home.path(),
            &[
                "group",
                "add",
                "pair",
                "models=one/main,two/alt",
                "routing=failover",
            ],
            &[],
        );
        let gw = RunningGateway::start(home.path(), flags, &[]).await;
        let mut req = client.post(gw.url("/v1/messages")).json(&json!({
            "model":"group/pair","max_tokens":32,"messages":[{"role":"user","content":"check"}]
        }));
        if let Some(key) = key {
            req = req.header("idempotency-key", key);
        }
        let res = req.timeout(Duration::from_secs(5)).send().await.unwrap();
        if switch {
            assert_eq!(res.status(), 200);
            assert_eq!(
                res.headers()["x-magpie-failover-reason"],
                "disconnect_before_headers"
            );
            assert_eq!(
                res.json::<Value>().await.unwrap()["content"][0]["text"],
                "ok"
            );
            backups += 1;
        } else {
            assert_eq!(res.status(), 502);
            assert_eq!(res.headers()["x-should-retry"], "false");
            assert_eq!(
                res.headers()["x-magpie-failover-skipped"],
                "disconnect_before_headers:requires_replay_permission"
            );
            let body = res.text().await.unwrap();
            assert!(body.contains("upstream_disconnected_before_headers"));
            assert!(!body.contains("mock-a") && !body.contains(&url));
        }
        assert_eq!(received.load(Ordering::SeqCst), index + 1);
        assert_eq!(forwarded.load(Ordering::SeqCst), backups);
        let status = client
            .get(gw.url("/api/status"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let totals = &status["usage_ledger"]["totals"];
        assert_eq!(totals["upstream_attempts"], if switch { 2 } else { 1 });
        assert_eq!(totals["failovers"], u64::from(switch));
        assert_eq!(totals["client_requests"], 1);
    }
    disconnect.abort();
    service.abort();
}

#[tokio::test]
async fn group_prunes_cooled_keys_before_trying_the_next_model() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = trace.clone();
    let app = Router::new().fallback(move |req: Request| {
        let captured = captured.clone();
        async move {
            let key = req.headers()["x-api-key"].to_str().unwrap().to_owned();
            let body: Value = serde_json::from_slice(&to_bytes(req.into_body(),4096).await.unwrap()).unwrap();
            let model = body["model"].as_str().unwrap();
            captured.lock().unwrap().push(format!("{key}/{model}"));
            if model == "limited" && key == "first" {
                let kind = body["messages"][0]["content"].as_str().unwrap();
                if kind == "billed" || kind == "foreign" {
                    let usage = if kind == "billed" {
                        json!({"input_tokens":13,"output_tokens":1,"cache_read_input_tokens":20,"cache_creation_input_tokens":90000})
                    } else {
                        json!({"prompt_tokens":800,"completion_tokens":30})
                    };
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after","120")],
                        Json(json!({"error":{"message":"quota reached"},"usage":usage}))).into_response();
                }
                if kind == "rate" {
                    return (StatusCode::TOO_MANY_REQUESTS,[("retry-after","120")], Json(json!({"error":{"message":"quota reached"}}))).into_response();
                }
                let msg = match kind {
                    "model" => "Budget exceeded for limited",
                    "params" => "invalid max_tokens parameter",
                    _ => "Budget has been exceeded for this account",
                };
                return (StatusCode::UNPROCESSABLE_ENTITY,Json(json!({"error":{"message":msg}}))).into_response();
            }
            Json(json!({"type":"message","role":"assistant","id":"msg","model":model,
                "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":4,"output_tokens":2}})).into_response()
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (kind, expected) in [
        ("account", vec!["first/limited", "backup/final"]),
        ("billed", vec!["first/limited", "backup/final"]),
        ("foreign", vec!["first/limited", "backup/final"]),
        ("rate", vec!["first/limited", "backup/final"]),
        ("model", vec!["first/limited", "first/other"]),
        ("extra-key", vec!["first/limited", "second/limited"]),
        ("params", vec!["first/limited"]),
        ("no-backup", vec!["first/limited"]),
    ] {
        let home = tempfile::tempdir().unwrap();
        let mut args = vec![
            "provider",
            "add",
            "one",
            "--protocol",
            "anthropic",
            "--base-url",
            &url,
            "--api-key",
            "first",
            "--models",
            "limited,other",
        ];
        if kind == "extra-key" {
            args.extend(["--api-keys", "second"]);
        }
        run_ok(home.path(), &args, &[]);
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                "two",
                "--protocol",
                "anthropic",
                "--base-url",
                &url,
                "--api-key",
                "backup",
                "--models",
                "final",
            ],
            &[],
        );
        let members = if kind == "no-backup" {
            "models=one/limited,one/other"
        } else {
            "models=one/limited,one/other,two/final"
        };
        run_ok(
            home.path(),
            &["group", "add", "team", members, "routing=failover"],
            &[],
        );
        let gw = RunningGateway::start(home.path(), &[], &[]).await;
        let http = http_client();
        let response = http
            .post(gw.url("/v1/messages"))
            .json(&json!({
                "model":"group/team","max_tokens":32,"messages":[{"role":"user","content":kind}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16(),
            if expected.len() == 1 { 422 } else { 200 },
            "{kind}"
        );
        let _ = response.bytes().await.unwrap();
        assert_eq!(
            std::mem::take(&mut *trace.lock().unwrap()),
            expected,
            "{kind}"
        );
        let status = http
            .get(gw.url("/api/status"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let totals = &status["usage_ledger"]["totals"];
        if matches!(kind, "billed" | "foreign" | "rate") {
            let failed = &status["usage_ledger"]["by_provider"]["one"];
            let billed = kind == "billed";
            assert_eq!(failed["status_429"], 1);
            assert_eq!(failed["errors"], 1);
            assert_eq!(failed["input_tokens"], if billed { 90033 } else { 0 });
            assert_eq!(failed["output_tokens"], u64::from(billed));
            assert_eq!(failed["cache_read_tokens"], if billed { 20 } else { 0 });
            assert_eq!(failed["cache_write_tokens"], if billed { 90000 } else { 0 });
            assert_eq!(totals["success"], 1);
            assert_eq!(totals["input_tokens"], if billed { 90037 } else { 4 });
            assert_eq!(totals["output_tokens"], if billed { 3 } else { 2 });
        }
        assert_eq!(totals["client_requests"], 1);
        assert_eq!(totals["upstream_attempts"], expected.len());
        assert_eq!(totals["failovers"], expected.len() - 1);
    }
    server.abort();
}

#[tokio::test]
async fn concurrent_final_errors_and_success_stream_charge_each_attempt_once() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let gate = Arc::new(tokio::sync::Barrier::new(4));
    let app = Router::new().fallback(move |Json(body): Json<Value>| {
        let gate = gate.clone();
        async move {
            gate.wait().await;
            match body["model"].as_str().unwrap() {
                "ok" => ([("content-type", "text/event-stream")], concat!(
                    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"usage\":{\"input_tokens\":3}}}\n\n",
                    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\n",
                    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
                )).into_response(),
                "billed" => (StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after","3"), ("x-usage-input-tokens","11"), ("x-usage-output-tokens","1")],
                    Json(json!({"error":"limited","usage":{"input_tokens":6,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}))).into_response(),
                "bridge" => (StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({"error":"limited","usage":{"input_tokens":7,"input_tokens_details":{"cached_tokens":4}}}))).into_response(),
                _ => (StatusCode::TOO_MANY_REQUESTS, Json(json!({"error":"limited"}))).into_response(),
            }
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let models = ["ok", "billed", "bridge", "missing"];
    for model in models {
        let protocol = if model == "bridge" {
            "openai-responses"
        } else {
            "anthropic"
        };
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                model,
                "--protocol",
                protocol,
                "--base-url",
                &base,
                "--api-key",
                "fixture",
                "--models",
                model,
            ],
            &[],
        );
        run_ok(
            home.path(),
            &[
                "group",
                "add",
                model,
                &format!("models={model}/{model}"),
                "routing=failover",
            ],
            &[],
        );
    }
    let gateway = RunningGateway::start(home.path(), &[], &[]).await;
    let http = http_client();
    let requests = models.map(|model| {
        let request = http.post(gateway.url("/v1/messages")).json(&json!({
            "model":format!("group/{model}"),"stream":model == "ok","max_tokens":16,
            "messages":[{"role":"user","content":model}]
        }));
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(
                response.status().as_u16(),
                if model == "ok" { 200 } else { 429 },
                "{model}"
            );
            if model == "billed" {
                assert_eq!(response.headers()["retry-after"], "3");
            }
            let text = response.text().await.unwrap();
            if model == "ok" {
                assert!(text.contains("message_stop"));
            } else if model == "billed" {
                assert_eq!(
                    serde_json::from_str::<Value>(&text).unwrap()["error"],
                    "limited"
                );
            }
        }
    });
    timeout(
        Duration::from_secs(10),
        futures_util::future::join_all(requests),
    )
    .await
    .unwrap();
    let quota = http
        .get(gateway.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let totals = &quota["totals"];
    assert_eq!(totals["client_requests"], 4);
    assert_eq!(totals["upstream_attempts"], 4);
    assert_eq!(totals["failovers"], 0);
    assert_eq!(totals["status_429"], 3);
    assert_eq!(totals["success"], 1);
    assert_eq!(totals["estimated_requests"], 0);
    assert_eq!(totals["input_tokens"], 21);
    assert_eq!(totals["output_tokens"], 3);
    assert_eq!(totals["cache_read_tokens"], 7);
    assert_eq!(totals["cache_write_tokens"], 2);
    for (model, input) in models.into_iter().zip([3, 11, 7, 0]) {
        assert_eq!(
            quota["by_provider"][model]["input_tokens"], input,
            "{model}"
        );
    }
    server.abort();
}

async fn edge_pair(home: &Path, app: Router) -> (RunningGateway, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for name in ["first", "backup"] {
        run_ok(
            home,
            &[
                "provider",
                "add",
                name,
                "--protocol",
                "anthropic",
                "--base-url",
                &url,
                "--api-key",
                name,
            ],
            &[],
        );
    }
    run_ok(
        home,
        &[
            "group",
            "add",
            "pair",
            "models=first/main,backup/alt",
            "routing=failover",
        ],
        &[],
    );
    (
        RunningGateway::start(home, &["--failover-on-5xx"], &[]).await,
        server,
    )
}

#[tokio::test]
async fn edge_model_429_zero_and_short_wait_skip_primary() {
    for wait in ["0", "5"] {
        let home = tempfile::tempdir().unwrap();
        let primary = Arc::new(AtomicUsize::new(0));
        let hits = primary.clone();
        let app = Router::new().fallback(move |req: Request| {
            let hits = hits.clone();
            async move {
                if req.headers()["x-api-key"] == "first" {
                    hits.fetch_add(1, Ordering::SeqCst);
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after",wait)],
                        Json(json!({"error":{"message":"Rate limit reached for main"}}))).into_response();
                }
                Json(json!({"type":"message","role":"assistant","model":"alt","content":[{"type":"text","text":"ok"}]})).into_response()
            }
        });
        let (gw, server) = edge_pair(home.path(), app).await;
        let client = http_client();
        for _ in 0..2 {
            let res = client.post(gw.url("/v1/messages")).json(&json!({
                "model":"group/pair","max_tokens":32,"messages":[{"role":"user","content":"check"}]
            })).send().await.unwrap();
            assert_eq!(res.status(), 200);
            assert_eq!(
                res.json::<Value>().await.unwrap()["content"][0]["text"],
                "ok"
            );
        }
        assert_eq!(primary.load(Ordering::SeqCst), 1);
        let status = client
            .get(gw.url("/api/status"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let cds = status["cooldowns"].as_array().unwrap();
        assert_eq!(cds.len(), 1);
        assert_eq!(cds[0]["model"], "main");
        assert_eq!(cds[0]["retry_after_seconds"], 60);
        server.abort();
    }
}

#[tokio::test]
async fn edge_large_tool_results_survive_concurrent_html_and_empty_failovers() {
    let home = tempfile::tempdir().unwrap();
    let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = trace.clone();
    let barrier = Arc::new(tokio::sync::Barrier::new(3));
    let app = Router::new().fallback(move |req: Request| {
        let seen = seen.clone();
        let barrier = barrier.clone();
        async move {
            let key = req.headers()["x-api-key"].to_str().unwrap().to_owned();
            let bytes = to_bytes(req.into_body(), 9 << 20).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            let result = &body["messages"][1]["content"][0];
            let id = result["tool_use_id"].as_str().unwrap();
            let data = result["content"].as_str().unwrap();
            let prefix = data.strip_suffix(&format!("工具结果结束-{id}")).unwrap();
            assert_eq!(prefix.len(), 4 << 20);
            assert!(prefix.bytes().all(|b| b == b'x'));
            seen.lock().unwrap().push(format!("{key}/{id}"));
            if key == "first" {
                assert_eq!(body["model"], "main");
                barrier.wait().await;
                return match id {
                    "empty" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                    "html" => (StatusCode::BAD_GATEWAY, axum::response::Html("<html>网关错误</html>")).into_response(),
                    _ => (StatusCode::SERVICE_UNAVAILABLE, axum::response::Html("<html>busy</html>")).into_response(),
                };
            }
            assert_eq!(body["model"], "alt");
            Json(json!({"type":"message","role":"assistant","model":"alt","content":[{"type":"text","text":id}],
                "stop_reason":"end_turn","usage":{"input_tokens":3,"output_tokens":1}})).into_response()
        }
    });
    let (gw, server) = edge_pair(home.path(), app).await;
    let client = http_client();
    let send = |id: &'static str| {
        let req = client.post(gw.url("/v1/messages")).json(&json!({
            "model":"group/pair","max_tokens":32,"messages":[
                {"role":"assistant","content":[{"type":"tool_use","id":id,"name":"read","input":{}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":format!("{}工具结果结束-{id}", "x".repeat(4 << 20))}]}
            ]
        }));
        async move {
            let res = req.timeout(Duration::from_secs(30)).send().await.unwrap();
            assert_eq!(res.status(), 200);
            assert_eq!(
                res.headers()["x-magpie-failover-reason"],
                if id == "html" { "http_502" } else { "http_503" }
            );
            assert_eq!(res.json::<Value>().await.unwrap()["content"][0]["text"], id);
        }
    };
    tokio::join!(send("html"), send("empty"), send("busy"));
    let mut actual = trace.lock().unwrap().clone();
    actual.sort();
    assert_eq!(
        actual,
        [
            "backup/busy",
            "backup/empty",
            "backup/html",
            "first/busy",
            "first/empty",
            "first/html"
        ]
    );
    let quota = client
        .get(gw.url("/api/quota"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let totals = &quota["totals"];
    assert_eq!(totals["client_requests"], 3);
    assert_eq!(totals["requests"], 6);
    assert_eq!(totals["upstream_attempts"], 6);
    assert_eq!(totals["errors"], 3);
    assert_eq!(totals["success"], 3);
    assert_eq!(totals["failovers"], 3);
    assert_eq!(quota["by_provider"]["first"]["errors"], 3);
    assert_eq!(quota["by_provider"]["backup"]["success"], 3);
    server.abort();
}
