//! Reproducible release-mode hot-path benchmark harness for Magpie-Rust (Run 10).
//!
//! Run with:
//!   cargo test --release --test hotpath_bench -- --ignored --nocapture
//!
//! Measures on the same machine:
//! 1. Release binary size (`target/release/magpie-rust`) and cold start latency
//!    (`--version` and `serve` ready-to-listen latency).
//! 2. 50-concurrency and 100-concurrency SSE benchmarks against a high-speed local
//!    mock upstream supporting OpenAI Chat SSE, Anthropic Messages SSE, and OpenAI
//!    Responses SSE:
//!    - Direct SSE passthrough (mixed Chat + Messages + Responses)
//!    - Direct Responses SSE passthrough (stateful lifecycle validator hot path)
//!    - Cross-protocol SSE translation (Messages<->Chat, Responses<->Messages)
//!    - Privacy-enabled SSE redaction + streaming restoration
//!    - Mixed JSON + SSE (Run 28): half non-streaming Chat JSON, half streaming SSE
//!    - Fallback shapes (Run 28): Chat SSE whose frames carry Anthropic `message`
//!      (small and 8 KiB), Gemini `candidates` and repeated keys
//! 3. Concurrent `/api/status` polling during load, peak gateway RSS (MiB),
//!    and exact usage-ledger accounting verification (`requests`, `input_tokens`,
//!    `output_tokens`, `disk_synced`, `dropped_events`).
//!
//! `MAGPIE_BENCH_BIN=<path>` runs the harness against another binary.
//! `MAGPIE_BENCH_RATE=<req/s>` paces request starts so peak RSS can be
//! compared at equal load instead of at each build's maximum throughput.
//! `MAGPIE_BENCH_SCALE=<n>` multiplies each scenario's request count (default 1)
//! so A/B runs last long enough for stable percentiles.

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, Bytes},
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
    sync::Semaphore,
    time::timeout,
};

const INPUT_TOKENS_PER_REQ: u64 = 120;
const OUTPUT_TOKENS_PER_REQ: u64 = 40;
const DELTA_CHUNKS: usize = 50;

/// `MAGPIE_BENCH_BIN` benchmarks another build (for example an `origin/main`
/// baseline) with the same harness; the default is this crate's binary.
fn magpie_bin() -> &'static str {
    static BIN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        std::env::var("MAGPIE_BENCH_BIN")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_magpie-rust").to_owned())
    });
    &BIN
}

fn clean_tokio_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    cmd
}

fn clean_std_cmd(home: &Path) -> StdCommand {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    cmd
}

fn run_cli_ok(home: &Path, args: &[&str]) {
    let out = clean_std_cmd(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "cli {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(unix)]
fn sample_rss_kib(pid: u32) -> Option<u64> {
    let out = StdCommand::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .ok()
}

#[cfg(not(unix))]
fn sample_rss_kib(_pid: u32) -> Option<u64> {
    None
}

fn percentile_ms(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = (((sorted.len() - 1) as f64) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

struct MockPayloads {
    chat_chunks: Vec<Bytes>,
    messages_chunks: Vec<Bytes>,
    responses_chunks: Vec<Bytes>,
    chat_json: Bytes,
    /// Chat SSE streams whose content frames use message / candidates / repeated-key shapes.
    shape_chunks: [Vec<Bytes>; 4],
    chat_events_per_req: usize,
    messages_events_per_req: usize,
    responses_events_per_req: usize,
}

impl MockPayloads {
    fn build() -> Self {
        let mut chat_chunks = Vec::with_capacity(DELTA_CHUNKS + 4);
        chat_chunks.push(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
        ));
        for i in 0..DELTA_CHUNKS {
            chat_chunks.push(Bytes::from(format!(
                "data: {{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"chunk-{i:02} payload text \"}},\"finish_reason\":null}}]}}\n\n"
            )));
        }
        chat_chunks.push(Bytes::from_static(
            b"data: {\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        ));
        chat_chunks.push(Bytes::from(format!(
            "data: {{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[],\"usage\":{{\"prompt_tokens\":{INPUT_TOKENS_PER_REQ},\"completion_tokens\":{OUTPUT_TOKENS_PER_REQ},\"total_tokens\":{}}}}}\n\n",
            INPUT_TOKENS_PER_REQ + OUTPUT_TOKENS_PER_REQ
        )));
        chat_chunks.push(Bytes::from_static(b"data: [DONE]\n\n"));

        let mut messages_chunks = Vec::with_capacity(DELTA_CHUNKS + 5);
        messages_chunks.push(Bytes::from(format!(
            "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg_bench\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-20250514\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{{\"input_tokens\":{INPUT_TOKENS_PER_REQ},\"output_tokens\":0}}}}}}\n\n"
        )));
        messages_chunks.push(Bytes::from_static(
            b"event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        ));
        for i in 0..DELTA_CHUNKS {
            messages_chunks.push(Bytes::from(format!(
                "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"chunk-{i:02} payload text \"}}}}\n\n"
            )));
        }
        messages_chunks.push(Bytes::from_static(
            b"event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        ));
        messages_chunks.push(Bytes::from(format!(
            "event: message_delta\ndata: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\",\"stop_sequence\":null}},\"usage\":{{\"output_tokens\":{OUTPUT_TOKENS_PER_REQ}}}}}\n\n"
        )));
        messages_chunks.push(Bytes::from_static(
            b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ));

        let mut responses_chunks = Vec::with_capacity(DELTA_CHUNKS + 7);
        responses_chunks.push(Bytes::from_static(
            b"event: response.created\ndata: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"resp_bench\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
        ));
        responses_chunks.push(Bytes::from_static(
            b"event: response.in_progress\ndata: {\"type\":\"response.in_progress\",\"sequence_number\":1,\"response\":{\"id\":\"resp_bench\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
        ));
        responses_chunks.push(Bytes::from_static(
            b"event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"sequence_number\":2,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_r_0\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
        ));
        responses_chunks.push(Bytes::from_static(
            b"event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"sequence_number\":3,\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]}}\n\n",
        ));
        for i in 0..DELTA_CHUNKS {
            responses_chunks.push(Bytes::from(format!(
                "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":{},\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"delta\":\"chunk-{i:02} payload text \"}}\n\n",
                i + 4
            )));
        }
        let after = DELTA_CHUNKS + 4;
        responses_chunks.push(Bytes::from(format!(
            "event: response.output_text.done\ndata: {{\"type\":\"response.output_text.done\",\"sequence_number\":{after},\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"text\":\"ok\"}}\n\n"
        )));
        responses_chunks.push(Bytes::from(format!(
            "event: response.content_part.done\ndata: {{\"type\":\"response.content_part.done\",\"sequence_number\":{},\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"part\":{{\"type\":\"output_text\",\"text\":\"ok\",\"annotations\":[]}}}}\n\n",
            after + 1
        )));
        responses_chunks.push(Bytes::from(format!(
            "event: response.output_item.done\ndata: {{\"type\":\"response.output_item.done\",\"sequence_number\":{},\"output_index\":0,\"item\":{{\"type\":\"message\",\"id\":\"msg_r_0\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"ok\",\"annotations\":[]}}]}}}}\n\n",
            after + 2
        )));
        responses_chunks.push(Bytes::from(format!(
            "event: response.completed\ndata: {{\"type\":\"response.completed\",\"sequence_number\":{},\"response\":{{\"id\":\"resp_bench\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-4o\",\"output\":[{{\"type\":\"message\",\"id\":\"msg_r_0\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"ok\",\"annotations\":[]}}]}}],\"usage\":{{\"input_tokens\":{INPUT_TOKENS_PER_REQ},\"output_tokens\":{OUTPUT_TOKENS_PER_REQ},\"total_tokens\":{}}}}}}}\n\n",
            after + 3,
            INPUT_TOKENS_PER_REQ + OUTPUT_TOKENS_PER_REQ
        )));

        let chat_events_per_req = chat_chunks.len();
        let messages_events_per_req = messages_chunks.len();
        let responses_events_per_req = responses_chunks.len();
        let chat_json = Bytes::from(format!(
            "{{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"message\":{{\"role\":\"assistant\",\"content\":\"{}\"}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":{INPUT_TOKENS_PER_REQ},\"completion_tokens\":{OUTPUT_TOKENS_PER_REQ},\"total_tokens\":{}}}}}",
            "json payload text ".repeat(DELTA_CHUNKS),
            INPUT_TOKENS_PER_REQ + OUTPUT_TOKENS_PER_REQ
        ));
        let big = "8 KiB message text ".repeat(432);
        let shape_frames = [
            "{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"chunk payload text \"},{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"lookup\",\"input\":{\"city\":\"Kyoto\",\"days\":3}}]}".to_owned(),
            format!("{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{big}\"}}]}}"),
            "{\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"chunk payload text \"},{\"functionCall\":{\"name\":\"lookup\",\"args\":{\"city\":\"Kyoto\"}}}]},\"index\":0}]}".to_owned(),
            "{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"first \",\"content\":\"chunk payload text \"},\"finish_reason\":null}],\"choices\":[{\"index\":0,\"delta\":{\"content\":\"chunk payload text \"},\"finish_reason\":null}],\"model\":\"gpt-4o\"}".to_owned(),
        ];
        let shape_chunks = shape_frames.map(|frame| {
            let mut chunks = chat_chunks.clone();
            let frame = Bytes::from(format!("data: {frame}\n\n"));
            for chunk in &mut chunks[1..=DELTA_CHUNKS] {
                *chunk = frame.clone();
            }
            chunks
        });
        Self {
            chat_chunks,
            chat_json,
            shape_chunks,
            messages_chunks,
            responses_chunks,
            chat_events_per_req,
            messages_events_per_req,
            responses_events_per_req,
        }
    }
}

fn sse_response(chunks: Vec<Bytes>) -> axum::response::Response {
    let stream = futures_util::stream::iter(chunks.into_iter().map(Ok::<Bytes, std::io::Error>));
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
        Body::from_stream(stream),
    )
        .into_response()
}

fn extract_placeholder_from_body(body: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(body).ok()?;
    let start = s.find("{{API_KEY_")?;
    let end_rel = s[start..].find("}}")?;
    Some(s[start..start + end_rel + 2].to_owned())
}

async fn start_mock_upstream(payloads: Arc<MockPayloads>) -> SocketAddr {
    let p_chat = Arc::clone(&payloads);
    let p_msg = Arc::clone(&payloads);
    let p_resp = Arc::clone(&payloads);

    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(move |req: Request| {
                let p = Arc::clone(&p_chat);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap_or_default();
                    if let Some(ph) = extract_placeholder_from_body(&body) {
                        let mid = ph.len() / 2;
                        let (a, b) = ph.split_at(mid);
                        let mut chunks = p.chat_chunks.clone();
                        chunks[1] = Bytes::from(format!(
                            "data: {{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"secret={a}\"}},\"finish_reason\":null}}]}}\n\n"
                        ));
                        chunks[2] = Bytes::from(format!(
                            "data: {{\"id\":\"chatcmpl_bench\",\"object\":\"chat.completion.chunk\",\"created\":1735000000,\"model\":\"gpt-4o\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"{b} ok\"}},\"finish_reason\":null}}]}}\n\n"
                        ));
                        return sse_response(chunks);
                    }
                    if let Some(i) = body
                        .windows(12)
                        .position(|w| w.starts_with(b"bench-shape-"))
                        .and_then(|i| body.get(i + 12))
                        .and_then(|b| b.checked_sub(b'0'))
                        .filter(|&b| b < 4)
                    {
                        return sse_response(p.shape_chunks[i as usize].clone());
                    }
                    if !body.windows(14).any(|w| w == b"\"stream\":true") {
                        return (
                            StatusCode::OK,
                            [(header::CONTENT_TYPE, "application/json")],
                            p.chat_json.clone(),
                        )
                            .into_response();
                    }
                    sse_response(p.chat_chunks.clone())
                }
            }),
        )
        .route(
            "/v1/messages",
            post(move |req: Request| {
                let p = Arc::clone(&p_msg);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap_or_default();
                    if let Some(ph) = extract_placeholder_from_body(&body) {
                        let mid = ph.len() / 2;
                        let (a, b) = ph.split_at(mid);
                        let mut chunks = p.messages_chunks.clone();
                        chunks[2] = Bytes::from(format!(
                            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"secret={a}\"}}}}\n\n"
                        ));
                        chunks[3] = Bytes::from(format!(
                            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{b} ok\"}}}}\n\n"
                        ));
                        return sse_response(chunks);
                    }
                    sse_response(p.messages_chunks.clone())
                }
            }),
        )
        .route(
            "/v1/responses",
            post(move |req: Request| {
                let p = Arc::clone(&p_resp);
                async move {
                    let body = axum::body::to_bytes(req.into_body(), 1024 * 1024)
                        .await
                        .unwrap_or_default();
                    if let Some(ph) = extract_placeholder_from_body(&body) {
                        let mid = ph.len() / 2;
                        let (a, b) = ph.split_at(mid);
                        let mut chunks = p.responses_chunks.clone();
                        chunks[4] = Bytes::from(format!(
                            "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":4,\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"delta\":\"secret={a}\"}}\n\n"
                        ));
                        chunks[5] = Bytes::from(format!(
                            "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":5,\"item_id\":\"msg_r_0\",\"output_index\":0,\"content_index\":0,\"delta\":\"{b} ok\"}}\n\n"
                        ));
                        return sse_response(chunks);
                    }
                    sse_response(p.responses_chunks.clone())
                }
            }),
        );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
}

struct BenchGateway {
    child: Child,
    pid: u32,
    addr: SocketAddr,
    _drain: tokio::task::JoinHandle<()>,
}

impl BenchGateway {
    async fn start(home: &Path, upstream: SocketAddr) -> (Self, f64) {
        let t0 = Instant::now();
        let mut child = clean_tokio_cmd(home)
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--upstream",
                &format!("http://{upstream}"),
                "--openai-api-key",
                "sk-bench-openai",
                "--anthropic-api-key",
                "sk-bench-anthropic",
                "--duplicate-window-ms",
                "0",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let ready_line = timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v;
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .unwrap();
        let ready_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let addr: SocketAddr = ready_line["address"].as_str().unwrap().parse().unwrap();
        let drain = tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        (
            Self {
                child,
                pid,
                addr,
                _drain: drain,
            },
            ready_ms,
        )
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }
}

impl Drop for BenchGateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

#[derive(Clone, Copy)]
enum ScenarioKind {
    DirectMixed,
    DirectResponses,
    BridgeMixed,
    PrivacyMixed,
    JsonSseMixed,
    FallbackShapes,
}

impl ScenarioKind {
    fn label(self) -> &'static str {
        match self {
            Self::DirectMixed => "direct_sse_mixed",
            Self::DirectResponses => "direct_responses_sse",
            Self::BridgeMixed => "bridge_sse_mixed",
            Self::PrivacyMixed => "privacy_sse_mixed",
            Self::JsonSseMixed => "json_sse_mixed",
            Self::FallbackShapes => "fallback_shapes_sse",
        }
    }
}

struct ScenarioStats {
    name: String,
    concurrency: usize,
    requests: usize,
    total_chunks: usize,
    elapsed_s: f64,
    req_per_s: f64,
    chunks_per_s: f64,
    mib_per_s: f64,
    ttfb_p50_ms: f64,
    ttfb_p95_ms: f64,
    ttfb_p99_ms: f64,
    total_p50_ms: f64,
    total_p95_ms: f64,
    total_p99_ms: f64,
    peak_rss_mib: f64,
    status_polls: usize,
    status_p50_ms: f64,
    status_p99_ms: f64,
    ledger_ok: bool,
}

fn build_request(
    kind: ScenarioKind,
    idx: usize,
    payloads: &MockPayloads,
) -> (&'static str, String, usize, Option<&'static str>) {
    match kind {
        ScenarioKind::DirectMixed => match idx % 3 {
            0 => (
                "/v1/chat/completions",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "stream_options": { "include_usage": true },
                    "messages": [{"role": "user", "content": format!("bench direct chat {idx}")}]
                })
                .to_string(),
                payloads.chat_events_per_req,
                None,
            ),
            1 => (
                "/v1/messages",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("bench direct msg {idx}")}]
                })
                .to_string(),
                payloads.messages_events_per_req,
                None,
            ),
            _ => (
                "/v1/responses",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "input": format!("bench direct resp {idx}")
                })
                .to_string(),
                payloads.responses_events_per_req,
                None,
            ),
        },
        ScenarioKind::DirectResponses => (
            "/v1/responses",
            json!({
                "model": "gpt-4o",
                "stream": true,
                "input": format!("bench resp only {idx}")
            })
            .to_string(),
            payloads.responses_events_per_req,
            None,
        ),
        ScenarioKind::BridgeMixed => match idx % 4 {
            0 => (
                "/bridge/v1/messages",
                json!({
                    "model": "gpt-4o",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("bench bridge m2c {idx}")}]
                })
                .to_string(),
                payloads.chat_events_per_req,
                None,
            ),
            1 => (
                "/bridge/v1/chat/completions",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "stream": true,
                    "stream_options": { "include_usage": true },
                    "messages": [{"role": "user", "content": format!("bench bridge c2m {idx}")}]
                })
                .to_string(),
                payloads.messages_events_per_req,
                None,
            ),
            2 => (
                "/bridge/v1/responses",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "stream": true,
                    "input": format!("bench bridge r2m {idx}")
                })
                .to_string(),
                payloads.messages_events_per_req,
                None,
            ),
            _ => (
                "/v1/messages",
                json!({
                    "model": "mock-resp/gpt-4o",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("bench bridge m2r {idx}")}]
                })
                .to_string(),
                payloads.responses_events_per_req,
                None,
            ),
        },
        ScenarioKind::FallbackShapes => (
            "/v1/chat/completions",
            json!({
                "model": "gpt-4o",
                "stream": true,
                "messages": [{"role": "user", "content": format!("bench-shape-{} {idx}", idx % 4)}]
            })
            .to_string(),
            payloads.chat_events_per_req,
            None,
        ),
        ScenarioKind::JsonSseMixed => match idx % 4 {
            0 | 2 => (
                "/v1/chat/completions",
                json!({
                    "model": "gpt-4o",
                    "messages": [{"role": "user", "content": format!("bench json {idx}")}]
                })
                .to_string(),
                1,
                None,
            ),
            1 => (
                "/v1/chat/completions",
                json!({
                    "model": "gpt-4o",
                    "stream": true,
                    "stream_options": { "include_usage": true },
                    "messages": [{"role": "user", "content": format!("bench json-mix chat {idx}")}]
                })
                .to_string(),
                payloads.chat_events_per_req,
                None,
            ),
            _ => (
                "/v1/messages",
                json!({
                    "model": "claude-sonnet-4-20250514",
                    "max_tokens": 128,
                    "stream": true,
                    "messages": [{"role": "user", "content": format!("bench json-mix msg {idx}")}]
                })
                .to_string(),
                payloads.messages_events_per_req,
                None,
            ),
        },
        ScenarioKind::PrivacyMixed => {
            const SECRET: &str = "sk-proj-bench1234567890abcdef123456";
            match idx % 3 {
                0 => (
                    "/v1/chat/completions",
                    json!({
                        "model": "gpt-4o",
                        "stream": true,
                        "messages": [{"role": "user", "content": format!("key={SECRET} email=bench{idx}@example.com")}]
                    })
                    .to_string(),
                    payloads.chat_events_per_req,
                    Some(SECRET),
                ),
                1 => (
                    "/v1/messages",
                    json!({
                        "model": "claude-sonnet-4-20250514",
                        "max_tokens": 128,
                        "stream": true,
                        "messages": [{"role": "user", "content": format!("key={SECRET} email=bench{idx}@example.com")}]
                    })
                    .to_string(),
                    payloads.messages_events_per_req,
                    Some(SECRET),
                ),
                _ => (
                    "/v1/responses",
                    json!({
                        "model": "gpt-4o",
                        "stream": true,
                        "input": format!("key={SECRET} email=bench{idx}@example.com")
                    })
                    .to_string(),
                    payloads.responses_events_per_req,
                    Some(SECRET),
                ),
            }
        }
    }
}

async fn run_scenario(
    kind: ScenarioKind,
    concurrency: usize,
    total_requests: usize,
    upstream: SocketAddr,
    payloads: Arc<MockPayloads>,
) -> ScenarioStats {
    let dir = tempfile::tempdir().unwrap();
    if matches!(kind, ScenarioKind::PrivacyMixed) {
        run_cli_ok(dir.path(), &["privacy", "on"]);
    }
    if matches!(kind, ScenarioKind::BridgeMixed) {
        let base_url = format!("http://{upstream}");
        run_cli_ok(
            dir.path(),
            &[
                "provider",
                "add",
                "mock-resp",
                "--protocol",
                "openai-responses",
                "--base-url",
                &base_url,
                "--api-key",
                "sk-bench-resp",
            ],
        );
    }
    let (gw, _) = BenchGateway::start(dir.path(), upstream).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(concurrency + 16)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();

    // Warm up connection pools and caches (not counted in timed batch, subtracted from ledger check).
    let warmup_reqs = 16usize;
    for i in 0..warmup_reqs {
        let (path, body, _, expect_secret) = build_request(kind, 1_000_000 + i, &payloads);
        let resp = client
            .post(gw.url(path))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "warmup failed for {path}");
        let bytes = resp.bytes().await.unwrap();
        if let Some(secret) = expect_secret {
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(
                text.contains(secret),
                "privacy restore missing secret during warmup on {path}"
            );
        }
    }

    // Background /api/status poller + RSS sampler running concurrently with load.
    let stop_bg = Arc::new(AtomicBool::new(false));
    let peak_rss_kib = Arc::new(AtomicU64::new(sample_rss_kib(gw.pid).unwrap_or(0)));
    let status_latencies = Arc::new(std::sync::Mutex::new(Vec::<f64>::new()));
    let status_ok_count = Arc::new(AtomicUsize::new(0));

    let bg_stop_rss = Arc::clone(&stop_bg);
    let bg_peak_rss = Arc::clone(&peak_rss_kib);
    let gw_pid = gw.pid;
    let rss_handle = tokio::spawn(async move {
        while !bg_stop_rss.load(Ordering::Relaxed) {
            if let Some(kib) = sample_rss_kib(gw_pid) {
                bg_peak_rss.fetch_max(kib, Ordering::Relaxed);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    let bg_stop_status = Arc::clone(&stop_bg);
    let bg_status_client = client.clone();
    let status_url = gw.url("/api/status");
    let bg_status_lats = Arc::clone(&status_latencies);
    let bg_status_cnt = Arc::clone(&status_ok_count);
    let status_handle = tokio::spawn(async move {
        while !bg_stop_status.load(Ordering::Relaxed) {
            let t0 = Instant::now();
            let resp = bg_status_client.get(&status_url).send().await;
            if let Ok(r) = resp
                && r.status() == StatusCode::OK
                && r.bytes().await.is_ok()
            {
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                bg_status_lats.lock().unwrap().push(ms);
                bg_status_cnt.fetch_add(1, Ordering::Relaxed);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });

    let sem = Arc::new(Semaphore::new(concurrency));
    let mut handles = Vec::with_capacity(total_requests);
    let t_start = Instant::now();

    let rate: Option<f64> = std::env::var("MAGPIE_BENCH_RATE")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&r: &f64| r > 0.0);
    for i in 0..total_requests {
        if let Some(rate) = rate {
            tokio::time::sleep_until(
                tokio::time::Instant::from_std(t_start) + Duration::from_secs_f64(i as f64 / rate),
            )
            .await;
        }
        let permit = Arc::clone(&sem).acquire_owned().await.unwrap();
        let client = client.clone();
        let (path, body, chunks_count, expect_secret) = build_request(kind, i, &payloads);
        let url = gw.url(path);
        handles.push(tokio::spawn(async move {
            let _permit = permit;
            let req_t0 = Instant::now();
            let resp = client
                .post(&url)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "non-200 on {url}");
            let mut stream = resp.bytes_stream();
            let mut ttfb_ms: Option<f64> = None;
            let mut full_buf = Vec::with_capacity(4096);
            let mut body_bytes = 0usize;
            while let Some(item) = stream.next().await {
                let bytes = item.unwrap();
                body_bytes += bytes.len();
                if !bytes.is_empty() && ttfb_ms.is_none() {
                    ttfb_ms = Some(req_t0.elapsed().as_secs_f64() * 1000.0);
                }
                if expect_secret.is_some() {
                    full_buf.extend_from_slice(&bytes);
                }
            }
            let total_ms = req_t0.elapsed().as_secs_f64() * 1000.0;
            if let Some(secret) = expect_secret {
                let text = std::str::from_utf8(&full_buf).unwrap();
                assert!(text.contains(secret), "privacy restore missing secret");
            }
            (
                ttfb_ms.unwrap_or(total_ms),
                total_ms,
                chunks_count,
                body_bytes,
            )
        }));
    }

    let mut ttfbs = Vec::with_capacity(total_requests);
    let mut totals = Vec::with_capacity(total_requests);
    let mut total_chunks = 0usize;
    let mut total_bytes = 0usize;
    for h in handles {
        let (ttfb, total, chunks, bytes) = h.await.unwrap();
        ttfbs.push(ttfb);
        totals.push(total);
        total_chunks += chunks;
        total_bytes += bytes;
    }
    let elapsed_s = t_start.elapsed().as_secs_f64();

    stop_bg.store(true, Ordering::Relaxed);
    let _ = rss_handle.await;
    let _ = status_handle.await;

    // Wait briefly for Report::drop to finish on server side, then flush ledger and verify accuracy.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let status_json: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let expected_reqs = (warmup_reqs + total_requests) as u64;
    let expected_in = expected_reqs * INPUT_TOKENS_PER_REQ;
    let expected_out = expected_reqs * OUTPUT_TOKENS_PER_REQ;
    let actual_reqs = status_json["usage_ledger"]["totals"]["requests"]
        .as_u64()
        .unwrap_or(0);
    let actual_success = status_json["usage_ledger"]["totals"]["success"]
        .as_u64()
        .unwrap_or(0);
    let actual_in = status_json["usage_ledger"]["totals"]["input_tokens"]
        .as_u64()
        .unwrap_or(0);
    let actual_out = status_json["usage_ledger"]["totals"]["output_tokens"]
        .as_u64()
        .unwrap_or(0);
    let disk_synced = status_json["usage_ledger"]["disk_synced"]
        .as_bool()
        .unwrap_or(false);
    let dropped = status_json["usage_ledger"]["dropped_events"]
        .as_u64()
        .unwrap_or(1);

    let ledger_ok = actual_reqs == expected_reqs
        && actual_success == expected_reqs
        && actual_in == expected_in
        && actual_out == expected_out
        && disk_synced
        && dropped == 0;
    assert!(
        ledger_ok,
        "ledger mismatch on {} (c={}): expected reqs={expected_reqs} in={expected_in} out={expected_out}, got reqs={actual_reqs} ok={actual_success} in={actual_in} out={actual_out} disk_synced={disk_synced} dropped={dropped}",
        kind.label(),
        concurrency
    );

    ttfbs.sort_by(f64::total_cmp);
    totals.sort_by(f64::total_cmp);
    let mut s_lats = status_latencies.lock().unwrap().clone();
    s_lats.sort_by(f64::total_cmp);

    ScenarioStats {
        name: kind.label().to_owned(),
        concurrency,
        requests: total_requests,
        total_chunks,
        elapsed_s,
        req_per_s: total_requests as f64 / elapsed_s,
        chunks_per_s: total_chunks as f64 / elapsed_s,
        mib_per_s: total_bytes as f64 / elapsed_s / (1024.0 * 1024.0),
        ttfb_p50_ms: percentile_ms(&ttfbs, 0.50),
        ttfb_p95_ms: percentile_ms(&ttfbs, 0.95),
        ttfb_p99_ms: percentile_ms(&ttfbs, 0.99),
        total_p50_ms: percentile_ms(&totals, 0.50),
        total_p95_ms: percentile_ms(&totals, 0.95),
        total_p99_ms: percentile_ms(&totals, 0.99),
        peak_rss_mib: peak_rss_kib.load(Ordering::Relaxed) as f64 / 1024.0,
        status_polls: status_ok_count.load(Ordering::Relaxed),
        status_p50_ms: percentile_ms(&s_lats, 0.50),
        status_p99_ms: percentile_ms(&s_lats, 0.99),
        ledger_ok,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "release performance benchmark; run with `cargo test --release --test hotpath_bench -- --ignored --nocapture`"]
async fn hotpath_release_benchmark() {
    let bin_path = Path::new(magpie_bin());
    let bin_bytes = fs::metadata(bin_path).unwrap().len();
    let bin_mib = bin_bytes as f64 / (1024.0 * 1024.0);

    // 1. Cold start: --version
    let ver_home = tempfile::tempdir().unwrap();
    let mut ver_times = Vec::with_capacity(20);
    for _ in 0..20 {
        let t0 = Instant::now();
        let out = clean_std_cmd(ver_home.path())
            .arg("--version")
            .output()
            .unwrap();
        assert!(out.status.success());
        ver_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    ver_times.sort_by(f64::total_cmp);

    // 2. Cold start: gateway ready-to-listen
    let payloads = Arc::new(MockPayloads::build());
    let upstream = start_mock_upstream(Arc::clone(&payloads)).await;
    let mut ready_times = Vec::with_capacity(10);
    for _ in 0..10 {
        let h = tempfile::tempdir().unwrap();
        let (gw, ready_ms) = BenchGateway::start(h.path(), upstream).await;
        ready_times.push(ready_ms);
        drop(gw);
    }
    ready_times.sort_by(f64::total_cmp);

    println!("\n=== MAGPIE-RUST HOTPATH BENCHMARK ===");
    println!("binary_path: {}", bin_path.display());
    println!("binary_bytes: {bin_bytes} ({bin_mib:.2} MiB)");
    println!(
        "cold_start_version_ms: p50={:.2} p95={:.2} min={:.2}",
        percentile_ms(&ver_times, 0.50),
        percentile_ms(&ver_times, 0.95),
        ver_times[0]
    );
    println!(
        "cold_start_ready_ms:   p50={:.2} p95={:.2} min={:.2}",
        percentile_ms(&ready_times, 0.50),
        percentile_ms(&ready_times, 0.95),
        ready_times[0]
    );

    let plan = [
        (ScenarioKind::DirectMixed, 50usize, 1500usize),
        (ScenarioKind::DirectMixed, 100usize, 2400usize),
        (ScenarioKind::DirectResponses, 50usize, 1500usize),
        (ScenarioKind::DirectResponses, 100usize, 2400usize),
        (ScenarioKind::BridgeMixed, 50usize, 1500usize),
        (ScenarioKind::BridgeMixed, 100usize, 2400usize),
        (ScenarioKind::PrivacyMixed, 50usize, 1500usize),
        (ScenarioKind::PrivacyMixed, 100usize, 2400usize),
        (ScenarioKind::JsonSseMixed, 50usize, 1500usize),
        (ScenarioKind::JsonSseMixed, 100usize, 2400usize),
        (ScenarioKind::FallbackShapes, 50usize, 1500usize),
        (ScenarioKind::FallbackShapes, 100usize, 2400usize),
    ];
    let scale: usize = std::env::var("MAGPIE_BENCH_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(1);

    let mut results = Vec::with_capacity(plan.len());
    for (kind, conc, reqs) in plan {
        let stats = run_scenario(kind, conc, reqs * scale, upstream, Arc::clone(&payloads)).await;
        results.push(stats);
    }

    println!(
        "\n{:<22} {:>4} {:>5} {:>8} {:>10} {:>7} {:>19} {:>19} {:>8} {:>13} {:>6}",
        "scenario",
        "conc",
        "reqs",
        "req/s",
        "chunks/s",
        "MiB/s",
        "ttfb p50/p95/p99ms",
        "tot  p50/p95/p99ms",
        "rss MiB",
        "status p50/99",
        "ledger"
    );
    println!("{}", "-".repeat(134));
    for r in &results {
        println!(
            "{:<22} {:>4} {:>5} {:>8.1} {:>10.0} {:>7.2} {:>5.2}/{:>5.2}/{:>6.2} {:>5.2}/{:>5.2}/{:>6.2} {:>8.2} {:>5.2}/{:>6.2} ({:>2}) {:>6}",
            r.name,
            r.concurrency,
            r.requests,
            r.req_per_s,
            r.chunks_per_s,
            r.mib_per_s,
            r.ttfb_p50_ms,
            r.ttfb_p95_ms,
            r.ttfb_p99_ms,
            r.total_p50_ms,
            r.total_p95_ms,
            r.total_p99_ms,
            r.peak_rss_mib,
            r.status_p50_ms,
            r.status_p99_ms,
            r.status_polls,
            if r.ledger_ok { "OK" } else { "FAIL" },
        );
    }

    let summary_json = json!({
        "binary_bytes": bin_bytes,
        "binary_mib": (bin_mib * 100.0).round() / 100.0,
        "cold_start_version_p50_ms": (percentile_ms(&ver_times, 0.50) * 100.0).round() / 100.0,
        "cold_start_version_p95_ms": (percentile_ms(&ver_times, 0.95) * 100.0).round() / 100.0,
        "cold_start_ready_p50_ms": (percentile_ms(&ready_times, 0.50) * 100.0).round() / 100.0,
        "cold_start_ready_p95_ms": (percentile_ms(&ready_times, 0.95) * 100.0).round() / 100.0,
        "scenarios": results.iter().map(|r| json!({
            "name": r.name,
            "concurrency": r.concurrency,
            "requests": r.requests,
            "total_chunks": r.total_chunks,
            "elapsed_s": (r.elapsed_s * 1000.0).round() / 1000.0,
            "req_per_s": (r.req_per_s * 10.0).round() / 10.0,
            "chunks_per_s": r.chunks_per_s.round(),
            "mib_per_s": (r.mib_per_s * 100.0).round() / 100.0,
            "ttfb_p50_ms": (r.ttfb_p50_ms * 100.0).round() / 100.0,
            "ttfb_p95_ms": (r.ttfb_p95_ms * 100.0).round() / 100.0,
            "ttfb_p99_ms": (r.ttfb_p99_ms * 100.0).round() / 100.0,
            "total_p50_ms": (r.total_p50_ms * 100.0).round() / 100.0,
            "total_p95_ms": (r.total_p95_ms * 100.0).round() / 100.0,
            "total_p99_ms": (r.total_p99_ms * 100.0).round() / 100.0,
            "peak_rss_mib": (r.peak_rss_mib * 100.0).round() / 100.0,
            "status_polls": r.status_polls,
            "status_p50_ms": (r.status_p50_ms * 100.0).round() / 100.0,
            "status_p99_ms": (r.status_p99_ms * 100.0).round() / 100.0,
            "ledger_ok": r.ledger_ok,
        })).collect::<Vec<_>>(),
    });
    println!("\nBENCH_JSON={summary_json}");
}
