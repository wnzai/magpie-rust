//! Permanent Run 10 high-concurrency adversarial CI integration tests:
//! 1. 72 concurrent mixed-protocol SSE streams (Direct OpenAI Chat, Direct Anthropic Messages,
//!    Direct Responses, Bridge Messages<-Chat, Bridge Chat<-Messages, Bridge Responses<-Messages)
//!    with fragmented TCP chunks, SSE comment keepalive lines, fragmented tool-call deltas,
//!    exact usage/cost/budget accounting verification (zero dropped writes, zero deadlocks),
//!    and simultaneous `/api/status` + `/dashboard` polling.
//! 2. 64 concurrent privacy-redacted SSE streams with split cross-chunk placeholders, verifying
//!    zero raw secrets reach upstream and zero secret leakage across `/api/status`, `/api/recent`,
//!    `/api/quota`, `/dashboard`, `usage.jsonl`, and stderr logs.
//! 3. Concurrent failover & fault storm mixing 429/5xx failover, abrupt mid-stream TCP truncation,
//!    remote hot emergency stop (`--control-dir` gate), and simultaneous `/api/status` + `/dashboard`
//!    polling with zero panics, zero lock starvation, and zero secret leaks.

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command as StdCommand, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Request,
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

const CLIENT_ENV: [&str; 5] = [
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "OPENCODE_CONFIG",
    "GEMINI_CLI_HOME",
];

fn clean_std_cmd(home: &Path) -> StdCommand {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    for key in CLIENT_ENV {
        cmd.env_remove(key);
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    cmd
}

fn clean_tokio_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    for key in CLIENT_ENV {
        cmd.env_remove(key);
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    cmd
}

fn run_cli_ok(home: &Path, args: &[&str]) -> String {
    let out = clean_std_cmd(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn config_dir(home: &Path) -> PathBuf {
    home.join(".config").join("magpie-rust")
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(128)
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap()
}

struct TestGateway {
    child: Child,
    addr: SocketAddr,
    stderr_lines: Arc<Mutex<Vec<String>>>,
    _drain: tokio::task::JoinHandle<()>,
}

impl TestGateway {
    async fn start(home: &Path, extra_args: &[&str]) -> Self {
        let mut child = clean_tokio_cmd(home)
            .args(["serve", "--listen", "127.0.0.1:0"])
            .args(extra_args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let ready_line = timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return (line, v);
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .expect("gateway did not emit listening event within 10s");
        let addr: SocketAddr = ready_line.1["address"].as_str().unwrap().parse().unwrap();
        let stderr_lines = Arc::new(Mutex::new(vec![ready_line.0]));
        let sink = Arc::clone(&stderr_lines);
        let drain = tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                sink.lock().unwrap().push(line);
            }
        });
        Self {
            child,
            addr,
            stderr_lines,
            _drain: drain,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn stderr_snapshot(&self) -> String {
        self.stderr_lines.lock().unwrap().join("\n")
    }
}

impl Drop for TestGateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Splits a raw SSE byte stream into irregular, adversarial TCP-like fragments
/// (crossing JSON tokens, tool-argument strings, and `\r\n\r\n` boundaries).
fn fragmented_sse_response(payload: &'static [u8], pattern: &[usize]) -> axum::response::Response {
    let mut chunks = Vec::new();
    let mut off = 0usize;
    let mut idx = 0usize;
    while off < payload.len() {
        let step = pattern[idx % pattern.len()].max(1);
        let end = (off + step).min(payload.len());
        chunks.push(Ok::<Bytes, std::io::Error>(Bytes::from_static(
            &payload[off..end],
        )));
        off = end;
        idx += 1;
    }
    let stream = futures_util::stream::iter(chunks);
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
        Body::from_stream(stream),
    )
        .into_response()
}

// =========================================================================
// Test 1: 72 concurrent mixed-protocol SSE streams + exact ledger & budget
// =========================================================================

const CHAT_SSE_WITH_TOOLS: &[u8] = concat!(
    ": keepalive before start\r\n\r\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\r\n\r\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Checking \"},\"finish_reason\":null}]}\r\n\r\n",
    ": keepalive mid-stream\n\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"weather\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_w1\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"Tokyo\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: {\"id\":\"chatcmpl_ci\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":50,\"total_tokens\":150,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n\n",
    "data: [DONE]\n\n"
)
.as_bytes();

const MESSAGES_SSE_WITH_TOOLS: &[u8] = concat!(
    ": anthropic keepalive\n\n",
    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_ci\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-20250514\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":100,\"cache_read_input_tokens\":20,\"cache_creation_input_tokens\":10,\"output_tokens\":0}}}\n\n",
    "event: ping\ndata: {\"type\":\"ping\"}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Look\"}}\r\n\r\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"up\"}}\n\n",
    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_ci_1\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\":\" }}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Kyoto\\\"}\"}}\n\n",
    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":50}}\n\n",
    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
)
.as_bytes();

const RESPONSES_SSE_WITH_TOOLS: &[u8] = concat!(
    ": responses keepalive\r\n\r\n",
    "event: response.created\ndata: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"resp_ci\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
    "event: response.in_progress\ndata: {\"type\":\"response.in_progress\",\"sequence_number\":1,\"response\":{\"id\":\"resp_ci\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
    "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"sequence_number\":2,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_r0\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
    "event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"sequence_number\":3,\"item_id\":\"msg_r0\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]}}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"sequence_number\":4,\"item_id\":\"msg_r0\",\"output_index\":0,\"content_index\":0,\"delta\":\"Plan \"}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"sequence_number\":5,\"item_id\":\"msg_r0\",\"output_index\":0,\"content_index\":0,\"delta\":\"ready\"}\n\n",
    "event: response.output_text.done\ndata: {\"type\":\"response.output_text.done\",\"sequence_number\":6,\"item_id\":\"msg_r0\",\"output_index\":0,\"content_index\":0,\"text\":\"Plan ready\"}\n\n",
    "event: response.content_part.done\ndata: {\"type\":\"response.content_part.done\",\"sequence_number\":7,\"item_id\":\"msg_r0\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"Plan ready\",\"annotations\":[]}}\n\n",
    "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"sequence_number\":8,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_r0\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Plan ready\",\"annotations\":[]}]}}\n\n",
    "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"sequence_number\":9,\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_r1\",\"call_id\":\"call_r1\",\"name\":\"get_weather\",\"arguments\":\"\",\"status\":\"in_progress\"}}\n\n",
    "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"sequence_number\":10,\"item_id\":\"fc_r1\",\"output_index\":1,\"delta\":\"{\\\"city\\\":\"}\n\n",
    "event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"sequence_number\":11,\"item_id\":\"fc_r1\",\"output_index\":1,\"delta\":\"\\\"Osaka\\\"}\"}\n\n",
    "event: response.function_call_arguments.done\ndata: {\"type\":\"response.function_call_arguments.done\",\"sequence_number\":12,\"item_id\":\"fc_r1\",\"output_index\":1,\"arguments\":\"{\\\"city\\\":\\\"Osaka\\\"}\"}\n\n",
    "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"sequence_number\":13,\"output_index\":1,\"item\":{\"type\":\"function_call\",\"id\":\"fc_r1\",\"call_id\":\"call_r1\",\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\\\"Osaka\\\"}\",\"status\":\"completed\"}}\n\n",
    "event: response.completed\ndata: {\"type\":\"response.completed\",\"sequence_number\":14,\"response\":{\"id\":\"resp_ci\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-4o\",\"output\":[{\"type\":\"message\",\"id\":\"msg_r0\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Plan ready\",\"annotations\":[]}]},{\"type\":\"function_call\",\"id\":\"fc_r1\",\"call_id\":\"call_r1\",\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\\\"Osaka\\\"}\",\"status\":\"completed\"}],\"usage\":{\"input_tokens\":100,\"output_tokens\":50,\"total_tokens\":150}}}\n\n"
)
.as_bytes();

#[tokio::test]
async fn openai_cached_input_with_zero_write_ttls_is_billed_once() {
    async fn chat(Json(body): Json<Value>) -> axum::response::Response {
        let usage = json!({
            "prompt_tokens":1_000_000, "completion_tokens":0,
            "prompt_tokens_details":{"cached_tokens":500_000},
            "cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":0}
        });
        let response = json!({"model":"gpt-5","choices":[],"usage":usage});
        if body["stream"] != true {
            return Json(response).into_response();
        }
        let finish = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
        (
            [(header::CONTENT_TYPE, "text/event-stream")],
            format!("data: {finish}\r\n\r\ndata: {response}\r\n\r\ndata: [DONE]\r\n\r\n"),
        )
            .into_response()
    }
    let app = Router::new().route("/v1/chat/completions", post(chat));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let gw = TestGateway::start(
        dir.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--openai-api-key",
            "sk-ci-openai",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();
    for stream in [false, true] {
        let body = json!({
            "model":"gpt-5","stream":stream,"messages":[{"role":"user","content":"hello"}]
        });
        let response = client
            .post(gw.url("/v1/chat/completions"))
            .json(&body)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert_eq!(response.contains("[DONE]"), stream);
    }
    let status: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["usage_ledger"]["totals"]["requests"], 2);
    let rows = fs::read_to_string(config_dir(dir.path()).join("usage.jsonl")).unwrap();
    assert_eq!(rows.lines().count(), 2);
    for line in rows.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        assert_eq!(row["input_tokens"], 1_000_000);
        assert_eq!(row["cache_read_tokens"], 500_000);
        assert_eq!(row["cache_write_tokens"], 0);
        assert_eq!(row["cost_usd"], 0.6875);
    }
}

#[tokio::test]
async fn anthropic_hourly_cache_json_and_fragmented_sse_agree() {
    async fn messages(Json(body): Json<Value>) -> axum::response::Response {
        let mut usage = json!({
            "input_tokens": 10, "output_tokens": 0,
            "cache_creation": {"ephemeral_5m_input_tokens":20, "ephemeral_1h_input_tokens":30}
        });
        if body["messages"][0]["content"] == "with total" {
            usage["cache_creation_input_tokens"] = json!(50);
        }
        let message = json!({
            "type":"message", "role":"assistant", "model":"claude-sonnet-4-6",
            "content":[], "usage":usage
        });
        if body["stream"] != true {
            return Json(message).into_response();
        }
        let start = json!({"type":"message_start","message":message});
        let delta = json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":0}});
        let stop = json!({"type":"message_stop"});
        let data = format!("data: {start}\r\n\r\ndata: {delta}\r\n\r\ndata: {stop}\r\n\r\n");
        let chunks = data
            .as_bytes()
            .chunks(7)
            .map(|b| Ok::<_, std::io::Error>(Bytes::copy_from_slice(b)))
            .collect::<Vec<_>>();
        (
            [(header::CONTENT_TYPE, "text/event-stream")],
            Body::from_stream(futures_util::stream::iter(chunks)),
        )
            .into_response()
    }
    let app = Router::new().route("/v1/messages", post(messages));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let gw = TestGateway::start(
        dir.path(),
        &[
            "--upstream",
            &format!("http://{addr}"),
            "--anthropic-api-key",
            "sk-ci-claude",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();
    for stream in [false, true] {
        for content in ["with total", "without total"] {
            let body = json!({
                "model":"claude-sonnet-4-6", "max_tokens":128, "stream":stream,
                "messages":[{"role":"user","content":content}]
            });
            let response = client
                .post(gw.url("/v1/messages"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert!(
                response
                    .text()
                    .await
                    .unwrap()
                    .contains("ephemeral_1h_input_tokens")
            );
        }
    }
    let status: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let totals = &status["usage_ledger"]["totals"];
    assert_eq!(totals["requests"], 4);
    assert_eq!(totals["input_tokens"], 240);
    assert_eq!(totals["cache_write_tokens"], 200);
    assert_eq!(totals["cache_write_1h_tokens"], 120);
    assert!(
        (totals["cost_usd"].as_f64().unwrap() - 4.0 * (10.0 + 20.0 * 1.25 + 30.0 * 2.0) * 3e-6)
            .abs()
            < 1e-12
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hotpath_72_concurrent_mixed_protocol_sse_and_exact_ledger_accounting() {
    let upstream_chat_hits = Arc::new(AtomicUsize::new(0));
    let upstream_msg_hits = Arc::new(AtomicUsize::new(0));
    let upstream_resp_hits = Arc::new(AtomicUsize::new(0));

    let c_hits = Arc::clone(&upstream_chat_hits);
    let m_hits = Arc::clone(&upstream_msg_hits);
    let r_hits = Arc::clone(&upstream_resp_hits);

    let mock_app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move || {
                let h = Arc::clone(&c_hits);
                async move {
                    h.fetch_add(1, Ordering::Relaxed);
                    fragmented_sse_response(CHAT_SSE_WITH_TOOLS, &[19, 3, 41, 7, 29, 2])
                }
            }),
        )
        .route(
            "/v1/messages",
            post(move || {
                let h = Arc::clone(&m_hits);
                async move {
                    h.fetch_add(1, Ordering::Relaxed);
                    fragmented_sse_response(MESSAGES_SSE_WITH_TOOLS, &[17, 5, 37, 11, 23, 3])
                }
            }),
        )
        .route(
            "/v1/responses",
            post(move || {
                let h = Arc::clone(&r_hits);
                async move {
                    h.fetch_add(1, Ordering::Relaxed);
                    fragmented_sse_response(RESPONSES_SSE_WITH_TOOLS, &[23, 4, 43, 9, 31, 2])
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock_app).await.unwrap();
    });

    let dir = tempfile::tempdir().unwrap();
    // Pin explicit model prices so USD accounting is 100% deterministic.
    run_cli_ok(
        dir.path(),
        &[
            "price", "set", "gpt-4o", "--input", "2.0", "--output", "8.0",
        ],
    );
    run_cli_ok(
        dir.path(),
        &[
            "price",
            "set",
            "claude-sonnet-4-20250514",
            "--input",
            "3.0",
            "--output",
            "15.0",
        ],
    );

    let gw = TestGateway::start(
        dir.path(),
        &[
            "--upstream",
            &format!("http://{upstream_addr}"),
            "--openai-api-key",
            "sk-ci-openai-secret",
            "--anthropic-api-key",
            "sk-ci-anthropic-secret",
            "--max-task-requests",
            "200",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;

    let client = http_client();

    // Start background /api/status and /dashboard pollers during the 72-stream storm.
    let stop_poll = Arc::new(AtomicBool::new(false));
    let status_polls = Arc::new(AtomicUsize::new(0));
    let dashboard_polls = Arc::new(AtomicUsize::new(0));

    let sp = Arc::clone(&stop_poll);
    let sc = client.clone();
    let status_url = gw.url("/api/status");
    let dash_url = gw.url("/dashboard");
    let s_cnt = Arc::clone(&status_polls);
    let d_cnt = Arc::clone(&dashboard_polls);
    let poll_handle = tokio::spawn(async move {
        while !sp.load(Ordering::Relaxed) {
            let sr = sc.get(&status_url).send().await.unwrap();
            assert_eq!(sr.status(), StatusCode::OK);
            let _: Value = sr.json().await.unwrap();
            s_cnt.fetch_add(1, Ordering::Relaxed);

            let dr = sc.get(&dash_url).send().await.unwrap();
            assert_eq!(dr.status(), StatusCode::OK);
            let html = dr.text().await.unwrap();
            assert!(html.contains("<!DOCTYPE html>") || html.contains("<html"));
            d_cnt.fetch_add(1, Ordering::Relaxed);

            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    // Launch 72 concurrent mixed-protocol requests (12 of each of 6 flavors).
    const TOTAL: usize = 72;
    let mut handles = Vec::with_capacity(TOTAL);
    for i in 0..TOTAL {
        let client = client.clone();
        let (path, body, expected_marker) = match i % 6 {
            0 => (
                "/v1/chat/completions",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("direct chat {i}")}]
                })
                .to_string(),
                "Tokyo",
            ),
            1 => (
                "/v1/messages",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("direct messages {i}")}]
                })
                .to_string(),
                "Kyoto",
            ),
            2 => (
                "/v1/responses",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "input": format!("direct responses {i}")
                })
                .to_string(),
                "Osaka",
            ),
            3 => (
                "/bridge/v1/messages",
                json!({
                    "model": "gpt-4o",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("bridge m2c {i}")}]
                })
                .to_string(),
                "input_json_delta",
            ),
            4 => (
                "/bridge/v1/chat/completions",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "stream": true,
                    "stream_options": { "include_usage": true },
                    "messages": [{"role": "user", "content": format!("bridge c2m {i}")}]
                })
                .to_string(),
                "get_weather",
            ),
            _ => (
                "/bridge/v1/responses",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "stream": true,
                    "input": format!("bridge r2m {i}")
                })
                .to_string(),
                "response.completed",
            ),
        };
        let url = gw.url(path);
        handles.push(tokio::spawn(async move {
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-magpie-task-id", "ci-hotpath-task")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "failed on {path}");
            let text = resp.text().await.unwrap();
            assert!(
                text.contains(expected_marker),
                "missing marker '{expected_marker}' on {path}: {text}"
            );
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    stop_poll.store(true, Ordering::Relaxed);
    poll_handle.await.unwrap();
    assert!(status_polls.load(Ordering::Relaxed) >= 1);
    assert!(dashboard_polls.load(Ordering::Relaxed) >= 1);

    // Wait briefly for Report::drop across all 72 tasks, then force a durable ledger flush.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let status: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // Upstream hit counts:
    // - /v1/chat/completions: 12 direct + 12 /bridge/v1/messages = 24
    // - /v1/messages: 12 direct + 12 /bridge/v1/chat/completions + 12 /bridge/v1/responses = 36
    // - /v1/responses: 12 direct = 12
    assert_eq!(upstream_chat_hits.load(Ordering::Relaxed), 24);
    assert_eq!(upstream_msg_hits.load(Ordering::Relaxed), 36);
    assert_eq!(upstream_resp_hits.load(Ordering::Relaxed), 12);

    // Token accounting:
    // - 24 Chat streams (gpt-4o): input=100, output=50, cache_read=20 (0.5x)
    // - 12 Responses streams (gpt-4o): input=100, output=50, cache_read=0
    // - 36 Messages streams (claude-sonnet-4-20250514):
    //     Anthropic total input = 100 + 20 + 10 = 130, output = 50, cache_read = 20 (0.1x), cache_write = 10 (1.25x)
    let expected_input: u64 = 24 * 100 + 12 * 100 + 36 * 130; // 8,280
    let expected_output: u64 = 72 * 50; // 3,600
    let expected_cache_read: u64 = 24 * 20 + 36 * 20; // 1,200
    let expected_cache_write: u64 = 36 * 10; // 360

    // Exact USD calculation:
    // - Chat gpt-4o (24x): ((80 + 20*0.5)/1e6 * 2.0) + (50/1e6 * 8.0) = 0.00018 + 0.00040 = 0.00058
    // - Responses gpt-4o (12x): (100/1e6 * 2.0) + (50/1e6 * 8.0) = 0.00020 + 0.00040 = 0.00060
    // - Messages claude-sonnet-4 (36x): ((100 + 20*0.1 + 10*1.25)/1e6 * 3.0) + (50/1e6 * 15.0)
    //     = (114.5/1e6 * 3.0) + 0.00075 = 0.0003435 + 0.00075 = 0.0010935
    let expected_usd = 24.0 * 0.00058 + 12.0 * 0.00060 + 36.0 * 0.0010935;

    let totals = &status["usage_ledger"]["totals"];
    assert_eq!(totals["requests"].as_u64(), Some(72));
    assert_eq!(totals["success"].as_u64(), Some(72));
    assert_eq!(totals["errors"].as_u64(), Some(0));
    assert_eq!(totals["input_tokens"].as_u64(), Some(expected_input));
    assert_eq!(totals["output_tokens"].as_u64(), Some(expected_output));
    assert_eq!(
        totals["cache_read_tokens"].as_u64(),
        Some(expected_cache_read)
    );
    assert_eq!(
        totals["cache_write_tokens"].as_u64(),
        Some(expected_cache_write)
    );
    let actual_usd = totals["cost_usd"].as_f64().unwrap();
    assert!(
        (actual_usd - expected_usd).abs() < 1e-7,
        "USD mismatch: actual={actual_usd}, expected={expected_usd}"
    );
    assert_eq!(status["usage_ledger"]["disk_synced"].as_bool(), Some(true));
    assert_eq!(status["usage_ledger"]["dropped_events"].as_u64(), Some(0));

    // Verify task budget matches exact 72 requests and exact tokens.
    let tasks = status["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["id"].as_str(), Some("ci-hotpath-task"));
    assert_eq!(tasks[0]["requests"]["used"].as_u64(), Some(72));
    assert_eq!(
        tasks[0]["model_tokens"]["input"].as_u64(),
        Some(expected_input)
    );
    assert_eq!(
        tasks[0]["model_tokens"]["output"].as_u64(),
        Some(expected_output)
    );

    // Verify usage.jsonl on disk has exactly 72 valid JSONL entries (zero lost/corrupted writes).
    let jsonl = fs::read_to_string(config_dir(dir.path()).join("usage.jsonl")).unwrap();
    let valid_lines: Vec<Value> = jsonl
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("valid jsonl line"))
        .collect();
    assert_eq!(valid_lines.len(), 72);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mixed_streams_json_and_failover_preserve_wire_and_ledger_at_60_concurrency() {
    const CLIENT_REQUESTS: u64 = 60;
    const FAILOVER_ATTEMPTS: u64 = 20;
    const CHAT_JSON: &str = r#"{"id":"chat-json","object":"chat.completion","model":"gpt-4o","choices":[{"index":0,"message":{"role":"assistant","content":"Tokyo"},"finish_reason":"stop"}],"usage":{"prompt_tokens":100,"completion_tokens":50,"total_tokens":150}}"#;

    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                match headers
                    .get(header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                {
                    Some("Bearer mock-429") => {
                        (StatusCode::TOO_MANY_REQUESTS, "{}").into_response()
                    }
                    Some("Bearer mock-503") => {
                        (StatusCode::SERVICE_UNAVAILABLE, "{}").into_response()
                    }
                    _ if body["stream"] == true => {
                        fragmented_sse_response(CHAT_SSE_WITH_TOOLS, &[13, 23, 3])
                    }
                    _ => ([(header::CONTENT_TYPE, "application/json")], CHAT_JSON).into_response(),
                }
            }),
        )
        .route(
            "/v1/messages",
            post(|| async { fragmented_sse_response(MESSAGES_SSE_WITH_TOOLS, &[17, 7, 37]) }),
        )
        .route(
            "/v1/responses",
            post(|| async { fragmented_sse_response(RESPONSES_SSE_WITH_TOOLS, &[23, 4, 43]) }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    let doctor: Value = serde_json::from_str(&run_cli_ok(
        home.path(),
        &["doctor", "--offline", "--clients-only", "--json"],
    ))
    .unwrap();
    let client_paths = doctor["client_paths"].as_object().unwrap();
    assert_eq!(client_paths.len(), 4);
    assert!(
        client_paths
            .values()
            .all(|value| std::path::Path::new(value.as_str().unwrap()).starts_with(home.path()))
    );
    for (name, key) in [
        ("primary-429", "mock-429"),
        ("primary-503", "mock-503"),
        ("backup", "mock-backup"),
    ] {
        run_cli_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                "openai",
                "--base-url",
                &upstream,
                "--api-key",
                key,
            ],
        );
    }
    for code in [429, 503] {
        run_cli_ok(
            home.path(),
            &[
                "group",
                "add",
                &format!("burst-{code}"),
                &format!("models=primary-{code}/gpt-4o,backup/gpt-4o"),
                "routing=failover",
            ],
        );
    }
    let mut gw = TestGateway::start(
        home.path(),
        &[
            "--upstream",
            &upstream,
            "--duplicate-window-ms",
            "0",
            "--failover-on-5xx",
        ],
    )
    .await;
    let client = http_client();
    let start = Arc::new(tokio::sync::Barrier::new(CLIENT_REQUESTS as usize));
    let mut requests = tokio::task::JoinSet::new();
    for i in 0..CLIENT_REQUESTS {
        let variant = i % 6;
        let (path, model, expected) = match variant {
            1 => (
                "/v1/messages",
                "claude-sonnet-4-20250514",
                MESSAGES_SSE_WITH_TOOLS,
            ),
            2 => ("/v1/responses", "gpt-4o", RESPONSES_SSE_WITH_TOOLS),
            3 => ("/v1/chat/completions", "gpt-4o", CHAT_JSON.as_bytes()),
            4 => (
                "/v1/chat/completions",
                "group/burst-429",
                CHAT_SSE_WITH_TOOLS,
            ),
            5 => (
                "/v1/chat/completions",
                "group/burst-503",
                CHAT_SSE_WITH_TOOLS,
            ),
            _ => ("/v1/chat/completions", "gpt-4o", CHAT_SSE_WITH_TOOLS),
        };
        let start = Arc::clone(&start);
        let client = client.clone();
        let url = gw.url(path);
        requests.spawn(async move {
            let prompt = format!("burst request {i}");
            let mut body = json!({"model":model, "stream":variant != 3});
            if variant == 2 {
                body["input"] = json!(prompt);
            } else {
                body["messages"] = json!([{"role":"user","content":prompt}]);
                body["max_tokens"] = json!(128);
            }
            start.wait().await;
            let response = client
                .post(url)
                .header("idempotency-key", format!("burst-{i}"))
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "request {i}");
            if variant >= 4 {
                assert_eq!(response.headers()["x-magpie-provider"], "backup");
            }
            assert_eq!(
                response.bytes().await.unwrap().as_ref(),
                expected,
                "request {i}"
            );
        });
    }
    while let Some(result) = requests.join_next().await {
        result.unwrap();
    }

    let status: Value = timeout(Duration::from_secs(5), async {
        loop {
            let status: Value = client
                .get(gw.url("/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let recent = status["recent_requests"].as_array().unwrap();
            if recent.len() == CLIENT_REQUESTS as usize
                && recent.iter().all(|row| row["output_tokens"] == 50)
                && status["usage_ledger"]["totals"]["success"] == CLIENT_REQUESTS
                && status["usage_ledger"]["disk_synced"] == true
            {
                break status;
            }
        }
    })
    .await
    .expect("ledger did not settle");
    let totals = &status["usage_ledger"]["totals"];
    assert_eq!(totals["requests"], CLIENT_REQUESTS + FAILOVER_ATTEMPTS);
    assert_eq!(totals["errors"], FAILOVER_ATTEMPTS);
    assert_eq!(totals["status_429"], 10);
    assert_eq!(totals["input_tokens"], 6_300);
    assert_eq!(totals["output_tokens"], 3_000);
    assert_eq!(status["usage_ledger"]["dropped_events"], 0);
    let recent = status["recent_requests"].as_array().unwrap();
    assert!(
        recent
            .iter()
            .zip(1..=CLIENT_REQUESTS)
            .all(|(row, seq)| row["seq"] == seq)
    );
    assert!(recent.iter().all(|row| row["status"] == 200));
    assert_eq!(
        recent
            .iter()
            .map(|row| row["input_tokens"].as_u64().unwrap())
            .sum::<u64>(),
        6_300
    );
    let jsonl = fs::read_to_string(config_dir(home.path()).join("usage.jsonl")).unwrap();
    let attempts: Vec<Value> = jsonl
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        attempts.len(),
        (CLIENT_REQUESTS + FAILOVER_ATTEMPTS) as usize
    );
    for code in [429, 503] {
        assert_eq!(
            attempts
                .iter()
                .filter(|row| row["failover"] == true && row["status"] == code)
                .count(),
            10
        );
    }
    gw.child.kill().await.unwrap();
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}

// =========================================================================
// Test 2: 64 concurrent privacy-redacted SSE streams + zero secret leakage
// =========================================================================

fn extract_placeholder(body: &[u8], prefix: &str) -> Option<String> {
    let s = std::str::from_utf8(body).ok()?;
    let start = s.find(prefix)?;
    let end_rel = s[start..].find("}}")?;
    Some(s[start..start + end_rel + 2].to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hotpath_64_concurrent_privacy_redaction_and_zero_leak_under_status_dashboard_polling() {
    const CANARY_KEY: &str = "sk-proj-run10CanarySecretKey9988776655";
    const CANARY_EMAIL: &str = "run10-canary@secret-corp.test";
    const CANARY_REFRESH: &str = "rt_run10_canary_refresh_token_abcdef1234";

    let raw_leaked_to_upstream = Arc::new(AtomicBool::new(false));
    let leak_c = Arc::clone(&raw_leaked_to_upstream);
    let leak_m = Arc::clone(&raw_leaked_to_upstream);
    let leak_r = Arc::clone(&raw_leaked_to_upstream);

    let mock_app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |req: Request| {
                let leak = Arc::clone(&leak_c);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let text = std::str::from_utf8(&body).unwrap();
                    if text.contains(CANARY_KEY)
                        || text.contains(CANARY_EMAIL)
                        || text.contains(CANARY_REFRESH)
                    {
                        leak.store(true, Ordering::SeqCst);
                    }
                    let ph = extract_placeholder(&body, "{{API_KEY_").unwrap();
                    let (a, b) = ph.split_at(ph.len() / 2);
                    let raw = format!(
                        "data: {{\"id\":\"c_p\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"restored={a}\"}},\"finish_reason\":null}}]}}\n\n\
                         data: {{\"id\":\"c_p\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{b}!\"}},\"finish_reason\":null}}]}}\n\n\
                         data: {{\"id\":\"c_p\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":50,\"completion_tokens\":20,\"total_tokens\":70}}}}\n\n\
                         data: [DONE]\n\n"
                    );
                    let bytes = Bytes::from(raw);
                    let mid = bytes.len() / 3;
                    let chunks = vec![
                        Ok::<Bytes, std::io::Error>(bytes.slice(..mid)),
                        Ok(bytes.slice(mid..)),
                    ];
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        Body::from_stream(futures_util::stream::iter(chunks)),
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/v1/messages",
            post(move |req: Request| {
                let leak = Arc::clone(&leak_m);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let text = std::str::from_utf8(&body).unwrap();
                    if text.contains(CANARY_KEY)
                        || text.contains(CANARY_EMAIL)
                        || text.contains(CANARY_REFRESH)
                    {
                        leak.store(true, Ordering::SeqCst);
                    }
                    let ph = extract_placeholder(&body, "{{API_KEY_").unwrap();
                    let (a, b) = ph.split_at(5);
                    let raw = format!(
                        "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"m_p\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-20250514\",\"content\":[],\"usage\":{{\"input_tokens\":50,\"output_tokens\":0}}}}}}\n\n\
                         event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":0,\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n\
                         event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"restored={a}\"}}}}\n\n\
                         event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{b}!\"}}}}\n\n\
                         event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":0}}\n\n\
                         event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\",\"stop_sequence\":null}},\"usage\":{{\"output_tokens\":20}}}}\n\n\
                         event: message_stop\ndata: {{\"type\":\"message_stop\"}}\n\n"
                    );
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        Body::from(raw),
                    )
                        .into_response()
                }
            }),
        )
        .route(
            "/v1/responses",
            post(move |req: Request| {
                let leak = Arc::clone(&leak_r);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let text = std::str::from_utf8(&body).unwrap();
                    if text.contains(CANARY_KEY)
                        || text.contains(CANARY_EMAIL)
                        || text.contains(CANARY_REFRESH)
                    {
                        leak.store(true, Ordering::SeqCst);
                    }
                    let ph = extract_placeholder(&body, "{{API_KEY_").unwrap();
                    let (a, b) = ph.split_at(ph.len() - 4);
                    let raw = format!(
                        "event: response.created\ndata: {{\"type\":\"response.created\",\"sequence_number\":0,\"response\":{{\"id\":\"r_p\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}}}\n\n\
                         event: response.output_item.added\ndata: {{\"type\":\"response.output_item.added\",\"sequence_number\":1,\"output_index\":0,\"item\":{{\"type\":\"message\",\"id\":\"msg_p0\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}}}\n\n\
                         event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":2,\"item_id\":\"msg_p0\",\"output_index\":0,\"content_index\":0,\"delta\":\"restored={a}\"}}\n\n\
                         event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":3,\"item_id\":\"msg_p0\",\"output_index\":0,\"content_index\":0,\"delta\":\"{b}!\"}}\n\n\
                         event: response.output_item.done\ndata: {{\"type\":\"response.output_item.done\",\"sequence_number\":4,\"output_index\":0,\"item\":{{\"type\":\"message\",\"id\":\"msg_p0\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"ok\",\"annotations\":[]}}]}}}}\n\n\
                         event: response.completed\ndata: {{\"type\":\"response.completed\",\"sequence_number\":5,\"response\":{{\"id\":\"r_p\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-4o\",\"output\":[],\"usage\":{{\"input_tokens\":50,\"output_tokens\":20,\"total_tokens\":70}}}}}}\n\n"
                    );
                    (
                        StatusCode::OK,
                        [(header::CONTENT_TYPE, "text/event-stream")],
                        Body::from(raw),
                    )
                        .into_response()
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock_app).await.unwrap();
    });

    let dir = tempfile::tempdir().unwrap();
    run_cli_ok(dir.path(), &["privacy", "on"]);

    let gw = TestGateway::start(
        dir.path(),
        &[
            "--upstream",
            &format!("http://{upstream_addr}"),
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let client = http_client();

    let stop_poll = Arc::new(AtomicBool::new(false));
    let sp = Arc::clone(&stop_poll);
    let sc = client.clone();
    let urls = [
        gw.url("/api/status"),
        gw.url("/api/recent"),
        gw.url("/api/quota"),
        gw.url("/dashboard"),
    ];
    let poll_handle = tokio::spawn(async move {
        while !sp.load(Ordering::Relaxed) {
            for u in &urls {
                let text = sc.get(u).send().await.unwrap().text().await.unwrap();
                assert!(!text.contains(CANARY_KEY), "raw key leaked in {u}");
                assert!(!text.contains(CANARY_EMAIL), "raw email leaked in {u}");
                assert!(
                    !text.contains(CANARY_REFRESH),
                    "raw refresh token leaked in {u}"
                );
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    });

    let mut handles = Vec::with_capacity(64);
    for i in 0..64usize {
        let client = client.clone();
        let prompt =
            format!("req={i} api_key={CANARY_KEY} email={CANARY_EMAIL} refresh={CANARY_REFRESH}");
        let (path, body) = match i % 3 {
            0 => (
                "/v1/chat/completions",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "messages": [{"role": "user", "content": prompt}]
                })
                .to_string(),
            ),
            1 => (
                "/v1/messages",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "max_tokens": 64,
                    "stream": true,
                    "messages": [{"role": "user", "content": prompt}]
                })
                .to_string(),
            ),
            _ => (
                "/v1/responses",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "input": prompt
                })
                .to_string(),
            ),
        };
        let url = gw.url(path);
        handles.push(tokio::spawn(async move {
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let text = resp.text().await.unwrap();
            assert!(
                text.contains(CANARY_KEY),
                "split placeholder was not restored on {path}: {text}"
            );
        }));
    }

    for h in handles {
        h.await.unwrap();
    }
    stop_poll.store(true, Ordering::Relaxed);
    poll_handle.await.unwrap();

    assert!(
        !raw_leaked_to_upstream.load(Ordering::SeqCst),
        "raw canary secret leaked to upstream"
    );

    tokio::time::sleep(Duration::from_millis(60)).await;
    let status_text = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!status_text.contains(CANARY_KEY));
    assert!(!status_text.contains(CANARY_EMAIL));
    assert!(!status_text.contains(CANARY_REFRESH));
    let status: Value = serde_json::from_str(&status_text).unwrap();
    assert_eq!(
        status["usage_ledger"]["totals"]["requests"].as_u64(),
        Some(64)
    );
    assert_eq!(
        status["usage_ledger"]["totals"]["success"].as_u64(),
        Some(64)
    );
    assert_eq!(status["privacy"]["enabled"].as_bool(), Some(true));
    assert!(
        status["privacy"]["restored_count"].as_u64().unwrap_or(0) >= 64,
        "expected >= 64 restorations, got {}",
        status["privacy"]
    );

    let jsonl = fs::read_to_string(config_dir(dir.path()).join("usage.jsonl")).unwrap();
    assert!(!jsonl.contains(CANARY_KEY));
    assert!(!jsonl.contains(CANARY_EMAIL));
    assert!(!jsonl.contains(CANARY_REFRESH));
    let stderr = gw.stderr_snapshot();
    assert!(!stderr.contains(CANARY_KEY));
    assert!(!stderr.contains(CANARY_EMAIL));
    assert!(!stderr.contains(CANARY_REFRESH));
}

// =========================================================================
// Test 3: Concurrent storm with 429/5xx failover, mid-stream truncation,
//         remote hot emergency stop, and /api/status + /dashboard reads
// =========================================================================

async fn start_raw_truncating_server() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
                // Send valid SSE headers + 1 chunk, then abruptly drop TCP without finish_reason/[DONE].
                let partial = concat!(
                    "HTTP/1.1 200 OK\r\n",
                    "Content-Type: text/event-stream\r\n",
                    "Transfer-Encoding: chunked\r\n",
                    "\r\n",
                    "82\r\n",
                    "data: {\"id\":\"trunc\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"half\"},\"finish_reason\":null}]}\n\n",
                    "\r\n"
                );
                let _ = socket.write_all(partial.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hotpath_concurrent_storm_truncation_failover_remote_kill_switch() {
    const PRIMARY_SECRET: &str = "sk-primary-run10-supersecret-1111";
    const BACKUP_SECRET: &str = "sk-backup-run10-supersecret-2222";

    let primary_hits = Arc::new(AtomicUsize::new(0));
    let backup_hits = Arc::new(AtomicUsize::new(0));

    let ph = Arc::clone(&primary_hits);
    let primary_app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request| {
            let ph = Arc::clone(&ph);
            async move {
                let n = ph.fetch_add(1, Ordering::Relaxed);
                let has_idem = req.headers().contains_key("idempotency-key");
                if has_idem && (n & 1) == 0 {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({"error": {"message": "primary overloaded"}})),
                    )
                        .into_response()
                } else {
                    (
                        StatusCode::TOO_MANY_REQUESTS,
                        [(header::RETRY_AFTER, "1")],
                        Json(json!({"error": {"message": "primary rate limited"}})),
                    )
                        .into_response()
                }
            }
        }),
    );

    let bh = Arc::clone(&backup_hits);
    let backup_app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let bh = Arc::clone(&bh);
            async move {
                bh.fetch_add(1, Ordering::Relaxed);
                fragmented_sse_response(CHAT_SSE_WITH_TOOLS, &[31, 13, 47])
            }
        }),
    );

    let slow_app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            let stream = async_stream::stream! {
                yield Ok::<Bytes, std::io::Error>(Bytes::from_static(
                    b"data: {\"id\":\"slow_1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"tick-0\"},\"finish_reason\":null}]}\n\n"
                ));
                for i in 1..60u32 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    yield Ok::<Bytes, std::io::Error>(Bytes::from(format!(
                        "data: {{\"id\":\"slow_1\",\"object\":\"chat.completion.chunk\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"tick-{i}\"}},\"finish_reason\":null}}]}}\n\n"
                    )));
                }
                yield Ok(Bytes::from_static(b"data: [DONE]\n\n"));
            };
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(stream),
            )
                .into_response()
        }),
    );

    let p_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let p_addr = p_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(p_listener, primary_app).await.unwrap();
    });

    let b_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let b_addr = b_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(b_listener, backup_app).await.unwrap();
    });

    let s_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s_addr = s_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(s_listener, slow_app).await.unwrap();
    });

    let trunc_addr = start_raw_truncating_server().await;

    let dir = tempfile::tempdir().unwrap();
    let control_dir = dir.path().join("control");
    fs::create_dir_all(&control_dir).unwrap();
    fs::write(control_dir.join("magpie-rust.gate"), b"active 1").unwrap();

    let p_url = format!("http://{p_addr}");
    let b_url = format!("http://{b_addr}");
    let t_url = format!("http://{trunc_addr}");
    let s_url = format!("http://{s_addr}");
    run_cli_ok(
        dir.path(),
        &[
            "provider",
            "add",
            "primary-p",
            "--protocol",
            "openai",
            "--base-url",
            &p_url,
            "--api-key",
            PRIMARY_SECRET,
        ],
    );
    run_cli_ok(
        dir.path(),
        &[
            "provider",
            "add",
            "backup-p",
            "--protocol",
            "openai",
            "--base-url",
            &b_url,
            "--api-key",
            BACKUP_SECRET,
        ],
    );
    run_cli_ok(
        dir.path(),
        &[
            "provider",
            "add",
            "trunc-p",
            "--protocol",
            "openai",
            "--base-url",
            &t_url,
            "--api-key",
            "sk-trunc-secret",
        ],
    );
    run_cli_ok(
        dir.path(),
        &[
            "provider",
            "add",
            "slow-p",
            "--protocol",
            "openai",
            "--base-url",
            &s_url,
            "--api-key",
            "sk-slow-secret",
        ],
    );
    run_cli_ok(
        dir.path(),
        &[
            "group",
            "add",
            "resilience",
            "models=primary-p/gpt-4o,backup-p/gpt-4o",
            "routing=failover",
        ],
    );

    let control_str = control_dir.to_string_lossy().into_owned();
    let gw = TestGateway::start(
        dir.path(),
        &[
            "--upstream",
            &b_url,
            "--failover-on-5xx",
            "--control-dir",
            &control_str,
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;

    let client = http_client();

    // Concurrent /api/status and /dashboard reader during the entire fault storm.
    let stop_poll = Arc::new(AtomicBool::new(false));
    let poll_count = Arc::new(AtomicUsize::new(0));
    let sp = Arc::clone(&stop_poll);
    let pc = Arc::clone(&poll_count);
    let sc = client.clone();
    let status_url = gw.url("/api/status");
    let dash_url = gw.url("/dashboard");
    let poll_handle = tokio::spawn(async move {
        while !sp.load(Ordering::Relaxed) {
            let s_text = sc
                .get(&status_url)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(!s_text.contains(PRIMARY_SECRET));
            assert!(!s_text.contains(BACKUP_SECRET));
            let _: Value = serde_json::from_str(&s_text).unwrap();

            let d_text = sc
                .get(&dash_url)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(!d_text.contains(PRIMARY_SECRET));
            assert!(!d_text.contains(BACKUP_SECRET));
            assert!(d_text.contains("<html") || d_text.contains("<!DOCTYPE html>"));

            pc.fetch_add(1, Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    });

    // Phase A: 48 failover requests (429 + 503 with Idempotency-Key) + 16 truncated-stream requests = 64 concurrent!
    let mut failover_handles = Vec::with_capacity(48);
    for i in 0..48usize {
        let client = client.clone();
        let url = gw.url("/v1/chat/completions");
        failover_handles.push(tokio::spawn(async move {
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .header("idempotency-key", format!("idem-storm-{i}"))
                .body(
                    json!({
                        "model": "group/resilience",
                        "stream": true,
                        "messages": [{"role": "user", "content": format!("failover {i}")}]
                    })
                    .to_string(),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers()
                    .get("x-magpie-provider")
                    .and_then(|v| v.to_str().ok()),
                Some("backup-p")
            );
            let text = resp.text().await.unwrap();
            assert!(text.contains("Tokyo"));
        }));
    }

    let mut trunc_handles = Vec::with_capacity(16);
    for i in 0..16usize {
        let client = client.clone();
        let url = gw.url("/v1/chat/completions");
        trunc_handles.push(tokio::spawn(async move {
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(
                    json!({
                        "model": "trunc-p/gpt-4o",
                        "stream": true,
                        "messages": [{"role": "user", "content": format!("trunc {i}")}]
                    })
                    .to_string(),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            // Mid-stream truncation MUST produce a body read error (never silent truncation).
            let res = resp.text().await;
            assert!(
                res.is_err(),
                "expected stream error on truncated upstream for req {i}"
            );
        }));
    }

    for h in failover_handles {
        h.await.unwrap();
    }
    for h in trunc_handles {
        h.await.unwrap();
    }
    assert_eq!(backup_hits.load(Ordering::Relaxed), 48);
    assert!(primary_hits.load(Ordering::Relaxed) >= 1);

    // Phase B: Launch 8 active slow SSE streams, then trigger remote hot emergency stop!
    let mut slow_handles = Vec::with_capacity(8);
    for i in 0..8usize {
        let client = client.clone();
        let url = gw.url("/v1/chat/completions");
        slow_handles.push(tokio::spawn(async move {
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(
                    json!({
                        "model": "slow-p/gpt-4o",
                        "stream": true,
                        "messages": [{"role": "user", "content": format!("slow {i}")}]
                    })
                    .to_string(),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let mut stream = resp.bytes_stream();
            let mut saw_first = false;
            let mut saw_err = false;
            while let Some(item) = stream.next().await {
                match item {
                    Ok(b) if !b.is_empty() => saw_first = true,
                    Ok(_) => {}
                    Err(_) => {
                        saw_err = true;
                        break;
                    }
                }
            }
            (saw_first, saw_err)
        }));
    }

    // Give the slow streams a moment to receive their first SSE tick, then trip the remote gate.
    tokio::time::sleep(Duration::from_millis(200)).await;
    fs::write(control_dir.join("magpie-rust.gate"), b"open 2").unwrap();

    // All 8 in-flight slow streams must abort promptly (well under the 15s natural duration).
    for h in slow_handles {
        let (saw_first, saw_err) = timeout(Duration::from_secs(4), h)
            .await
            .expect("remote kill switch did not abort in-flight stream promptly")
            .unwrap();
        assert!(saw_first, "slow stream should have delivered initial chunk");
        assert!(
            saw_err,
            "slow stream must terminate with error on kill switch"
        );
    }

    // Subsequent requests are immediately blocked with 503 while gate is open.
    let blocked_resp = client
        .post(gw.url("/v1/chat/completions"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(
            json!({
                "model": "backup-p/gpt-4o",
                "stream": true,
                "messages": [{"role": "user", "content": "after kill"}]
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

    stop_poll.store(true, Ordering::Relaxed);
    poll_handle.await.unwrap();
    assert!(poll_count.load(Ordering::Relaxed) >= 2);

    tokio::time::sleep(Duration::from_millis(80)).await;
    let final_status: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(final_status["gate"].as_str(), Some("open"));
    assert_eq!(
        final_status["usage_ledger"]["totals"]["success"].as_u64(),
        Some(48)
    );
    assert_eq!(
        final_status["usage_ledger"]["totals"]["input_tokens"].as_u64(),
        Some(48 * 100)
    );
    assert_eq!(
        final_status["usage_ledger"]["totals"]["output_tokens"].as_u64(),
        Some(48 * 50)
    );
    assert_eq!(
        final_status["usage_ledger"]["disk_synced"].as_bool(),
        Some(true)
    );
    assert_eq!(
        final_status["usage_ledger"]["dropped_events"].as_u64(),
        Some(0)
    );

    let stderr = gw.stderr_snapshot();
    assert!(!stderr.contains(PRIMARY_SECRET));
    assert!(!stderr.contains(BACKUP_SECRET));
}
