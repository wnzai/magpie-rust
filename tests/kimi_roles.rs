//! Kimi Work role routes, exercised with the reviewed community fixture's
//! wire contract. The gateway is the only process under test.
use axum::{Json, Router, extract::State, routing::post};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const ROLES: &str = r#"{"primary":{"model":"demo/alpha","contextTokens":10,"reasoningEffort":"low"},"secondary":{"model":"demo/alpha","contextTokens":20}}"#;

fn isolated(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear().current_dir(home).arg("--home").arg(home);
    for key in ["HOME", "USERPROFILE", "TMPDIR", "TMP", "TEMP", "PATH"] {
        cmd.env(key, home);
    }
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows networking needs SystemRoot"),
    );
    cmd
}

fn cli(home: &Path, args: &[&str]) {
    let out = isolated(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

type Observed = (Arc<AtomicUsize>, Arc<Mutex<Vec<Value>>>);
async fn upstream() -> (
    std::net::SocketAddr,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<Value>>>,
) {
    let hits = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|State((hits, bodies)): State<Observed>, Json(body): Json<Value>| async move {
            hits.fetch_add(1, Ordering::SeqCst);
            assert_eq!(body["model"], "alpha");
            bodies.lock().unwrap().push(body);
            Json(json!({"id":"kimi-role","object":"chat.completion","created":1,
                "model":"alpha","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}))
        }),
    ).with_state((hits.clone(), bodies.clone()));
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (address, hits, bodies)
}

async fn gateway(home: &Path) -> (tokio::process::Child, String) {
    let mut child = tokio::process::Command::from(isolated(home))
        .env("MAGPIE_RUST_KIMI_ROLES", ROLES)
        .args(["serve", "--listen", "127.0.0.1:0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let address = tokio::time::timeout(Duration::from_secs(10), async {
        let mut last = String::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value["address"].is_string()
            {
                return value["address"].as_str().unwrap().to_owned();
            }
            last = line;
        }
        panic!("gateway exited before listening: {last}");
    })
    .await
    .unwrap();
    tokio::spawn(async move { while lines.next_line().await.unwrap().is_some() {} });
    (child, address)
}

fn install_provider(home: &Path, upstream: std::net::SocketAddr) {
    cli(
        home,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            &format!("http://{upstream}"),
            "--api-key",
            "synthetic",
            "--models",
            "alpha",
        ],
    );
    let path = home.join(".config/magpie-rust/magpie.json");
    let mut registry: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    registry["providers"]["demo"]["model_caps"]["alpha"] = json!({"context":1000,"levels":["low"]});
    std::fs::write(path, serde_json::to_vec_pretty(&registry).unwrap()).unwrap();
}

#[tokio::test]
async fn kimi_roles_bind_models_and_apply_options_before_upstream() {
    let home = tempfile::tempdir().unwrap();
    let (upstream, hits, bodies) = upstream().await;
    install_provider(home.path(), upstream);
    let (_gateway, address) = gateway(home.path()).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap();
    let primary = format!("http://{address}/agent/kimi-primary/v1/chat/completions");
    let secondary = format!("http://{address}/agent/kimi-secondary/v1/chat/completions");

    let mismatch = client
        .post(&primary)
        .json(&json!({"model":"demo/other","messages":[{"role":"user","content":"x"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(mismatch.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let too_long = client
        .post(&primary)
        .json(&json!({"model":"demo/alpha","messages":[{"role":"user","content":"a".repeat(44)}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(too_long.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(
        too_long
            .text()
            .await
            .unwrap()
            .contains("context_length_exceeded")
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let image = client.post(&primary).json(&json!({"model":"demo/alpha","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"https://example.invalid/x.png"}}]}]})).send().await.unwrap();
    assert_eq!(image.status(), reqwest::StatusCode::BAD_REQUEST);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let primary_ok = client.post(&primary).json(&json!({"model":"demo/alpha","messages":[{"role":"user","content":"short"}],"thinking":true,"reasoning_effort":"old"})).send().await.unwrap();
    assert_eq!(primary_ok.status(), reqwest::StatusCode::OK);
    let secondary_ok = client.post(&secondary).json(&json!({"model":"demo/alpha","messages":[{"role":"user","content":"a".repeat(44)}],"thinking":true,"reasoning_effort":"old"})).send().await.unwrap();
    assert_eq!(secondary_ok.status(), reqwest::StatusCode::OK);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    let bodies = bodies.lock().unwrap();
    assert_eq!(bodies[0]["reasoning_effort"], "low");
    assert!(bodies[0].get("thinking").is_none());
    assert!(bodies[0].get("reasoning").is_none());
    assert!(bodies[1].get("thinking").is_none());
    assert!(bodies[1].get("reasoning_effort").is_none());
}
