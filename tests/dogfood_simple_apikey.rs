use std::{path::Path, process::Command};

use axum::{Json, Router, extract::Request, http::StatusCode, routing::post};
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
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn magpie-rust")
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
            let auth = req
                .headers()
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
    let add = run_cli(
        home.path(),
        &[
            "provider",
            "add",
            "env-relay",
            "--protocol",
            "openai",
            "--base-url",
            &base_url,
            "--api-key-env",
            "CUSTOM_RELAY_KEY",
        ],
        &[],
    );
    assert!(
        add.status.success(),
        "add failed: {}",
        String::from_utf8_lossy(&add.stderr)
    );

    // Passing --model works even though provider had empty models list, and resolves CUSTOM_RELAY_KEY!
    let test_out = run_cli(
        home.path(),
        &[
            "provider",
            "test",
            "env-relay",
            "--model",
            "gpt-4o-mini",
            "--json",
        ],
        &[("CUSTOM_RELAY_KEY", secret)],
    );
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
