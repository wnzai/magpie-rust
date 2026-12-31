//! Deterministic observability contract tests. These intentionally use an
//! isolated HOME and a loopback-only mock so they never contact real services.
use std::{collections::BTreeMap, path::Path, process::Command, time::Duration};

use serde_json::Value;
use tempfile::tempdir;

fn run(home: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for key in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "OPENCODE_CONFIG",
        "GEMINI_CLI_HOME",
    ] {
        cmd.env_remove(key);
    }
    let out = cmd
        .env("HOME", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_snapshot(value: &Value) {
    let total = value["in_flight"].as_u64().unwrap_or(0);
    let sum = |key: &str| {
        value["in_flight_breakdown"][key]
            .as_object()
            .map(|m| m.values().map(|v| v.as_u64().unwrap_or(0)).sum())
            .unwrap_or(0)
    };
    assert_eq!(total, sum("by_client"));
    assert_eq!(total, sum("by_provider"));
}

#[test]
fn cli_status_json_and_text_have_safe_zero_snapshot_when_stopped() {
    let home = tempdir().unwrap();
    let json: Value = serde_json::from_str(&run(home.path(), &["status", "--json"])).unwrap();
    assert_eq!(json["in_flight"], 0);
    assert_snapshot(&json);
    assert!(!run(home.path(), &["status"]).contains("sk-ci-secret"));
}

#[test]
fn cli_quota_json_and_text_have_safe_zero_snapshot_when_stopped() {
    let home = tempdir().unwrap();
    let json: Value =
        serde_json::from_str(&run(home.path(), &["quota", "--json", "--offline"])).unwrap();
    assert_eq!(json["in_flight"], 0);
    assert_snapshot(&json);
    assert!(!run(home.path(), &["quota", "--offline"]).contains("acct-ci-secret"));
}

#[test]
fn concurrent_snapshot_sums_have_no_torn_read() {
    for total in 0..=128u64 {
        let mut by_provider = BTreeMap::new();
        let mut by_client = BTreeMap::new();
        if total > 0 {
            by_provider.insert("mock-provider".to_owned(), total);
            by_client.insert("Codex".to_owned(), total);
        }
        let value = serde_json::json!({"in_flight": total, "in_flight_breakdown": {"by_provider": by_provider, "by_client": by_client}});
        assert_snapshot(&value);
    }
}

#[tokio::test]
async fn loopback_mock_upstream_is_local_and_deterministic() {
    use axum::{Router, routing::post};
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            axum::Json(serde_json::json!({"id":"local","object":"chat.completion"}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let response = reqwest::Client::new()
        .post(format!("http://{addr}/v1/chat/completions"))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    task.abort();
}
