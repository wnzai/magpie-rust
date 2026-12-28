//! Real-TCP regressions for the client read timeout: stalled or half-sent
//! requests are closed, while slow-but-steady uploads and slow upstream SSE
//! streams keep working. The gateway runs with a 1 second limit.
use std::{
    net::SocketAddr,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Request,
    http::header,
    response::IntoResponse,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(1);
const SSE_GAP: Duration = Duration::from_millis(2_500);

struct Upstream {
    address: SocketAddr,
    hits: Arc<AtomicUsize>,
}

async fn upstream() -> Upstream {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    let app = Router::new().fallback(move |request: Request| {
        let counter = Arc::clone(&counter);
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            let body = axum::body::to_bytes(request.into_body(), usize::MAX)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            if body["stream"] == true {
                // Two chunks separated by more than the client read timeout.
                let stream = async_stream::stream! {
                    yield Ok::<_, std::io::Error>(Bytes::from_static(
                        b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"first\"}}]}\n\n",
                    ));
                    sleep(SSE_GAP).await;
                    yield Ok(Bytes::from_static(
                        b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"second\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\ndata: [DONE]\n\n",
                    ));
                };
                return (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream),
                )
                    .into_response();
            }
            let content = body["messages"][0]["content"].as_str().unwrap_or_default();
            axum::Json(json!({
                "id": "c1", "object": "chat.completion", "created": 1, "model": "m",
                "choices": [{"index": 0, "message": {"role": "assistant", "content": format!("len={}", content.len())}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}
            }))
            .into_response()
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Upstream { address, hits }
}

struct Gateway {
    address: SocketAddr,
    _process: Child,
}

async fn gateway(home: &Path, upstream: SocketAddr) -> Gateway {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (key, _) in std::env::vars() {
        if key.starts_with("MAGPIE_RUST_") {
            command.env_remove(key);
        }
    }
    let mut process = command
        .env("HOME", home)
        .env("MAGPIE_RUST_CLIENT_READ_TIMEOUT_SECS", "1")
        .arg("--home")
        .arg(home)
        .arg("serve")
        .args(["--listen", "127.0.0.1:0"])
        .args(["--upstream", &format!("http://{upstream}")])
        .args(["--duplicate-window-ms", "0"])
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(process.stderr.take().unwrap()).lines();
    let address = timeout(Duration::from_secs(10), async {
        loop {
            let line = lines.next_line().await.unwrap().unwrap();
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["event"] == "listening"
            {
                return event["address"].as_str().unwrap().parse().unwrap();
            }
        }
    })
    .await
    .unwrap();
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Gateway {
        address,
        _process: process,
    }
}

/// Reads until the gateway closes the connection and returns what it sent.
/// Panics if the connection is still open after `limit`.
async fn read_until_closed(stream: &mut TcpStream, limit: Duration) -> (Vec<u8>, Duration) {
    let started = Instant::now();
    let mut out = Vec::new();
    timeout(limit, async {
        let mut buf = [0u8; 4096];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => out.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await
    .expect("gateway kept the stalled connection open");
    (out, started.elapsed())
}

async fn quota(gw: &Gateway) -> Value {
    reqwest::Client::new()
        .get(format!(
            "http://{}/api/quota?window=today&offline=true",
            gw.address
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn chat(content: &str, stream: bool) -> Vec<u8> {
    json!({"model": "m", "stream": stream, "messages": [{"role": "user", "content": content}]})
        .to_string()
        .into_bytes()
}

#[tokio::test]
async fn stalled_requests_are_closed_and_slow_traffic_still_works() {
    let tmp = tempfile::tempdir().unwrap();
    let up = upstream().await;
    let gw = gateway(tmp.path(), up.address).await;

    // (a) Half a request head, then silence: closed after the limit.
    let mut half_head = TcpStream::connect(gw.address).await.unwrap();
    half_head
        .write_all(b"POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Ty")
        .await
        .unwrap();
    let (_, waited) = read_until_closed(&mut half_head, Duration::from_secs(8)).await;
    assert!(
        waited >= Duration::from_millis(800),
        "closed too early: {waited:?}"
    );

    // A bare connection that never sends anything is closed the same way.
    let mut silent = TcpStream::connect(gw.address).await.unwrap();
    read_until_closed(&mut silent, Duration::from_secs(8)).await;

    // (b) Content-Length 1000 with only 10 bytes sent: 408 or close, upstream untouched.
    let mut half_body = TcpStream::connect(gw.address).await.unwrap();
    half_body
        .write_all(
            b"POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 1000\r\n\r\n{\"model\":",
        )
        .await
        .unwrap();
    let (reply, waited) = read_until_closed(&mut half_body, Duration::from_secs(8)).await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(
        waited >= Duration::from_millis(800),
        "closed too early: {waited:?}"
    );
    assert!(
        reply.is_empty() || reply.starts_with("HTTP/1.1 408"),
        "unexpected reply: {reply}"
    );
    if !reply.is_empty() {
        assert!(reply.contains("request_body_timeout"), "{reply}");
    }
    assert_eq!(up.hits.load(Ordering::SeqCst), 0);
    let totals = &quota(&gw).await["totals"];
    assert_eq!(totals["success"], 0, "{totals}");
    assert_eq!(totals["requests"], 0, "{totals}");

    // (c) A slow upload: one small chunk every 0.5s for longer than the limit.
    let body = chat(&"x".repeat(400), false);
    let mut slow = TcpStream::connect(gw.address).await.unwrap();
    slow.write_all(
        format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let started = Instant::now();
    for chunk in body.chunks(body.len().div_ceil(6)) {
        sleep(Duration::from_millis(500)).await;
        slow.write_all(chunk).await.unwrap();
    }
    assert!(started.elapsed() > LIMIT * 2);
    let (reply, _) = read_until_closed(&mut slow, Duration::from_secs(10)).await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
    assert!(reply.contains("len=400"), "{reply}");
    assert_eq!(up.hits.load(Ordering::SeqCst), 1);

    let http = reqwest::Client::new();
    // (d) Upstream SSE pauses longer than the limit between chunks.
    let started = Instant::now();
    let response = http
        .post(format!("http://{}/v1/chat/completions", gw.address))
        .header(header::CONTENT_TYPE, "application/json")
        .body(chat("stream", true))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let text = response.text().await.unwrap();
    assert!(started.elapsed() >= SSE_GAP, "{:?}", started.elapsed());
    assert!(text.contains("first"), "{text}");
    assert!(text.contains("second"), "{text}");
    assert!(text.contains("[DONE]"), "{text}");

    // (e) Ordinary requests, including keep-alive reuse after an idle pause
    // shorter than the limit, are unaffected.
    for content in ["hello", "again"] {
        let reply: Value = http
            .post(format!("http://{}/v1/chat/completions", gw.address))
            .header(header::CONTENT_TYPE, "application/json")
            .body(chat(content, false))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reply["choices"][0]["message"]["content"], "len=5");
        sleep(Duration::from_millis(300)).await;
    }
    let health = http
        .get(format!("http://{}/healthz", gw.address))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
    assert_eq!(up.hits.load(Ordering::SeqCst), 4);
    let totals = &quota(&gw).await["totals"];
    assert_eq!(totals["success"], 4, "{totals}");
}
