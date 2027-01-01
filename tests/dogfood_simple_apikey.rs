use std::{
    net::TcpListener as StdTcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Json, Router, body::to_bytes, extract::Request, http::StatusCode, routing::post};
use serde_json::{Value, json};
use tokio::net::TcpListener;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_cli(home: &Path, args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(bin());
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .arg("--home")
        .arg(home)
        .args(args);
    // Windows Winsock expands %SystemRoot% when opening sockets.
    #[cfg(windows)]
    for key in ["SystemRoot", "windir", "SystemDrive", "TEMP", "TMP"] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn magpie-rust")
}

async fn run_cli_async(
    home: PathBuf,
    args: Vec<String>,
    envs: Vec<(String, String)>,
) -> std::process::Output {
    tokio::task::spawn_blocking(move || {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let env_refs: Vec<(&str, &str)> =
            envs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        run_cli(&home, &arg_refs, &env_refs)
    })
    .await
    .expect("join blocking cli")
}

#[test]
fn provider_add_presets_autofill_default_models_and_strip_trailing_v1_safely() {
    let home = tempfile::tempdir().unwrap();

    // 1) Preset without --models gets its default model (e.g., deepseek -> deepseek-chat).
    let out = run_cli(
        home.path(),
        &["provider", "add", "deepseek", "--api-key", "sk-ds-test-1"],
        &[],
    );
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let show = run_cli(
        home.path(),
        &["provider", "show", "deepseek", "--json"],
        &[],
    );
    assert!(show.status.success());
    let ds: Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(ds["base_url"], "https://api.deepseek.com");
    assert_eq!(ds["models"], json!(["deepseek-chat"]));

    // 2) Bare `magpie-rust claude deepseek --no-wire` resolves to deepseek/deepseek-chat automatically.
    let bind = run_cli(home.path(), &["claude", "deepseek", "--no-wire"], &[]);
    assert!(
        bind.status.success(),
        "bind failed: {}",
        String::from_utf8_lossy(&bind.stderr)
    );
    let route = run_cli(home.path(), &["claude"], &[]);
    assert!(
        String::from_utf8_lossy(&route.stdout).contains("deepseek/deepseek-chat"),
        "route: {}",
        String::from_utf8_lossy(&route.stdout)
    );

    // 3) All 4 new domestic presets + fixed gemini/glm presets exist and stay <= 12 total.
    for (name, expected_url) in [
        (
            "gemini",
            "https://generativelanguage.googleapis.com/v1beta/openai",
        ),
        ("glm", "https://open.bigmodel.cn/api/paas/v4"),
        ("minimax", "https://api.minimaxi.com"),
        ("qwen", "https://dashscope.aliyuncs.com/compatible-mode"),
        ("siliconflow", "https://api.siliconflow.cn"),
        ("volcengine", "https://ark.cn-beijing.volces.com/api/v3"),
    ] {
        let add = run_cli(
            home.path(),
            &["provider", "add", name, "--api-key", "sk-preset-123"],
            &[],
        );
        assert!(
            add.status.success(),
            "preset {name} failed: {}",
            String::from_utf8_lossy(&add.stderr)
        );
        let show = run_cli(home.path(), &["provider", "show", name, "--json"], &[]);
        let val: Value = serde_json::from_slice(&show.stdout).unwrap();
        assert_eq!(val["base_url"], expected_url, "preset={name}");
        assert!(
            !val["models"].as_array().unwrap().is_empty(),
            "preset {name} must auto-fill a default model"
        );
    }

    // 4) Auto-strip trailing /v1 and /v1/, while preserving /v1beta/openai and /api/paas/v4.
    let cases = [
        (
            "relay1",
            "https://relay.example.com/v1",
            "https://relay.example.com",
        ),
        (
            "relay2",
            "https://relay.example.com/v1/",
            "https://relay.example.com",
        ),
        (
            "relay3",
            "https://relay.example.com/openai/v1/",
            "https://relay.example.com/openai",
        ),
        (
            "keep-v1beta",
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "https://generativelanguage.googleapis.com/v1beta/openai",
        ),
        (
            "keep-v4",
            "https://open.bigmodel.cn/api/paas/v4",
            "https://open.bigmodel.cn/api/paas/v4",
        ),
    ];
    for (name, raw_url, expected_url) in cases {
        let add = run_cli(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--base-url",
                raw_url,
                "--api-key",
                "sk-relay-test",
            ],
            &[],
        );
        assert!(
            add.status.success(),
            "case {name} ({raw_url}) failed: {}",
            String::from_utf8_lossy(&add.stderr)
        );
        let show = run_cli(home.path(), &["provider", "show", name, "--json"], &[]);
        let val: Value = serde_json::from_slice(&show.stdout).unwrap();
        assert_eq!(val["base_url"], expected_url, "case={name}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_test_supports_api_key_env_and_explicit_model_without_key_leak() {
    let home = tempfile::tempdir().unwrap();
    let secret = "sk-env-secret-probe-never-print-888";
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request| async move {
            let (parts, body) = req.into_parts();
            let _ = to_bytes(body, 64 * 1024).await;
            let auth = parts
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            if auth != format!("Bearer {secret}") {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error": {"message": "bad key"}})),
                );
            }
            (
                StatusCode::OK,
                Json(json!({
                    "id": "chatcmpl_env_test",
                    "object": "chat.completion",
                    "model": "gpt-4o-mini",
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 6, "completion_tokens": 2}
                })),
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // Custom provider with --api-key-env and NO --models list, plus trailing /v1.
    let base_url = format!("http://{addr}/v1");
    let add = run_cli_async(
        home.path().to_path_buf(),
        vec![
            "provider".into(),
            "add".into(),
            "env-relay".into(),
            "--protocol".into(),
            "openai".into(),
            "--base-url".into(),
            base_url,
            "--api-key-env".into(),
            "CUSTOM_RELAY_KEY".into(),
        ],
        vec![],
    )
    .await;
    assert!(
        add.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );

    // Passing --model works even though provider had empty models list, and resolves CUSTOM_RELAY_KEY!
    let test_out = run_cli_async(
        home.path().to_path_buf(),
        vec![
            "provider".into(),
            "test".into(),
            "env-relay".into(),
            "--model".into(),
            "gpt-4o-mini".into(),
            "--json".into(),
        ],
        vec![("CUSTOM_RELAY_KEY".into(), secret.into())],
    )
    .await;
    server.abort();

    let stdout = String::from_utf8_lossy(&test_out.stdout);
    let stderr = String::from_utf8_lossy(&test_out.stderr);
    assert!(
        test_out.status.success(),
        "provider test failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(!stdout.contains(secret), "secret leaked in stdout!");
    assert!(!stderr.contains(secret), "secret leaked in stderr!");

    let report: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["ok"], true);
    assert_eq!(report["status"], 200);
    assert_eq!(report["provider"], "env-relay");
    assert_eq!(report["model"], "gpt-4o-mini");
    assert!(report["latency_ms"].is_u64());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn versioned_presets_hit_exact_paths_without_double_v1_in_probe_and_gateway() {
    let home = tempfile::tempdir().unwrap();
    let seen_paths = Arc::new(Mutex::new(Vec::<String>::new()));

    let make_handler = |expected_path: &'static str, seen: Arc<Mutex<Vec<String>>>| {
        post(move |req: Request| {
            let seen = Arc::clone(&seen);
            async move {
                let (parts, body) = req.into_parts();
                let bytes = to_bytes(body, 64 * 1024).await.unwrap_or_default();
                let payload: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                let model = payload["model"].as_str().unwrap_or("unknown").to_owned();
                seen.lock().unwrap().push(parts.uri.path().to_owned());
                assert_eq!(parts.uri.path(), expected_path);
                Json(json!({
                    "id": "chatcmpl_strict_path",
                    "object": "chat.completion",
                    "model": model,
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "OK"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 5, "completion_tokens": 2}
                }))
            }
        })
    };

    // Strict router: ONLY these 5 exact paths return 200; any double-/v1 path returns 404.
    let app = Router::new()
        .route(
            "/v1beta/openai/chat/completions",
            make_handler("/v1beta/openai/chat/completions", Arc::clone(&seen_paths)),
        )
        .route(
            "/api/paas/v4/chat/completions",
            make_handler("/api/paas/v4/chat/completions", Arc::clone(&seen_paths)),
        )
        .route(
            "/api/v3/chat/completions",
            make_handler("/api/v3/chat/completions", Arc::clone(&seen_paths)),
        )
        .route(
            "/compatible-mode/v1/chat/completions",
            make_handler(
                "/compatible-mode/v1/chat/completions",
                Arc::clone(&seen_paths),
            ),
        )
        .route(
            "/v1/chat/completions",
            make_handler("/v1/chat/completions", Arc::clone(&seen_paths)),
        )
        .fallback(|req: Request| async move {
            let path = req.uri().path().to_owned();
            let _ = to_bytes(req.into_body(), 64 * 1024).await;
            (
                StatusCode::NOT_FOUND,
                Json(json!({"error": {"message": format!("unexpected path {path}")}})),
            )
        });

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let cases = [
        (
            "gemini",
            format!("http://{addr}/v1beta/openai"),
            "gemini-2.5-pro",
            "/v1beta/openai/chat/completions",
        ),
        (
            "glm",
            format!("http://{addr}/api/paas/v4"),
            "glm-5",
            "/api/paas/v4/chat/completions",
        ),
        (
            "volcengine",
            format!("http://{addr}/api/v3"),
            "doubao-1-5-pro-32k",
            "/api/v3/chat/completions",
        ),
        (
            "qwen",
            format!("http://{addr}/compatible-mode"),
            "qwen-plus",
            "/compatible-mode/v1/chat/completions",
        ),
        (
            "deepseek",
            format!("http://{addr}"),
            "deepseek-chat",
            "/v1/chat/completions",
        ),
    ];

    // 1) Verify offline `provider test` hits the exact 5 paths with 200 OK.
    for (name, base_url, model, expected_path) in &cases {
        let add = run_cli_async(
            home.path().to_path_buf(),
            vec![
                "provider".into(),
                "add".into(),
                (*name).into(),
                "--protocol".into(),
                "openai".into(),
                "--base-url".into(),
                base_url.clone(),
                "--api-key".into(),
                "sk-strict-path-key".into(),
            ],
            vec![],
        )
        .await;
        assert!(
            add.status.success(),
            "add {name} failed: {}",
            String::from_utf8_lossy(&add.stderr)
        );

        let probe = run_cli_async(
            home.path().to_path_buf(),
            vec![
                "provider".into(),
                "test".into(),
                (*name).into(),
                "--json".into(),
            ],
            vec![],
        )
        .await;
        let stdout = String::from_utf8_lossy(&probe.stdout);
        let stderr = String::from_utf8_lossy(&probe.stderr);
        assert!(
            probe.status.success(),
            "provider test {name} (expected {expected_path}) failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["ok"], true, "provider={name} report={report}");
        assert_eq!(report["status"], 200, "provider={name}");
        assert_eq!(report["model"], *model, "provider={name}");
    }

    // 2) Verify live gateway `magpie-rust serve` forwards all 5 providers to the EXACT same 5 paths.
    seen_paths.lock().unwrap().clear();
    let gw_port = StdTcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let mut gw_cmd = Command::new(bin());
    gw_cmd
        .env_clear()
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .arg("--home")
        .arg(home.path())
        .args(["serve", "--listen", &gw_port.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    for key in ["SystemRoot", "windir", "SystemDrive", "TEMP", "TMP"] {
        if let Some(val) = std::env::var_os(key) {
            gw_cmd.env(key, val);
        }
    }
    let mut gw = gw_cmd.spawn().expect("spawn gateway");

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let health_url = format!("http://{gw_port}/api/status");
    let mut ready = false;
    for _ in 0..50 {
        if let Ok(r) = client.get(&health_url).send().await
            && r.status().is_success()
        {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "gateway did not become ready on {gw_port}");

    for (name, _, model, expected_path) in &cases {
        let resp = client
            .post(format!("http://{gw_port}/v1/chat/completions"))
            .header("authorization", "Bearer client-token")
            .json(&json!({
                "model": format!("{name}/{model}"),
                "messages": [{"role": "user", "content": "Say OK."}],
                "max_tokens": 8,
                "stream": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "gateway forwarding for {name} (expected {expected_path}) returned {}",
            resp.status()
        );
        let _ = resp.bytes().await;
    }

    let _ = gw.kill();
    let _ = gw.wait();
    server.abort();

    let recorded = seen_paths.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![
            "/v1beta/openai/chat/completions",
            "/api/paas/v4/chat/completions",
            "/api/v3/chat/completions",
            "/compatible-mode/v1/chat/completions",
            "/v1/chat/completions",
        ]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn provider_test_redacts_reflected_keys_and_names_missing_env_var() {
    let home = tempfile::tempdir().unwrap();
    let reflected_secret = "sk-synth-reflect-999999";
    let status_code = Arc::new(std::sync::atomic::AtomicU16::new(401));
    let sc = Arc::clone(&status_code);

    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request| {
            let sc = Arc::clone(&sc);
            async move {
                let (parts, body) = req.into_parts();
                let _ = to_bytes(body, 64 * 1024).await;
                let leaked_auth = parts
                    .headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                let code = StatusCode::from_u16(sc.load(std::sync::atomic::Ordering::Relaxed))
                    .unwrap_or(StatusCode::UNAUTHORIZED);
                (
                    code,
                    Json(json!({
                        "error": {
                            "message": format!("Invalid key {leaked_auth} ({reflected_secret})")
                        }
                    })),
                )
            }
        }),
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let base_url = format!("http://{addr}");
    let add = run_cli_async(
        home.path().to_path_buf(),
        vec![
            "provider".into(),
            "add".into(),
            "reflect-test".into(),
            "--protocol".into(),
            "openai".into(),
            "--base-url".into(),
            base_url,
            "--api-key-env".into(),
            "SYNTH_TEST_KEY".into(),
            "--models".into(),
            "gpt-4o-mini".into(),
        ],
        vec![],
    )
    .await;
    assert!(add.status.success());

    // 1) Offline: when SYNTH_TEST_KEY is unset, CLI error names the missing env variable explicitly.
    let missing = run_cli_async(
        home.path().to_path_buf(),
        vec![
            "provider".into(),
            "test".into(),
            "reflect-test".into(),
            "--json".into(),
        ],
        vec![],
    )
    .await;
    assert!(!missing.status.success());
    let missing_stderr = String::from_utf8_lossy(&missing.stderr);
    assert!(
        missing_stderr.contains("environment variable SYNTH_TEST_KEY is not set"),
        "expected missing env var name in stderr, got:\n{missing_stderr}"
    );

    // 1b) Online (running `magpie-rust serve`, Unix-only): `--online` also names SYNTH_TEST_KEY!
    #[cfg(unix)]
    {
        let gw_port = StdTcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let mut gw = Command::new(bin())
            .env_clear()
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .arg("--home")
            .arg(home.path())
            .args(["serve", "--listen", &gw_port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn gateway for online missing-env test");
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let mut ready = false;
        for _ in 0..50 {
            if let Ok(r) = client
                .get(format!("http://{gw_port}/api/status"))
                .send()
                .await
                && r.status().is_success()
            {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ready, "gateway did not become ready on {gw_port}");

        let online_missing = run_cli_async(
            home.path().to_path_buf(),
            vec![
                "provider".into(),
                "test".into(),
                "reflect-test".into(),
                "--online".into(),
                "--json".into(),
            ],
            vec![],
        )
        .await;
        let _ = gw.kill();
        let _ = gw.wait();

        assert!(!online_missing.status.success());
        let online_stderr = String::from_utf8_lossy(&online_missing.stderr);
        assert!(
            online_stderr.contains("environment variable SYNTH_TEST_KEY is not set"),
            "expected missing env var name in --online stderr, got:\n{online_stderr}"
        );
    }

    // 2) When upstream reflects plaintext key in HTTP 401 and HTTP 500 error bodies, zero key leaks.
    for code in [401u16, 500u16] {
        status_code.store(code, std::sync::atomic::Ordering::Relaxed);
        let out = run_cli_async(
            home.path().to_path_buf(),
            vec![
                "provider".into(),
                "test".into(),
                "reflect-test".into(),
                "--json".into(),
            ],
            vec![("SYNTH_TEST_KEY".into(), reflected_secret.into())],
        )
        .await;
        assert!(!out.status.success());
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stdout.contains(reflected_secret),
            "HTTP {code} leaked reflected key in stdout:\n{stdout}"
        );
        assert!(
            !stderr.contains(reflected_secret),
            "HTTP {code} leaked reflected key in stderr:\n{stderr}"
        );
        let report: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["status"], code);
    }

    server.abort();
}
