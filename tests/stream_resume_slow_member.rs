//! yetone/magpie#11931 (mid-reply stream resume) and #11927 (slow-member
//! protection), end to end through a live gateway and local mock upstreams.

use std::{
    path::Path,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
};

fn cli_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env("MOCK_API_KEY", "sk-resume-secret")
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot"),
    );
    cmd
}

async fn cli(home: &Path, args: &[&str]) {
    let out = cli_cmd(home).args(args).output().await.unwrap();
    assert!(
        out.status.success(),
        "cli {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Gateway {
    child: Child,
    base: String,
}

impl Gateway {
    async fn start(home: &Path, extra: &[&str]) -> Self {
        let mut cmd = cli_cmd(home);
        cmd.args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ])
        .args(extra)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
        let mut child = cmd.spawn().unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = stderr.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().to_owned();
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .unwrap();
        tokio::spawn(async move { while let Ok(Some(_)) = stderr.next_line().await {} });
        Self {
            child,
            base: format!("http://{addr}"),
        }
    }
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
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
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap()
}

async fn read_request(sock: &mut TcpStream) -> (String, String) {
    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let end = loop {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            return (String::new(), String::new());
        }
        raw.extend_from_slice(&tmp[..n]);
        if let Some(p) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while raw.len() < end + len {
        let n = sock.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&tmp[..n]);
    }
    (head, String::from_utf8_lossy(&raw[end..]).into_owned())
}

const SSE_HEAD: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

async fn chunk(sock: &mut TcpStream, payload: &str) {
    let frame = format!("{:x}\r\n{payload}\r\n", payload.len());
    let _ = sock.write_all(frame.as_bytes()).await;
    let _ = sock.flush().await;
}

/// Writes the first part of a reply, then resets the connection.
async fn cut(mut sock: TcpStream, payload: &str) {
    let _ = sock.set_nodelay(true);
    let _ = sock.write_all(SSE_HEAD).await;
    chunk(&mut sock, payload).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    force_rst(sock);
}

/// Set SO_LINGER(on=1, linger=0) before dropping so the OS sends a TCP RST.
#[allow(deprecated)]
fn force_rst(sock: TcpStream) {
    let _ = sock.set_linger(Some(Duration::ZERO));
    drop(sock);
}

async fn whole(mut sock: TcpStream, payload: &str) {
    let _ = sock.write_all(SSE_HEAD).await;
    chunk(&mut sock, payload).await;
    let _ = sock.write_all(b"0\r\n\r\n").await;
}

fn sse(events: &[Value], named: bool) -> String {
    events
        .iter()
        .map(|e| {
            if named {
                format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap())
            } else {
                format!("data: {e}\n\n")
            }
        })
        .collect()
}

fn first_part(path: &str) -> String {
    match path {
        "/v1/chat/completions" => sse(
            &[
                json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello "},"finish_reason":null}]}),
                json!({"id":"c1","model":"m","choices":[{"index":0,"delta":{"content":"wor"},"finish_reason":null}]}),
            ],
            false,
        ),
        "/v1/messages" => sse(
            &[
                json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"m","content":[],"usage":{"input_tokens":5,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello "}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"wor"}}),
            ],
            true,
        ),
        _ => sse(
            &[
                json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_1","model":"m","status":"in_progress","output":[]}}),
                json!({"type":"response.output_item.added","sequence_number":1,"output_index":0,"item":{"type":"message","id":"msg_a","role":"assistant","status":"in_progress","content":[]}}),
                json!({"type":"response.content_part.added","sequence_number":2,"output_index":0,"item_id":"msg_a","content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
                json!({"type":"response.output_text.delta","sequence_number":3,"output_index":0,"item_id":"msg_a","content_index":0,"delta":"Hello "}),
                json!({"type":"response.output_text.delta","sequence_number":4,"output_index":0,"item_id":"msg_a","content_index":0,"delta":"wor"}),
            ],
            true,
        ),
    }
}

/// The continuation: it echoes the partial answer, then finishes it.
fn rest(path: &str) -> String {
    match path {
        "/v1/chat/completions" => {
            sse(
                &[
                    json!({"id":"c2","model":"m","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello wor"},"finish_reason":null}]}),
                    json!({"id":"c2","model":"m","choices":[{"index":0,"delta":{"content":"ld!"},"finish_reason":"stop"}]}),
                    json!({"id":"c2","model":"m","choices":[],"usage":{"prompt_tokens":9,"completion_tokens":3,"total_tokens":12}}),
                ],
                false,
            ) + "data: [DONE]\n\n"
        }
        "/v1/messages" => sse(
            &[
                json!({"type":"message_start","message":{"id":"msg_2","type":"message","role":"assistant","model":"m","content":[],"usage":{"input_tokens":9,"output_tokens":1}}}),
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"ld!"}}),
                json!({"type":"content_block_stop","index":0}),
                json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":3}}),
                json!({"type":"message_stop"}),
            ],
            true,
        ),
        _ => sse(
            &[
                json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_2","model":"m","status":"in_progress","output":[]}}),
                json!({"type":"response.output_item.added","sequence_number":1,"output_index":0,"item":{"type":"message","id":"msg_b","role":"assistant","status":"in_progress","content":[]}}),
                json!({"type":"response.content_part.added","sequence_number":2,"output_index":0,"item_id":"msg_b","content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
                json!({"type":"response.output_text.delta","sequence_number":3,"output_index":0,"item_id":"msg_b","content_index":0,"delta":"Hello world!"}),
                json!({"type":"response.output_text.done","sequence_number":4,"output_index":0,"item_id":"msg_b","content_index":0,"text":"Hello world!"}),
                json!({"type":"response.content_part.done","sequence_number":5,"output_index":0,"item_id":"msg_b","content_index":0,"part":{"type":"output_text","text":"Hello world!","annotations":[]}}),
                json!({"type":"response.output_item.done","sequence_number":6,"output_index":0,"item":{"type":"message","id":"msg_b","role":"assistant","status":"completed","content":[{"type":"output_text","text":"Hello world!","annotations":[]}]}}),
                json!({"type":"response.completed","sequence_number":7,"response":{"id":"resp_2","model":"m","status":"completed","output":[],"usage":{"input_tokens":9,"output_tokens":3,"total_tokens":12}}}),
            ],
            true,
        ),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    /// First request cuts mid-reply, later requests finish.
    CutOnce,
    /// Every request cuts mid-reply.
    AlwaysCut,
    /// Every request finishes.
    Finish,
}

struct Mock {
    origin: String,
    bodies: Arc<Mutex<Vec<(String, Value)>>>,
}

async fn mock(behavior: Behavior) -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bodies);
    let hits = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let seen = Arc::clone(&seen);
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                let (head, body) = read_request(&mut sock).await;
                let path = head
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .split('?')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                if path.is_empty() {
                    // TCP health check with no request.
                    return;
                }
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                seen.lock().unwrap().push((path.clone(), v));
                let n = hits.fetch_add(1, Ordering::SeqCst);
                let do_cut = match behavior {
                    Behavior::CutOnce => n == 0,
                    Behavior::AlwaysCut => true,
                    Behavior::Finish => false,
                };
                if do_cut {
                    cut(sock, &first_part(&path)).await;
                } else {
                    whole(sock, &rest(&path)).await;
                }
            });
        }
    });
    Mock { origin, bodies }
}

async fn add_provider(home: &Path, name: &str, protocol: &str, origin: &str) {
    cli(
        home,
        &[
            "provider",
            "add",
            name,
            "--protocol",
            protocol,
            "--base-url",
            origin,
            "--api-key-env",
            "MOCK_API_KEY",
            "--models",
            "m",
        ],
    )
    .await;
}

fn request(path: &str, model: &str) -> Value {
    match path {
        "/v1/chat/completions" => {
            json!({"model": model, "stream": true, "messages": [{"role": "user", "content": "say hello"}]})
        }
        "/v1/messages" => {
            json!({"model": model, "stream": true, "max_tokens": 64, "messages": [{"role": "user", "content": "say hello"}]})
        }
        _ => json!({"model": model, "stream": true, "input": "say hello"}),
    }
}

async fn send(gw: &Gateway, path: &str, model: &str) -> (String, bool) {
    let mut resp = client()
        .post(gw.url(path))
        .header("anthropic-version", "2023-06-01")
        .json(&request(path, model))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200, "{path}");
    let mut bytes = Vec::new();
    let mut errored = false;
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => bytes.extend_from_slice(&c),
            Ok(None) => break,
            Err(_) => {
                errored = true;
                break;
            }
        }
    }
    (String::from_utf8_lossy(&bytes).into_owned(), errored)
}

/// Answer text the client got, concatenated across events.
fn answer_text(path: &str, body: &str) -> String {
    let mut out = String::new();
    for line in body.lines() {
        let Some(data) = line.strip_prefix("data: ") else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        let piece = match path {
            "/v1/chat/completions" => v["choices"][0]["delta"]["content"].as_str(),
            "/v1/messages" => (v["delta"]["type"] == "text_delta")
                .then(|| v["delta"]["text"].as_str())
                .flatten(),
            _ => (v["type"] == "response.output_text.delta")
                .then(|| v["delta"].as_str())
                .flatten(),
        };
        out.push_str(piece.unwrap_or_default());
    }
    out
}

fn ends_cleanly(path: &str, body: &str) -> bool {
    match path {
        "/v1/chat/completions" => body.contains("data: [DONE]"),
        "/v1/messages" => body.contains("event: message_stop"),
        _ => body.contains("event: response.completed"),
    }
}

const PATHS: [(&str, &str); 3] = [
    ("/v1/chat/completions", "openai"),
    ("/v1/messages", "anthropic"),
    ("/v1/responses", "openai-responses"),
];

/// The same provider cuts once, then finishes the continuation.
#[tokio::test]
async fn cut_reply_resumes_on_the_same_provider_for_all_three_protocols() {
    for (path, protocol) in PATHS {
        let home = tempfile::tempdir().unwrap();
        let up = mock(Behavior::CutOnce).await;
        add_provider(home.path(), "flaky", protocol, &up.origin).await;
        let gw = Gateway::start(home.path(), &["--stream-resume"]).await;
        let (body, errored) = send(&gw, path, "flaky/m").await;
        assert!(!errored, "{path}: stream must finish after resume\n{body}");
        assert_eq!(answer_text(path, &body), "Hello world!", "{path}\n{body}");
        assert!(ends_cleanly(path, &body), "{path}\n{body}");
        let bodies = up.bodies.lock().unwrap().clone();
        assert_eq!(bodies.len(), 2, "{path}: one resume request");
        let cont = bodies[1].1.to_string();
        assert!(
            cont.contains("Hello wor"),
            "{path}: partial answer sent back: {cont}"
        );
    }
}

/// The first member keeps cutting: the next group member continues it.
#[tokio::test]
async fn cut_reply_moves_to_the_next_group_member_with_the_partial_answer() {
    for (path, protocol) in PATHS {
        let home = tempfile::tempdir().unwrap();
        let bad = mock(Behavior::AlwaysCut).await;
        let good = mock(Behavior::Finish).await;
        add_provider(home.path(), "bad", protocol, &bad.origin).await;
        add_provider(home.path(), "good", protocol, &good.origin).await;
        cli(
            home.path(),
            &[
                "group",
                "add",
                "g",
                "models=bad/m,good/m",
                "routing=failover",
            ],
        )
        .await;
        let gw = Gateway::start(home.path(), &["--stream-resume"]).await;
        let (body, errored) = send(&gw, path, "group/g").await;
        assert!(!errored, "{path}\n{body}");
        assert_eq!(answer_text(path, &body), "Hello world!", "{path}\n{body}");
        assert_eq!(
            bad.bodies.lock().unwrap().len(),
            2,
            "{path}: original + same-provider retry"
        );
        let good_bodies = good.bodies.lock().unwrap().clone();
        assert_eq!(good_bodies.len(), 1, "{path}");
        assert!(good_bodies[0].1.to_string().contains("Hello wor"), "{path}");
    }
}

/// Every try cuts: the client gets an explicit error event, never a silent end.
#[tokio::test]
async fn cut_reply_that_cannot_be_resumed_ends_with_an_explicit_error_event() {
    for (path, protocol) in PATHS {
        for resume in [true, false] {
            let home = tempfile::tempdir().unwrap();
            let up = mock(Behavior::AlwaysCut).await;
            add_provider(home.path(), "dead", protocol, &up.origin).await;
            let extra: &[&str] = if resume { &["--stream-resume"] } else { &[] };
            let gw = Gateway::start(home.path(), extra).await;
            let (body, errored) =
                tokio::time::timeout(Duration::from_secs(20), send(&gw, path, "dead/m"))
                    .await
                    .expect("stream must not hang");
            assert!(errored, "{path} resume={resume}");
            assert!(
                body.contains("upstream_stream_cut"),
                "{path} resume={resume}\n{body}"
            );
            let expected = if resume { 2 } else { 1 };
            let seen = up.bodies.lock().unwrap().clone();
            assert_eq!(
                seen.len(),
                expected,
                "{path} resume={resume} {seen:?}\n{body}"
            );
        }
    }
}

/// Mock that streams `tokens` output tokens over `secs` seconds.
async fn paced_mock(secs_per_reply: f64, hits: Arc<AtomicUsize>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                let (head, _) = read_request(&mut sock).await;
                if head.is_empty() {
                    return;
                }
                hits.fetch_add(1, Ordering::SeqCst);
                let _ = sock.set_nodelay(true);
                let _ = sock.write_all(SSE_HEAD).await;
                let steps = 4;
                for i in 0..steps {
                    let ev = json!({"id":"c","model":"m","choices":[{"index":0,"delta":{"content":format!("part{i} ")},"finish_reason":null}]});
                    chunk(&mut sock, &format!("data: {ev}\n\n")).await;
                    tokio::time::sleep(Duration::from_secs_f64(secs_per_reply / steps as f64))
                        .await;
                }
                let fin = json!({"id":"c","model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":40,"total_tokens":45}});
                chunk(&mut sock, &format!("data: {fin}\n\ndata: [DONE]\n\n")).await;
                let _ = sock.write_all(b"0\r\n\r\n").await;
            });
        }
    });
    origin
}

async fn provider_of(gw: &Gateway) -> String {
    let resp = client()
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "group/speed", "stream": true, "messages": [{"role": "user", "content": "go"}]}))
        .send()
        .await
        .unwrap();
    let p = resp.headers()["x-magpie-provider"]
        .to_str()
        .unwrap()
        .to_owned();
    let _ = resp.bytes().await;
    p
}

/// A member below the threshold for long enough moves to the back; after the
/// cooldown a probe decides whether it returns.
#[tokio::test]
async fn slow_member_is_moved_back_then_probed_before_returning() {
    let home = tempfile::tempdir().unwrap();
    let slow_hits = Arc::new(AtomicUsize::new(0));
    let fast_hits = Arc::new(AtomicUsize::new(0));
    // 40 tokens in ~1.2 s = ~33 tok/s; threshold 60 tok/s.
    let slow = paced_mock(1.2, Arc::clone(&slow_hits)).await;
    let fast = paced_mock(0.0, Arc::clone(&fast_hits)).await;
    add_provider(home.path(), "slowp", "openai", &slow).await;
    add_provider(home.path(), "fastp", "openai", &fast).await;
    cli(
        home.path(),
        &[
            "group",
            "add",
            "speed",
            "models=slowp/m,fastp/m",
            "routing=failover",
        ],
    )
    .await;
    let gw = Gateway::start(
        home.path(),
        &[
            "--slow-member-tps",
            "60",
            "--slow-member-secs",
            "2",
            "--slow-member-cooldown-secs",
            "2",
        ],
    )
    .await;

    // One 1.2 s slow reply is not yet sustained; two span more than 2 s.
    assert_eq!(provider_of(&gw).await, "slowp");
    assert_eq!(provider_of(&gw).await, "slowp");
    // Now benched: the next turn goes to the fast member.
    assert_eq!(provider_of(&gw).await, "fastp");
    let status: Value = client()
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let slow_members = status["slow_members"].as_array().unwrap();
    assert!(
        slow_members
            .iter()
            .any(|m| m["member"] == "slowp/m" && m["reason"] == "slow_output"),
        "{status}"
    );
    let before_probe = slow_hits.load(Ordering::SeqCst);
    assert_eq!(before_probe, 2);

    // After the cooldown the member is probed (still slow) and stays benched.
    tokio::time::sleep(Duration::from_millis(2_200)).await;
    assert_eq!(provider_of(&gw).await, "fastp");
    tokio::time::sleep(Duration::from_millis(2_000)).await;
    assert_eq!(
        slow_hits.load(Ordering::SeqCst),
        before_probe + 1,
        "one probe request"
    );
    assert_eq!(
        provider_of(&gw).await,
        "fastp",
        "a failed probe keeps it benched"
    );
}

/// Off by default: a slow member keeps its place.
#[tokio::test]
async fn slow_member_protection_is_off_by_default() {
    let home = tempfile::tempdir().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let slow = paced_mock(1.2, Arc::clone(&hits)).await;
    let fast = paced_mock(0.0, Arc::new(AtomicUsize::new(0))).await;
    add_provider(home.path(), "slowp", "openai", &slow).await;
    add_provider(home.path(), "fastp", "openai", &fast).await;
    cli(
        home.path(),
        &[
            "group",
            "add",
            "speed",
            "models=slowp/m,fastp/m",
            "routing=failover",
        ],
    )
    .await;
    let gw = Gateway::start(home.path(), &[]).await;
    for _ in 0..3 {
        assert_eq!(provider_of(&gw).await, "slowp");
    }
}
