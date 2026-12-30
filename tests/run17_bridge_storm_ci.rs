//! Run 17 CI coverage for the SSE scanner and usage-window hot paths.
//!
//! One gateway serves 64 concurrent requests across all seven protocol paths
//! (three direct, four translated) plus 429 and 503 failover groups, while
//! `/api/status` is polled. Upstream bodies are written byte by byte so every
//! multi-byte UTF-8 character and every JSON key is split across TCP reads.
//! Some keys use `\u` escapes, which the scanners must decode into owned
//! strings. The test checks each client body, ledger totals, and every
//! `usage.jsonl` row, and then checks that status windows stay exact once
//! enough rows exist for cached batch summaries to be used.

use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

const CLIENT_ENV: [&str; 5] = [
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "XDG_CONFIG_HOME",
    "OPENCODE_CONFIG",
    "GEMINI_CLI_HOME",
];
const INPUT: u64 = 90;
const OUTPUT: u64 = 30;
/// Every fragment has 2-, 3- and 4-byte UTF-8 sequences and a JSON escape.
const FRAGMENTS: [&str; 4] = ["Grüße ", "数据流 ", "🚀\"q\" ", "naïve\\n"];

fn text() -> String {
    FRAGMENTS.concat()
}

/// Writes `key` with its first character as a JSON unicode escape, so the
/// scanner cannot borrow it from the input and must decode an owned copy.
fn escaped(key: &str) -> String {
    let first = key.chars().next().unwrap();
    format!("\\u{:04x}{}", u32::from(first), &key[first.len_utf8()..])
}

fn command(home: &Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (key, _) in std::env::vars() {
        if key.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(key);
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

fn cli(home: &Path, args: &[&str]) -> String {
    let out = command(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct Gateway {
    child: Child,
    addr: SocketAddr,
}

impl Gateway {
    async fn start(home: &Path, upstream: &str) -> Self {
        let mut child = Command::from(command(home))
            .args(["serve", "--listen", "127.0.0.1:0", "--upstream", upstream])
            .args(["--openai-api-key", "run17-openai"])
            .args(["--anthropic-api-key", "run17-anthropic"])
            .args(["--duplicate-window-ms", "0", "--failover-on-5xx"])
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
            panic!("gateway exited before listening");
        })
        .await
        .expect("gateway did not listen within 10s");
        // Keep draining stderr so request logs never block the gateway.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self { child, addr }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    async fn stop(mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            // SIGTERM lets the ledger flusher finish before exit.
            unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        }
        let _ = timeout(Duration::from_secs(10), self.child.wait()).await;
        let _ = self.child.start_kill();
    }
}

fn sse(event: Option<&str>, data: &str) -> String {
    match event {
        Some(name) => format!("event: {name}\ndata: {data}\n\n"),
        None => format!("data: {data}\n\n"),
    }
}

/// Upstream bodies. Keys are written as `\u` escapes in a few places so the
/// scanners must take their owned-key path as well as the borrowed one.
fn chat_stream() -> String {
    let mut out = sse(
        None,
        r#"{"id":"c1","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}"#,
    );
    for (i, part) in FRAGMENTS.iter().enumerate() {
        let key = if i == 1 {
            escaped("content")
        } else {
            "content".to_owned()
        };
        let value = serde_json::to_string(part).unwrap();
        out += &sse(
            None,
            &format!(
                r#"{{"id":"c1","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{{"index":0,"delta":{{"{key}":{value}}},"finish_reason":null}}]}}"#
            ),
        );
    }
    out += &sse(
        None,
        r#"{"id":"c1","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
    );
    out += &sse(
        None,
        &format!(
            r#"{{"id":"c1","object":"chat.completion.chunk","created":1,"model":"gpt-4o","choices":[],"{usage}":{{"prompt_tokens":{INPUT},"completion_tokens":{OUTPUT},"total_tokens":{}}}}}"#,
            INPUT + OUTPUT,
            usage = escaped("usage")
        ),
    );
    out + "data: [DONE]\n\n"
}

fn messages_stream() -> String {
    let mut out = sse(
        Some("message_start"),
        &format!(
            r#"{{"type":"message_start","message":{{"id":"m1","type":"message","role":"assistant","model":"claude-sonnet-4-20250514","content":[],"stop_reason":null,"stop_sequence":null,"usage":{{"input_tokens":{INPUT},"output_tokens":0}}}}}}"#
        ),
    );
    out += &sse(
        Some("content_block_start"),
        r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
    );
    for (i, part) in FRAGMENTS.iter().enumerate() {
        let key = if i == 2 {
            escaped("text")
        } else {
            "text".to_owned()
        };
        let value = serde_json::to_string(part).unwrap();
        out += &sse(
            Some("content_block_delta"),
            &format!(
                r#"{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","{key}":{value}}}}}"#
            ),
        );
    }
    out += &sse(
        Some("content_block_stop"),
        r#"{"type":"content_block_stop","index":0}"#,
    );
    out += &sse(
        Some("message_delta"),
        &format!(
            r#"{{"type":"message_delta","delta":{{"stop_reason":"end_turn","stop_sequence":null}},"usage":{{"output_tokens":{OUTPUT}}}}}"#
        ),
    );
    out + &sse(Some("message_stop"), r#"{"type":"message_stop"}"#)
}

fn responses_stream() -> String {
    let text = serde_json::to_string(&text()).unwrap();
    let mut seq = 0;
    let mut next = || {
        seq += 1;
        seq - 1
    };
    let item =
        r#"{"id":"msg1","type":"message","role":"assistant","status":"in_progress","content":[]}"#;
    let done = format!(
        r#"{{"id":"msg1","type":"message","role":"assistant","status":"completed","content":[{{"type":"output_text","text":{text},"annotations":[]}}]}}"#
    );
    let mut out = sse(
        Some("response.created"),
        &format!(
            r#"{{"type":"response.created","sequence_number":{},"response":{{"id":"r1","object":"response","status":"in_progress","model":"gpt-4o","output":[]}}}}"#,
            next()
        ),
    );
    out += &sse(
        Some("response.output_item.added"),
        &format!(
            r#"{{"type":"response.output_item.added","sequence_number":{},"output_index":0,"item":{item}}}"#,
            next()
        ),
    );
    out += &sse(
        Some("response.content_part.added"),
        &format!(
            r#"{{"type":"response.content_part.added","sequence_number":{},"item_id":"msg1","output_index":0,"content_index":0,"part":{{"type":"output_text","text":"","annotations":[]}}}}"#,
            next()
        ),
    );
    for (i, part) in FRAGMENTS.iter().enumerate() {
        let key = if i == 3 {
            escaped("delta")
        } else {
            "delta".to_owned()
        };
        let value = serde_json::to_string(part).unwrap();
        out += &sse(
            Some("response.output_text.delta"),
            &format!(
                r#"{{"type":"response.output_text.delta","sequence_number":{},"item_id":"msg1","output_index":0,"content_index":0,"{key}":{value}}}"#,
                next()
            ),
        );
    }
    out += &sse(
        Some("response.output_text.done"),
        &format!(
            r#"{{"type":"response.output_text.done","sequence_number":{},"item_id":"msg1","output_index":0,"content_index":0,"text":{text}}}"#,
            next()
        ),
    );
    out += &sse(
        Some("response.content_part.done"),
        &format!(
            r#"{{"type":"response.content_part.done","sequence_number":{},"item_id":"msg1","output_index":0,"content_index":0,"part":{{"type":"output_text","text":{text},"annotations":[]}}}}"#,
            next()
        ),
    );
    out += &sse(
        Some("response.output_item.done"),
        &format!(
            r#"{{"type":"response.output_item.done","sequence_number":{},"output_index":0,"item":{done}}}"#,
            next()
        ),
    );
    out + &sse(
        Some("response.completed"),
        &format!(
            r#"{{"type":"response.completed","sequence_number":{},"response":{{"id":"r1","object":"response","status":"completed","model":"gpt-4o","output":[{done}],"usage":{{"input_tokens":{INPUT},"output_tokens":{OUTPUT},"total_tokens":{}}}}}}}"#,
            next(),
            INPUT + OUTPUT
        ),
    )
}

/// One body frame per byte, so every UTF-8 sequence and key is split.
fn byte_stream(body: String) -> Response {
    let frames = body
        .into_bytes()
        .into_iter()
        .map(|b| Ok::<_, std::io::Error>(Bytes::from(vec![b])));
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(futures_util::stream::iter(frames)),
    )
        .into_response()
}

#[derive(Default)]
struct Upstream {
    hits: [AtomicUsize; 3],
    faults: [AtomicUsize; 2],
}

async fn upstream(addr_out: &mut String) -> Arc<Upstream> {
    let state = Arc::new(Upstream::default());
    let fail = |state: &Upstream, headers: &HeaderMap| -> Option<Response> {
        let code = match headers.get(header::AUTHORIZATION)?.to_str().ok()? {
            "Bearer run17-429" => 0,
            "Bearer run17-503" => 1,
            _ => return None,
        };
        state.faults[code].fetch_add(1, Ordering::Relaxed);
        let status = [
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ][code];
        Some((status, Json(json!({"error":{"message":"injected"}}))).into_response())
    };
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(
                move |State(s): State<Arc<Upstream>>, headers: HeaderMap| async move {
                    if let Some(r) = fail(&s, &headers) {
                        return r;
                    }
                    s.hits[0].fetch_add(1, Ordering::Relaxed);
                    byte_stream(chat_stream())
                },
            ),
        )
        .route(
            "/v1/messages",
            post(|State(s): State<Arc<Upstream>>| async move {
                s.hits[1].fetch_add(1, Ordering::Relaxed);
                byte_stream(messages_stream())
            }),
        )
        .route(
            "/v1/responses",
            post(|State(s): State<Arc<Upstream>>| async move {
                s.hits[2].fetch_add(1, Ordering::Relaxed);
                byte_stream(responses_stream())
            }),
        )
        .with_state(Arc::clone(&state));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    *addr_out = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    state
}

/// Text visible to a client, read from its own SSE dialect.
fn visible_text(path: &str, body: &str) -> String {
    let mut out = String::new();
    for block in body.split("\n\n") {
        let Some(data) = block.lines().find_map(|l| l.strip_prefix("data: ")) else {
            continue;
        };
        if data == "[DONE]" {
            continue;
        }
        let v: Value = serde_json::from_str(data).unwrap();
        let piece = if path.ends_with("/chat/completions") {
            v["choices"][0]["delta"]["content"].as_str()
        } else if path.ends_with("/messages") {
            (v["type"] == "content_block_delta")
                .then(|| v["delta"]["text"].as_str())
                .flatten()
        } else {
            (v["type"] == "response.output_text.delta")
                .then(|| v["delta"].as_str())
                .flatten()
        };
        out += piece.unwrap_or_default();
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_bridge_storm_with_split_utf8_and_exact_ledger() {
    // (client path, model, provider recorded in the ledger, fault group)
    let variants: [(&str, &str, &str, Option<u16>); 9] = [
        ("/v1/chat/completions", "gpt-4o", "", None),
        ("/v1/messages", "claude-sonnet-4-20250514", "", None),
        ("/v1/responses", "gpt-4o", "", None),
        ("/bridge/v1/messages", "gpt-4o", "", None),
        (
            "/bridge/v1/chat/completions",
            "claude-sonnet-4-20250514",
            "",
            None,
        ),
        ("/bridge/v1/responses", "claude-sonnet-4-20250514", "", None),
        ("/v1/messages", "resp/gpt-4o", "resp", None),
        (
            "/v1/chat/completions",
            "group/fault-429",
            "backup",
            Some(429),
        ),
        (
            "/v1/chat/completions",
            "group/fault-503",
            "backup",
            Some(503),
        ),
    ];
    const REQUESTS: usize = 9 * 16;
    const CONCURRENCY: usize = 64;

    let mut upstream_url = String::new();
    let mock = upstream(&mut upstream_url).await;
    let home = tempfile::tempdir().unwrap();
    let doctor: Value = serde_json::from_str(&cli(
        home.path(),
        &["doctor", "--offline", "--clients-only", "--json"],
    ))
    .unwrap();
    let paths = doctor["client_paths"].as_object().unwrap();
    assert!(paths.len() >= 4);
    for path in paths.values() {
        assert!(Path::new(path.as_str().unwrap()).starts_with(home.path()));
    }
    for (name, protocol, key) in [
        ("fault-429", "openai", "run17-429"),
        ("fault-503", "openai", "run17-503"),
        ("backup", "openai", "run17-backup"),
        ("resp", "openai-responses", "run17-resp"),
    ] {
        cli(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                protocol,
                "--base-url",
                &upstream_url,
                "--api-key",
                key,
            ],
        );
    }
    for code in [429, 503] {
        cli(
            home.path(),
            &[
                "group",
                "add",
                &format!("fault-{code}"),
                &format!("models=fault-{code}/gpt-4o,backup/gpt-4o"),
                "routing=failover",
            ],
        );
    }

    let gw = Gateway::start(home.path(), &upstream_url).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(CONCURRENCY)
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let polls = Arc::new(AtomicUsize::new(0));
    let poller = {
        let (client, url, stop, polls) = (
            client.clone(),
            gw.url("/api/status"),
            Arc::clone(&stop),
            Arc::clone(&polls),
        );
        tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                let res = client.get(&url).send().await.unwrap();
                assert_eq!(res.status(), StatusCode::OK);
                let body: Value = res.json().await.unwrap();
                assert!(body["usage_windows"]["today"]["requests"].is_u64());
                polls.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };

    let expected_text = text();
    let gate = Arc::new(tokio::sync::Semaphore::new(CONCURRENCY));
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..REQUESTS {
        let (path, model, _, fault) = variants[i % variants.len()];
        let (client, gate, url, expected_text) = (
            client.clone(),
            Arc::clone(&gate),
            gw.url(path),
            expected_text.clone(),
        );
        tasks.spawn(async move {
            let _permit = gate.acquire_owned().await.unwrap();
            let prompt = format!("run17 storm {i}");
            let mut body = json!({"model": model, "stream": true});
            if path.ends_with("/responses") {
                body["input"] = json!(prompt);
            } else {
                body["messages"] = json!([{"role": "user", "content": prompt}]);
                body["max_tokens"] = json!(64);
            }
            let res = client
                .post(url)
                .header("idempotency-key", format!("run17-{i}"))
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path} {model}");
            if fault.is_some() {
                assert_eq!(res.headers()["x-magpie-provider"], "backup");
                assert!(res.headers().contains_key("x-magpie-failover-from"));
            }
            let raw = res.bytes().await.unwrap();
            let body = std::str::from_utf8(&raw).expect("client body is valid UTF-8");
            assert_eq!(
                visible_text(path, body),
                expected_text,
                "{path} {model}: {body}"
            );
            let direct = match (path, model) {
                ("/v1/chat/completions", "gpt-4o") => Some(chat_stream()),
                ("/v1/messages", "claude-sonnet-4-20250514") => Some(messages_stream()),
                ("/v1/responses", "gpt-4o") => Some(responses_stream()),
                _ => None,
            };
            if let Some(direct) = direct {
                assert_eq!(body, direct, "direct passthrough changed bytes on {path}");
            }
        });
    }
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    stop.store(true, Ordering::Relaxed);
    poller.await.unwrap();
    assert!(polls.load(Ordering::Relaxed) > 0);

    let per_variant = REQUESTS / variants.len();
    let faults = [
        mock.faults[0].load(Ordering::Relaxed),
        mock.faults[1].load(Ordering::Relaxed),
    ];
    assert_eq!(faults, [per_variant, per_variant]);
    // Chat: direct, bridged Messages, two failover groups. Messages: direct,
    // bridged Chat and Responses. Responses: direct and bridged Messages.
    let hits: Vec<_> = mock
        .hits
        .iter()
        .map(|h| h.load(Ordering::Relaxed))
        .collect();
    assert_eq!(hits, [4 * per_variant, 3 * per_variant, 2 * per_variant]);

    let status: Value = client
        .get(gw.url("/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ledger = &status["usage_ledger"];
    let attempts = (REQUESTS + 2 * per_variant) as u64;
    assert_eq!(ledger["totals"]["requests"], attempts);
    assert_eq!(ledger["totals"]["success"], REQUESTS as u64);
    assert_eq!(ledger["totals"]["errors"], 2 * per_variant as u64);
    assert_eq!(ledger["totals"]["status_429"], per_variant as u64);
    assert_eq!(ledger["totals"]["status_503"], per_variant as u64);
    assert_eq!(ledger["totals"]["input_tokens"], REQUESTS as u64 * INPUT);
    assert_eq!(ledger["totals"]["output_tokens"], REQUESTS as u64 * OUTPUT);
    assert_eq!(ledger["dropped_events"], 0);
    assert_eq!(ledger["disk_synced"], true);
    let today = &status["usage_windows"]["today"];
    assert_eq!(today["requests"], attempts);
    assert_eq!(today["input_tokens"], REQUESTS as u64 * INPUT);
    assert_eq!(
        status["usage_windows"]["30d"],
        status["usage_windows"]["7d"]
    );

    // Every row is valid JSON and each (route, provider, status, tokens)
    // bucket has exactly the expected count: nothing lost or duplicated.
    let jsonl = fs::read_to_string(home.path().join(".config/magpie-rust/usage.jsonl")).unwrap();
    let mut actual = BTreeMap::<String, usize>::new();
    for line in jsonl.lines().filter(|l| !l.is_empty()) {
        let row: Value = serde_json::from_str(line).expect("valid usage.jsonl row");
        let key = format!(
            "{} {} {} {} {}",
            row["route"].as_str().unwrap(),
            row["provider"].as_str().unwrap(),
            row["status"],
            row["input_tokens"],
            row["output_tokens"]
        );
        *actual.entry(key).or_default() += 1;
    }
    let mut expected = BTreeMap::<String, usize>::new();
    for (path, _, provider, fault) in variants {
        let provider = if provider.is_empty() {
            upstream_url.as_str()
        } else {
            provider
        };
        *expected
            .entry(format!("{path} {provider} 200 {INPUT} {OUTPUT}"))
            .or_default() += per_variant;
        if let Some(code) = fault {
            *expected
                .entry(format!("{path} fault-{code} {code} 0 0"))
                .or_default() += per_variant;
        }
    }
    assert_eq!(actual, expected);
    gw.stop().await;
}

/// With hundreds of rows spread over 40 days, the windows use cached batch
/// summaries. Their totals must match a direct count of the rows on disk, and
/// a new request must show up in the next status read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_windows_stay_exact_with_cached_batch_summaries() {
    let mut upstream_url = String::new();
    let _mock = upstream(&mut upstream_url).await;
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    const ROWS: u64 = 1_500;
    let span = 40 * 86_400_000u64;
    let mut lines = String::new();
    // Rows are written oldest first, like a real ledger.
    let stamps: Vec<u64> = (0..ROWS).rev().map(|i| now - 1 - i * span / ROWS).collect();
    for (i, ms) in stamps.iter().enumerate() {
        lines += &json!({
            "time_unix_ms": ms, "provider": (["alpha", "beta"])[i % 2], "agent": "claude",
            "client": "Codex", "model": format!("m{}", i % 3), "route": "/v1/messages",
            "status": if i % 5 == 0 { 429 } else { 200 }, "failed": false, "failover": false,
            "input_bytes": 10, "output_bytes": 10, "input_tokens": 7, "output_tokens": 3,
            "estimated_input_tokens": 0, "estimated_output_tokens": 0, "cost_usd": 0.5,
            "priced": true,
        })
        .to_string();
        lines.push('\n');
    }
    fs::write(dir.join("usage.jsonl"), lines).unwrap();

    let day_start = now - now % 86_400_000;
    let count = |since: u64| stamps.iter().filter(|&&ms| ms >= since).count() as u64;
    let expect = [
        ("today", count(day_start)),
        ("7d", count(now - 7 * 86_400_000)),
        ("30d", count(now - 30 * 86_400_000)),
        ("all", ROWS),
    ];
    let gw = Gateway::start(home.path(), &upstream_url).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let windows = |status: Value| status["usage_windows"].clone();
    let read = || async {
        client
            .get(gw.url("/api/status?flush=true"))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let first = windows(read().await);
    for (name, n) in expect {
        assert_eq!(first[name]["requests"], n, "{name}");
        assert_eq!(first[name]["input_tokens"], n * 7, "{name}");
        let usd = first[name]["cost_usd"].as_f64().unwrap();
        assert!((usd - n as f64 * 0.5).abs() < 1e-6, "{name}: {usd}");
    }
    // A cached read returns the same windows.
    assert_eq!(windows(read().await), first);

    let res = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model":"gpt-4o","stream":true,"messages":[{"role":"user","content":"x"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    res.bytes().await.unwrap();
    let after = windows(read().await);
    for (name, n) in expect {
        assert_eq!(after[name]["requests"], n + 1, "{name}");
        assert_eq!(after[name]["input_tokens"], n * 7 + INPUT, "{name}");
    }
    gw.stop().await;
}
