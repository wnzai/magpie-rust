//! Run 28 hot-path CI: the per-chunk live content estimate (`inspect_content_delta`)
//! now scans SSE payloads without building a `serde_json::Value`. These tests pin
//! its observable behaviour end to end against the real gateway binary:
//!
//! 1. Paused streams: metadata-only frames never start TTFB or the token estimate,
//!    and a content frame split byte by byte (inside a multi-byte UTF-8 character,
//!    inside JSON escapes, across CRLF) advances `est_output_tokens` by exactly
//!    `ceil(content_bytes / 4)` for Chat, Messages and Responses.
//! 2. A 90-request storm mixing fragmented SSE in three protocols, JSON,
//!    alternating 429/503 failover groups and mid-stream truncation keeps the wire
//!    bytes exact, the ledger consistent, and leaves no request in flight.

use std::{
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Stdio},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    sync::{Notify, Semaphore},
    time::{sleep, timeout},
};

const ISOLATED_VARS: [&str; 5] = [
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "OPENCODE_CONFIG",
    "GEMINI_CLI_HOME",
];

fn clean_std(home: &Path) -> StdCommand {
    let mut c = StdCommand::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            c.env_remove(k);
        }
    }
    for k in ISOLATED_VARS {
        c.env_remove(k);
    }
    c.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    c
}

fn clean_tokio(home: &Path) -> Command {
    Command::from(clean_std(home))
}

fn cli_ok(home: &Path, args: &[&str]) -> String {
    let out = clean_std(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_isolated(home: &Path) {
    let doctor: Value = serde_json::from_str(&cli_ok(
        home,
        &["doctor", "--offline", "--clients-only", "--json"],
    ))
    .unwrap();
    let paths = doctor["client_paths"].as_object().unwrap();
    assert!(!paths.is_empty());
    for (name, path) in paths {
        assert!(
            Path::new(path.as_str().unwrap()).starts_with(home),
            "{name} escaped the temporary HOME: {path}"
        );
    }
}

struct Gateway {
    child: Child,
    addr: SocketAddr,
}

impl Gateway {
    async fn start(home: &Path, args: &[&str]) -> Self {
        let mut child = clean_tokio(home)
            .args(["serve", "--listen", "127.0.0.1:0"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().parse().unwrap();
                }
            }
            panic!("gateway exited before listening")
        })
        .await
        .expect("gateway did not listen within 10s");
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self { child, addr }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(128)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

async fn serve(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn sse(body: Body) -> axum::response::Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")],
        body,
    )
        .into_response()
}

/// Irregular fragments that cut through JSON tokens, UTF-8 and CRLF pairs.
fn fragmented(payload: &'static [u8], pattern: &'static [usize]) -> axum::response::Response {
    let mut chunks = Vec::new();
    let (mut off, mut i) = (0, 0);
    while off < payload.len() {
        let end = (off + pattern[i % pattern.len()].max(1)).min(payload.len());
        chunks.push(Ok::<_, std::io::Error>(Bytes::from_static(
            &payload[off..end],
        )));
        off = end;
        i += 1;
    }
    sse(Body::from_stream(futures_util::stream::iter(chunks)))
}

// ---------------------------------------------------------------------------
// Test 1: paused streams pin the live content estimate per protocol
// ---------------------------------------------------------------------------

struct Paused {
    route: &'static str,
    model: &'static str,
    /// Metadata-only frames: must not start TTFB or the estimate.
    head: &'static str,
    /// One content frame, delivered one byte per chunk.
    content: &'static str,
    /// Byte length of the content string(s) inside `content`, after JSON unescaping.
    content_bytes: u64,
    tail: &'static str,
}

const PAUSED: [Paused; 3] = [
    Paused {
        route: "/v1/chat/completions",
        model: "gpt-4o",
        head: concat!(
            ": keepalive\r\n\r\n",
            "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\r\n\r\n",
        ),
        // "Grüße 😀 \"ok\"" is 17 bytes; the escaped reasoning "ß" adds 2.
        content: "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Gr\u{fc}\u{df}e \u{1f600} \\\"ok\\\"\",\"reasoning_content\":\"\\u00df\"},\"finish_reason\":null}]}\r\n\r\n",
        content_bytes: 19,
        tail: concat!(
            "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":7,\"total_tokens\":18}}\n\n",
            "data: [DONE]\n\n",
        ),
    },
    Paused {
        route: "/v1/messages",
        model: "claude-sonnet-4-20250514",
        head: concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-20250514\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":11,\"output_tokens\":1}}}\n\n",
            "event: ping\ndata: {\"type\":\"ping\"}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        ),
        // "日本語テキスト" = 7 * 3 = 21 bytes.
        content: "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"\u{65e5}\u{672c}\u{8a9e}\u{30c6}\u{30ad}\u{30b9}\u{30c8}\"}}\r\n\r\n",
        content_bytes: 21,
        tail: concat!(
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":7}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        ),
    },
    Paused {
        route: "/v1/responses",
        model: "gpt-4o",
        head: concat!(
            "event: response.created\ndata: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"r1\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
            "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"sequence_number\":1,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
            "event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"sequence_number\":2,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]}}\n\n",
        ),
        // "naïve café" = 12 bytes; delivered escaped so the scanner must unescape.
        content: "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"sequence_number\":3,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"na\\u00efve caf\u{e9}\"}\n\n",
        content_bytes: 12,
        tail: concat!(
            "event: response.output_text.done\ndata: {\"type\":\"response.output_text.done\",\"sequence_number\":4,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"text\":\"na\u{ef}ve caf\u{e9}\"}\n\n",
            "event: response.content_part.done\ndata: {\"type\":\"response.content_part.done\",\"sequence_number\":5,\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"na\u{ef}ve caf\u{e9}\",\"annotations\":[]}}\n\n",
            "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"sequence_number\":6,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"na\u{ef}ve caf\u{e9}\",\"annotations\":[]}]}}\n\n",
            "event: response.completed\ndata: {\"type\":\"response.completed\",\"sequence_number\":7,\"response\":{\"id\":\"r1\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-4o\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"na\u{ef}ve caf\u{e9}\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":11,\"output_tokens\":7,\"total_tokens\":18}}}\n\n",
        ),
    },
];

#[derive(Clone)]
struct Gates {
    content: Arc<Notify>,
    tail: Arc<Notify>,
}

fn paused_stream(p: &'static Paused, gates: Gates) -> axum::response::Response {
    let stream = async_stream::stream! {
        yield Ok::<_, std::io::Error>(Bytes::from_static(p.head.as_bytes()));
        gates.content.notified().await;
        for i in 0..p.content.len() {
            yield Ok(Bytes::from_static(&p.content.as_bytes()[i..=i]));
            tokio::task::yield_now().await;
        }
        gates.tail.notified().await;
        yield Ok(Bytes::from_static(p.tail.as_bytes()));
    };
    sse(Body::from_stream(stream))
}

async fn only_in_flight(c: &reqwest::Client, gw: &Gateway) -> Value {
    let status: Value = c
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rows = status["in_flight_requests"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{status:#}");
    rows[0].clone()
}

async fn wait_in_flight(
    c: &reqwest::Client,
    gw: &Gateway,
    what: &str,
    ok: impl Fn(&Value) -> bool,
) -> Value {
    timeout(Duration::from_secs(10), async {
        loop {
            let status: Value = c
                .get(gw.url("/api/status"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(row) = status["in_flight_requests"]
                .as_array()
                .and_then(|r| r.first())
                && ok(row)
            {
                return row.clone();
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_streams_estimate_only_real_content_split_across_utf8_and_crlf() {
    let gates: [Gates; 3] = std::array::from_fn(|_| Gates {
        content: Arc::new(Notify::new()),
        tail: Arc::new(Notify::new()),
    });
    let (g0, g1, g2) = (gates[0].clone(), gates[1].clone(), gates[2].clone());
    let upstream = serve(
        Router::new()
            .route(
                "/v1/chat/completions",
                post(move || {
                    let g = g0.clone();
                    async move { paused_stream(&PAUSED[0], g) }
                }),
            )
            .route(
                "/v1/messages",
                post(move || {
                    let g = g1.clone();
                    async move { paused_stream(&PAUSED[1], g) }
                }),
            )
            .route(
                "/v1/responses",
                post(move || {
                    let g = g2.clone();
                    async move { paused_stream(&PAUSED[2], g) }
                }),
            ),
    )
    .await;

    let home = tempfile::tempdir().unwrap();
    assert_isolated(home.path());
    let gw = Gateway::start(
        home.path(),
        &[
            "--upstream",
            &upstream,
            "--openai-api-key",
            "sk-run28-openai",
            "--anthropic-api-key",
            "sk-run28-anthropic",
            "--duplicate-window-ms",
            "0",
        ],
    )
    .await;
    let c = client();

    for (p, gate) in PAUSED.iter().zip(&gates) {
        let mut body = json!({"model": p.model, "stream": true});
        if p.route == "/v1/responses" {
            body["input"] = json!("hi");
        } else {
            body["messages"] = json!([{"role": "user", "content": "hi"}]);
            body["max_tokens"] = json!(64);
        }
        let url = gw.url(p.route);
        let cc = c.clone();
        let request = tokio::spawn(async move {
            let response = cc.post(url).json(&body).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            response.bytes().await.unwrap()
        });

        let head_len = p.head.len() as u64;
        let row = wait_in_flight(&c, &gw, "metadata frames", |r| {
            r["bytes_out"].as_u64() == Some(head_len)
        })
        .await;
        assert_eq!(row["est_output_tokens"], 0, "{}: {row:#}", p.route);
        assert!(row.get("ttfb_ms").is_none(), "{}: {row:#}", p.route);

        gate.content.notify_one();
        let content_end = head_len + p.content.len() as u64;
        let row = wait_in_flight(&c, &gw, "content frame", |r| {
            r["bytes_out"].as_u64() == Some(content_end)
        })
        .await;
        assert_eq!(
            row["est_output_tokens"].as_u64(),
            Some(p.content_bytes.div_ceil(4)),
            "{}: {row:#}",
            p.route
        );
        assert!(
            row["ttfb_ms"].as_f64().unwrap() > 0.0,
            "{}: {row:#}",
            p.route
        );
        let again = only_in_flight(&c, &gw).await;
        assert_eq!(again["est_output_tokens"], row["est_output_tokens"]);

        gate.tail.notify_one();
        let wire = timeout(Duration::from_secs(10), request)
            .await
            .unwrap()
            .unwrap();
        let expected = [p.head, p.content, p.tail].concat();
        assert_eq!(
            std::str::from_utf8(&wire).unwrap(),
            expected,
            "{} wire bytes",
            p.route
        );
        timeout(Duration::from_secs(5), async {
            loop {
                let s: Value = c
                    .get(gw.url("/api/status"))
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if s["in_flight"] == 0 {
                    break;
                }
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("request stayed in flight");
    }
}

// ---------------------------------------------------------------------------
// Test 2: 90-request mixed storm with failover and truncation
// ---------------------------------------------------------------------------

const CHAT_SSE: &[u8] = concat!(
    ": keepalive\r\n\r\n",
    "data: {\"id\":\"s1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\r\n\r\n",
    "data: {\"id\":\"s1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Stra\u{df}e \u{1f680}\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"s1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"q\\\":\\\"\u{e9}\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"s1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
    "data: {\"id\":\"s1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[],\"usage\":{\"prompt_tokens\":30,\"completion_tokens\":9,\"total_tokens\":39}}\n\n",
    "data: [DONE]\n\n",
)
.as_bytes();

const MESSAGES_SSE: &[u8] = concat!(
    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m2\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-20250514\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":30,\"output_tokens\":1}}}\n\n",
    "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"\u{4f60}\u{597d}\\n\\\"q\\\"\"}}\r\n\r\n",
    "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":9}}\n\n",
    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
)
.as_bytes();

const RESPONSES_SSE: &[u8] = concat!(
    "event: response.created\ndata: {\"type\":\"response.created\",\"sequence_number\":0,\"response\":{\"id\":\"r2\",\"object\":\"response\",\"status\":\"in_progress\",\"model\":\"gpt-4o\",\"output\":[]}}\n\n",
    "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"sequence_number\":1,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_2\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n",
    "event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"sequence_number\":2,\"item_id\":\"msg_2\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]}}\n\n",
    "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"sequence_number\":3,\"item_id\":\"msg_2\",\"output_index\":0,\"content_index\":0,\"delta\":\"\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\"}\n\n",
    "event: response.output_text.done\ndata: {\"type\":\"response.output_text.done\",\"sequence_number\":4,\"item_id\":\"msg_2\",\"output_index\":0,\"content_index\":0,\"text\":\"\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\"}\n\n",
    "event: response.content_part.done\ndata: {\"type\":\"response.content_part.done\",\"sequence_number\":5,\"item_id\":\"msg_2\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\",\"annotations\":[]}}\n\n",
    "event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"sequence_number\":6,\"output_index\":0,\"item\":{\"type\":\"message\",\"id\":\"msg_2\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\",\"annotations\":[]}]}}\n\n",
    "event: response.completed\ndata: {\"type\":\"response.completed\",\"sequence_number\":7,\"response\":{\"id\":\"r2\",\"object\":\"response\",\"status\":\"completed\",\"model\":\"gpt-4o\",\"output\":[{\"type\":\"message\",\"id\":\"msg_2\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":30,\"output_tokens\":9,\"total_tokens\":39}}}\n\n",
)
.as_bytes();

/// Chat stream cut after the first content delta: no finish_reason, no [DONE].
const CHAT_TRUNCATED: &[u8] = concat!(
    "data: {\"id\":\"t1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"t1\",\"object\":\"chat.completion.chunk\",\"model\":\"gpt-4o\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"cut \u{1f4a5} he",
)
.as_bytes();

const CHAT_JSON: &str = r#"{"id":"j1","object":"chat.completion","model":"gpt-4o","choices":[{"index":0,"message":{"role":"assistant","content":"Grüße"},"finish_reason":"stop"}],"usage":{"prompt_tokens":30,"completion_tokens":9,"total_tokens":39}}"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ninety_request_storm_with_failover_and_truncation_keeps_wire_and_ledger_exact() {
    const TOTAL: usize = 90;
    // Kinds 0..=8, ten requests each.
    const KINDS: usize = 9;

    let upstream = serve(
        Router::new()
            .route(
                "/v1/chat/completions",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    match headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                    {
                        Some("Bearer mock-429") => (
                            StatusCode::TOO_MANY_REQUESTS,
                            [(header::CONTENT_TYPE, "application/json")],
                            r#"{"error":{"type":"rate_limit_error","message":"slow down"}}"#,
                        )
                            .into_response(),
                        Some("Bearer mock-503") => (
                            StatusCode::SERVICE_UNAVAILABLE,
                            [(header::CONTENT_TYPE, "application/json")],
                            r#"{"error":{"type":"server_error","message":"overloaded"}}"#,
                        )
                            .into_response(),
                        _ if body["messages"][0]["content"]
                            .as_str()
                            .is_some_and(|s| s.starts_with("truncate")) =>
                        {
                            fragmented(CHAT_TRUNCATED, &[7, 1, 13])
                        }
                        _ if body["stream"] == true => fragmented(CHAT_SSE, &[5, 1, 19, 2, 31]),
                        _ => ([(header::CONTENT_TYPE, "application/json")], CHAT_JSON)
                            .into_response(),
                    }
                }),
            )
            .route(
                "/v1/messages",
                post(|| async { fragmented(MESSAGES_SSE, &[3, 1, 17, 2, 29]) }),
            )
            .route(
                "/v1/responses",
                post(|| async { fragmented(RESPONSES_SSE, &[11, 1, 23, 2]) }),
            ),
    )
    .await;

    let home = tempfile::tempdir().unwrap();
    assert_isolated(home.path());
    for (name, key) in [
        ("primary-429", "mock-429"),
        ("primary-503", "mock-503"),
        ("backup", "mock-backup"),
    ] {
        cli_ok(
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
        cli_ok(
            home.path(),
            &[
                "group",
                "add",
                &format!("storm-{code}"),
                &format!("models=primary-{code}/gpt-4o,backup/gpt-4o"),
                "routing=failover",
            ],
        );
    }
    let gw = Gateway::start(
        home.path(),
        &[
            "--upstream",
            &upstream,
            "--openai-api-key",
            "sk-run28-openai",
            "--anthropic-api-key",
            "sk-run28-anthropic",
            "--duplicate-window-ms",
            "0",
            "--failover-on-5xx",
        ],
    )
    .await;
    let c = client();

    // Poll status throughout the storm so snapshots race with hot-path updates.
    let stop = Arc::new(Notify::new());
    let poller = {
        let c = c.clone();
        let url = gw.url("/api/status");
        let stop = Arc::clone(&stop);
        tokio::spawn(async move {
            let mut polls = 0usize;
            loop {
                tokio::select! {
                    _ = stop.notified() => return polls,
                    r = c.get(&url).send() => {
                        let v: Value = r.unwrap().json().await.unwrap();
                        for row in v["in_flight_requests"].as_array().unwrap() {
                            assert!(row["est_output_tokens"].as_u64().is_some());
                        }
                        polls += 1;
                    }
                }
            }
        })
    };

    let barrier = Arc::new(tokio::sync::Barrier::new(TOTAL));
    let limiter = Arc::new(Semaphore::new(TOTAL));
    let mut set = tokio::task::JoinSet::new();
    for i in 0..TOTAL {
        let kind = i % KINDS;
        let (path, model, prompt) = match kind {
            1 => ("/v1/messages", "claude-sonnet-4-20250514", "m"),
            2 => ("/v1/responses", "gpt-4o", "r"),
            3 => ("/v1/chat/completions", "gpt-4o", "json"),
            4 => ("/v1/chat/completions", "group/storm-429", "f429"),
            5 => ("/v1/chat/completions", "group/storm-503", "f503"),
            6 => ("/v1/chat/completions", "gpt-4o", "truncate"),
            7 => ("/v1/chat/completions", "group/storm-429", "json429"),
            8 => ("/v1/chat/completions", "group/storm-503", "json503"),
            _ => ("/v1/chat/completions", "gpt-4o", "c"),
        };
        let stream = !matches!(kind, 3 | 7 | 8);
        let c = c.clone();
        let url = gw.url(path);
        let barrier = Arc::clone(&barrier);
        let limiter = Arc::clone(&limiter);
        set.spawn(async move {
            let _permit = limiter.acquire().await.unwrap();
            let mut body = json!({"model": model, "stream": stream});
            if kind == 2 {
                body["input"] = json!(format!("{prompt} {i}"));
            } else {
                body["messages"] = json!([{"role": "user", "content": format!("{prompt} {i}")}]);
                body["max_tokens"] = json!(64);
            }
            barrier.wait().await;
            let r = c
                .post(url)
                .header("idempotency-key", format!("run28-{i}"))
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "request {i} kind {kind}");
            if matches!(kind, 4 | 5 | 7 | 8) {
                assert_eq!(r.headers()["x-magpie-provider"], "backup", "request {i}");
            }
            let got = r.bytes().await;
            let expected: &[u8] = match kind {
                1 => MESSAGES_SSE,
                2 => RESPONSES_SSE,
                3 | 7 | 8 => CHAT_JSON.as_bytes(),
                6 => {
                    // The cut stream must never look complete to the client.
                    let wire = got.map(|b| b.to_vec()).unwrap_or_default();
                    let text = String::from_utf8_lossy(&wire);
                    assert!(!text.contains("[DONE]"), "request {i}: {text}");
                    assert!(!text.contains("finish_reason\":\"stop"), "request {i}");
                    return kind;
                }
                _ => CHAT_SSE,
            };
            assert_eq!(got.unwrap().as_ref(), expected, "request {i} kind {kind}");
            kind
        });
    }
    let mut per_kind = [0usize; KINDS];
    while let Some(done) = set.join_next().await {
        per_kind[done.unwrap()] += 1;
    }
    assert!(per_kind.iter().all(|&n| n == TOTAL / KINDS), "{per_kind:?}");

    let per = (TOTAL / KINDS) as u64;
    let failed_attempts = 4 * per; // kinds 4, 5, 7, 8 each fail once before backup.
    let truncated = per;
    let status: Value = timeout(Duration::from_secs(10), async {
        loop {
            let s: Value = c
                .get(gw.url("/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if s["in_flight"] == 0
                && s["usage_ledger"]["disk_synced"] == true
                && s["usage_ledger"]["totals"]["requests"].as_u64()
                    == Some(TOTAL as u64 + failed_attempts)
            {
                break s;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("ledger did not settle");
    stop.notify_one();
    let polls = poller.await.unwrap();
    assert!(polls > 0);

    let ledger = &status["usage_ledger"];
    assert_eq!(ledger["dropped_events"], 0, "{ledger:#}");
    let totals = &ledger["totals"];
    assert_eq!(totals["status_429"], 2 * per, "{totals:#}");
    assert_eq!(
        totals["success"].as_u64().unwrap() + totals["errors"].as_u64().unwrap(),
        TOTAL as u64 + failed_attempts,
        "{totals:#}"
    );
    assert_eq!(
        totals["success"].as_u64(),
        Some(TOTAL as u64 - truncated),
        "{totals:#}"
    );
    assert!(status["in_flight_requests"].as_array().unwrap().is_empty());
    // Every completed request reports the upstream usage, never the live estimate.
    let recent = status["recent_requests"].as_array().unwrap();
    assert_eq!(recent.len(), TOTAL, "{recent:#?}");
    let complete: Vec<&Value> = recent.iter().filter(|r| r["status"] == 200).collect();
    assert!(
        complete.iter().filter(|r| r["output_tokens"] == 9).count() >= TOTAL - truncated as usize,
        "{recent:#?}"
    );
}
