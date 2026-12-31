//! Synthetic cross-protocol 422 failover metering regression.
use axum::{
    Json, Router,
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    response::IntoResponse,
};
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
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command as TokioCommand},
    time::timeout,
};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}
fn cli(home: &Path, args: &[&str]) {
    let out = Command::new(bin())
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
async fn upstreams() -> (
    String,
    String,
    Arc<AtomicUsize>,
    Arc<AtomicUsize>,
    Arc<Mutex<[usize; 4]>>,
) {
    let format_hits = Arc::new(Mutex::new([0usize; 4]));
    let format_hits_task = Arc::clone(&format_hits);
    let primary_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));
    let primary_hits_task = Arc::clone(&primary_hits);
    let backup_hits_task = Arc::clone(&backup_hits);
    let primary = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pa = primary.local_addr().unwrap();
    let p = Router::new().fallback(move |_req: Request| {
        let hits = Arc::clone(&primary_hits_task);
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"error":{"code":"budget_exceeded","message":"synthetic quota"}})),
            )
                .into_response()
        }
    });
    tokio::spawn(async move {
        axum::serve(primary, p).await.unwrap();
    });
    let backup = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ba = backup.local_addr().unwrap();
    let b = Router::new().fallback(move |req: Request| {
        let hits = Arc::clone(&backup_hits_task);
        async move {
        hits.fetch_add(1, Ordering::SeqCst);
        let path = req.uri().path().to_owned();
        let raw = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
        let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let model = body["model"].as_str().unwrap_or("claude-sonnet-4-6");
        let native = model.contains("native-model");
        if model == "claude-sonnet-4-6" || native {
            let index = (native as usize) * 2 + body["stream"].as_bool().unwrap_or(false) as usize;
            format_hits_task.lock().unwrap()[index] += 1;
        }
        let usage = if native { json!({"input_tokens":14000,"input_tokens_details":{"cached_tokens":12000},"output_tokens":500,"total_tokens":14500}) } else { json!({"input_tokens":2000,"cache_read_input_tokens":12000,"output_tokens":500,"total_tokens":14500}) };
        let out = json!({"id":"resp-synth","object":"response","status":"completed","model":model,"output":[{"type":"message","id":"msg-synth","role":"assistant","status":"completed","content":[{"type":"output_text","text":"ok","annotations":[]}]}],"usage":usage});
        if !path.ends_with("/responses") { return (StatusCode::NOT_FOUND, "protocol").into_response(); }
        if body["stream"].as_bool().unwrap_or(false) {
            let s = format!(
                "event: response.created\ndata: {}\n\nevent: response.output_item.added\ndata: {}\n\nevent: response.content_part.added\ndata: {}\n\nevent: response.output_text.delta\ndata: {}\n\nevent: response.output_text.done\ndata: {}\n\nevent: response.content_part.done\ndata: {}\n\nevent: response.output_item.done\ndata: {}\n\nevent: response.completed\ndata: {}\n\n",
                json!({"type":"response.created","response":{"id":"resp-synth","status":"in_progress"}}),
                json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"msg-synth","role":"assistant","content":[]}}),
                json!({"type":"response.content_part.added","output_index":0,"item_id":"msg-synth","content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
                json!({"type":"response.output_text.delta","output_index":0,"item_id":"msg-synth","content_index":0,"delta":"ok"}),
                json!({"type":"response.output_text.done","output_index":0,"item_id":"msg-synth","content_index":0,"text":"ok"}),
                json!({"type":"response.content_part.done","output_index":0,"item_id":"msg-synth","content_index":0,"part":{"type":"output_text","text":"ok","annotations":[]}}),
                json!({"type":"response.output_item.done","output_index":0,"item":out["output"][0]}),
                json!({"type":"response.completed","response":out})
            );
            return ([(header::CONTENT_TYPE, "text/event-stream")], Body::from(s)).into_response();
        }
        Json(out).into_response()
        }
    });
    tokio::spawn(async move {
        axum::serve(backup, b).await.unwrap();
    });
    (
        format!("http://{pa}"),
        format!("http://{ba}"),
        primary_hits,
        backup_hits,
        format_hits,
    )
}
struct Gateway {
    child: Child,
    addr: String,
}
async fn gateway(home: &Path) -> Gateway {
    let mut child = TokioCommand::new(bin())
        .arg("--home")
        .arg(home)
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = timeout(Duration::from_secs(10), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    Gateway {
        child,
        addr: v["address"].as_str().unwrap().to_owned(),
    }
}
async fn call(addr: &str, model: &str, stream: bool) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("http://{addr}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&json!({"model":model,"stream":stream,"max_tokens":16,"messages":[{"role":"user","content":"synthetic"}]}))
        .send()
        .await
        .unwrap()
}

fn quota(home: &Path) -> Value {
    let out = Command::new(bin())
        .arg("--home")
        .arg(home)
        .args(["quota", "--offline", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "quota failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn claude_422_responses_cache_stream_restart_and_unpriced() {
    let home = tempfile::tempdir().unwrap();
    let (primary, backup, primary_hits, backup_hits, format_hits) = upstreams().await;
    cli(
        home.path(),
        &[
            "provider",
            "add",
            "claude-main",
            "--protocol",
            "anthropic",
            "--base-url",
            &primary,
            "--api-key",
            "synthetic",
            "--models",
            "claude-sonnet-4-6,native-model",
        ],
    );
    cli(
        home.path(),
        &[
            "provider",
            "add",
            "claude-sub2",
            "--protocol",
            "openai-responses",
            "--base-url",
            &backup,
            "--api-key",
            "synthetic",
            "--models",
            "claude-sonnet-4-6,native-model,mystery-model,free-model",
        ],
    );
    cli(
        home.path(),
        &[
            "group",
            "add",
            "claude-ha",
            "models=claude-main/claude-sonnet-4-6,claude-sub2/claude-sonnet-4-6",
            "routing=failover",
        ],
    );
    cli(
        home.path(),
        &[
            "group",
            "add",
            "claude-native",
            "models=claude-main/native-model,claude-sub2/native-model",
            "routing=failover",
        ],
    );
    cli(
        home.path(),
        &[
            "price",
            "set",
            "claude-sub2/claude-sonnet-4-6",
            "--input",
            "1",
            "--output",
            "2",
        ],
    );
    cli(
        home.path(),
        &[
            "price",
            "set",
            "claude-sub2/native-model",
            "--input",
            "1",
            "--output",
            "2",
        ],
    );
    let mut gw = gateway(home.path()).await;
    for stream in [false, true] {
        let r = call(&gw.addr, "group/claude-ha", stream).await;
        assert_eq!(r.status(), 200);
        let body = r.text().await.unwrap();
        assert!(
            body.contains("ok"),
            "client response missing content: {body}"
        );
        if stream {
            assert!(
                body.contains("message_stop"),
                "stream did not terminate normally: {body}"
            );
        }
    }
    for stream in [false, true] {
        let r = call(&gw.addr, "group/claude-native", stream).await;
        assert_eq!(r.status(), 200);
        let body = r.text().await.unwrap();
        assert!(
            body.contains("ok"),
            "native client response missing content: {body}"
        );
        if stream {
            assert!(
                body.contains("message_stop"),
                "native stream did not terminate: {body}"
            );
        }
    }
    assert_eq!(primary_hits.load(Ordering::SeqCst), 1);
    assert_eq!(backup_hits.load(Ordering::SeqCst), 4);
    assert_eq!(*format_hits.lock().unwrap(), [1, 1, 1, 1]);
    let r = call(&gw.addr, "claude-sub2/mystery-model", false).await;
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains("ok"));
    cli(
        home.path(),
        &[
            "price",
            "set",
            "claude-sub2/free-model",
            "--input",
            "0",
            "--output",
            "0",
        ],
    );
    let r = call(&gw.addr, "claude-sub2/free-model", false).await;
    assert_eq!(r.status(), 200);
    assert!(r.text().await.unwrap().contains("ok"));
    assert_eq!(backup_hits.load(Ordering::SeqCst), 6);
    let st: Value = reqwest::get(format!("http://{}/api/status", gw.addr))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let pri = &st["usage_ledger"]["by_provider"]["claude-main"];
    let sub = &st["usage_ledger"]["by_provider"]["claude-sub2"];
    assert_eq!(pri["requests"], 1);
    assert_eq!(pri["client_requests"], 0);
    assert_eq!(pri["errors"], 1);
    assert_eq!(pri["input_tokens"], 0);
    assert_eq!(pri["cost_usd"], 0.0);
    assert_eq!(sub["requests"], 6);
    assert_eq!(sub["client_requests"], 6);
    assert_eq!(sub["success"], 6);
    assert_eq!(sub["input_tokens"], 84000);
    assert_eq!(sub["cache_read_tokens"], 72000);
    assert_eq!(sub["output_tokens"], 3000);
    assert_eq!(sub["unpriced_requests"], 1);
    assert!((sub["cost_usd"].as_f64().unwrap() - 0.0168).abs() < 1e-9);
    let recent = st["recent_requests"].as_array().unwrap();
    assert!(
        recent
            .iter()
            .any(|x| x["request_model"] == "claude-sub2/mystery-model"
                && x["priced"] == false
                && x["cost_usd"] == 0.0)
    );
    assert!(
        recent
            .iter()
            .filter(|x| x["provider"] == "claude-sub2")
            .all(|x| x["input_tokens"] == 14000)
    );
    assert_eq!(
        st["usage_ledger"]["by_model"]["claude-sonnet-4-6"]["input_tokens"],
        28000
    );
    assert_eq!(
        st["usage_ledger"]["by_model"]["mystery-model"]["unpriced_requests"],
        1
    );
    assert_eq!(
        st["usage_ledger"]["by_model"]["free-model"]["cost_usd"],
        0.0
    );
    assert_eq!(
        st["usage_ledger"]["by_model"]["free-model"]["unpriced_requests"],
        0
    );
    assert!(
        recent
            .iter()
            .any(|x| x["request_model"] == "claude-sub2/free-model"
                && x["priced"] == true
                && x["cost_usd"] == 0.0)
    );
    assert_eq!(
        st["usage_ledger"]["by_client"]["Claude Code"]["input_tokens"],
        84000
    );
    assert_eq!(
        st["usage_ledger"]["by_group"]["claude-ha"]["input_tokens"],
        28000
    );
    assert_eq!(
        st["usage_ledger"]["by_model"]["native-model"]["input_tokens"],
        28000
    );
    assert_eq!(
        st["usage_ledger"]["by_group"]["claude-native"]["input_tokens"],
        28000
    );
    let accounts = &st["usage_ledger"]["by_account"];
    assert_eq!(accounts["claude-main"]["requests"], 1);
    assert_eq!(accounts["claude-main"]["upstream_attempts"], 1);
    assert_eq!(accounts["claude-main"]["input_tokens"], 0);
    assert_eq!(accounts["claude-sub2"]["upstream_attempts"], 6);
    assert_eq!(accounts["claude-sub2"]["input_tokens"], 84000);
    assert_eq!(st["usage_ledger"]["totals"]["upstream_attempts"], 7);
    let q = quota(home.path());
    assert_eq!(q["totals"]["requests"], 7);
    assert_eq!(q["totals"]["client_requests"], 6);
    assert_eq!(q["totals"]["input_tokens"], 84000);
    assert_eq!(q["totals"]["cache_read_tokens"], 72000);
    assert_eq!(q["totals"]["output_tokens"], 3000);
    assert_eq!(q["totals"]["unpriced_requests"], 1);
    gw.child.kill().await.unwrap();
    let mut gw2 = gateway(home.path()).await;
    let st2: Value = reqwest::get(format!("http://{}/api/status", gw2.addr))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(st2["usage_ledger"]["totals"]["requests"], 7);
    assert_eq!(st2["usage_ledger"]["totals"]["client_requests"], 6);
    assert_eq!(st2["usage_ledger"]["totals"]["input_tokens"], 84000);
    assert_eq!(st2["usage_ledger"]["totals"]["cache_read_tokens"], 72000);
    assert_eq!(st2["usage_ledger"]["totals"]["output_tokens"], 3000);
    assert!((st2["usage_ledger"]["totals"]["cost_usd"].as_f64().unwrap() - 0.0168).abs() < 1e-9);
    assert_eq!(st2["usage_ledger"]["totals"]["unpriced_requests"], 1);
    gw2.child.kill().await.unwrap();
}
