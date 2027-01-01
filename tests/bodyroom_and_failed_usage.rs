use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    extract::Request,
    http::{StatusCode, header},
    response::IntoResponse,
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    time::timeout,
};

const MIB: usize = 1 << 20;

fn isolated(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    c.env_clear();
    // Winsock needs the system directory even for loopback-only tests.
    #[cfg(windows)]
    for key in [
        "SystemRoot",
        "WINDIR",
        "SystemDrive",
        "COMSPEC",
        "PATHEXT",
        "PATH",
    ] {
        if let Some(value) = std::env::var_os(key) {
            c.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "TMP",
        "TEMP",
        "TMPDIR",
    ] {
        c.env(key, dir);
    }
    c.env("MAGPIE_RUST_CONFIG", dir.join("magpie-rust.env"))
        .kill_on_drop(true);
    c
}

async fn launch(dir: &Path, base: &str) -> (Child, String) {
    let mut child = isolated(dir)
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &format!("{base}/first"),
            "--fallback",
            &format!("{base}/second"),
            "--shared-idempotency",
            "--duplicate-window-ms",
            "0",
            "--body-room-wait-ms",
            "250",
        ])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = timeout(Duration::from_secs(5), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let event: Value = serde_json::from_str(&line)
        .unwrap_or_else(|err| panic!("gateway startup: {err}: {line:?}"));
    assert_eq!(event["event"], "listening", "{line}");
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    (child, event["address"].as_str().unwrap().into())
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap()
}

fn upload(http: &reqwest::Client, address: &str) -> reqwest::RequestBuilder {
    http.post(format!("http://{address}/v1/responses"))
        .bearer_auth("synthetic")
        .header(header::CONTENT_TYPE, "application/json")
}

fn payload(size: usize) -> Vec<u8> {
    let mut v = br#"{"model":"qa","input":"ok"}"#.to_vec();
    v.resize(size, b' ');
    v
}

async fn reserve(address: &str, size: usize) -> (u16, TcpStream) {
    let mut s = TcpStream::connect(address).await.unwrap();
    s.write_all(format!("POST /v1/responses HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer synthetic\r\nContent-Type: application/json\r\nContent-Length: {size}\r\nExpect: 100-continue\r\n\r\n").as_bytes()).await.unwrap();
    let mut line = String::new();
    timeout(
        Duration::from_secs(2),
        BufReader::new(&mut s).read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    (line.split_whitespace().nth(1).unwrap().parse().unwrap(), s)
}

async fn partial(address: &str) -> TcpStream {
    let mut s = TcpStream::connect(address).await.unwrap();
    s.write_all(b"POST /v1/responses HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer synthetic\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n").await.unwrap();
    let block = vec![b' '; 65536];
    for _ in 0..16 * 16 {
        s.write_all(b"10000\r\n").await.unwrap();
        s.write_all(&block).await.unwrap();
        s.write_all(b"\r\n").await.unwrap();
    }
    s
}

#[tokio::test]
async fn incremental_chunked_and_zstd_leave_short_turns_and_return_every_permit() {
    let dir = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let hits = calls.clone();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let wait = gate.clone();
    let app = Router::new().fallback(move |req: Request| {
        let (tx, wait, hits) = (tx.clone(), wait.clone(), hits.clone());
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            let b = to_bytes(req.into_body(), 32 * MIB).await.unwrap();
            if b.len() >= MIB {
                tx.send(b.len()).unwrap();
                wait.acquire().await.unwrap().forget();
            }
            Json(json!({"size":b.len()}))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let (mut child, addr) = launch(dir.path(), &base).await;
    let http = client();
    let (a, b) = tokio::join!(partial(&addr), partial(&addr));
    let zipped = |n| {
        upload(&http, &addr)
            .header(header::CONTENT_ENCODING, "zstd")
            .body(zstd::bulk::compress(&payload(n * MIB), 1).unwrap())
    };
    let big = tokio::spawn(zipped(24).send());
    assert_eq!(
        timeout(Duration::from_secs(5), rx.recv()).await.unwrap(),
        Some(24 * MIB)
    );
    let other = tokio::spawn(zipped(12).send());
    let now = Instant::now();
    let pending = tokio::spawn({
        let addr = addr.clone();
        async move { reserve(&addr, 16 * MIB).await }
    });
    let small = futures_util::future::join_all(
        (0..8).map(|_| upload(&http, &addr).body(payload(20 * 1024)).send()),
    )
    .await;
    for r in small {
        assert_eq!(r.unwrap().status(), 200);
    }
    let elapsed = now.elapsed();
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    let refused = other.await.unwrap().unwrap();
    assert_eq!(refused.status(), 503);
    assert_eq!(
        refused.json::<Value>().await.unwrap()["error"]["reason"],
        "request_body_busy"
    );
    assert_eq!(pending.await.unwrap().0, 503);
    eprintln!(
        "8 short requests {elapsed:?}, two busy refusals in {:?}",
        now.elapsed()
    );
    drop((a, b));
    gate.add_permits(2);
    assert_eq!(big.await.unwrap().unwrap().status(), 200);
    let mut bomb = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let block = vec![0; MIB];
    for _ in 0..33 {
        bomb.write_all(&block).unwrap();
    }
    let res = upload(&http, &addr)
        .header(header::CONTENT_ENCODING, "gzip")
        .body(bomb.finish().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 413);
    assert_eq!(calls.load(Ordering::SeqCst), 9);
    let (first, one) = reserve(&addr, 32 * MIB).await;
    let (second, two) = reserve(&addr, 32 * MIB).await;
    assert_eq!((first, second), (100, 100));
    // Exercise both early rejection by Content-Length and growth failure
    // after the client has already started sending a chunked body.
    let eager = Bytes::from(payload(2 * MIB));
    for i in 0..12 {
        let body = if i < 10 {
            reqwest::Body::from(eager.clone())
        } else {
            let chunk = eager.slice(..65536);
            reqwest::Body::wrap_stream(stream::iter(
                (0..32).map(move |_| Ok::<_, std::io::Error>(chunk.clone())),
            ))
        };
        let response = upload(&http, &addr)
            .version(reqwest::Version::HTTP_11)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 503);
        assert_eq!(response.headers()["retry-after"], "1");
        assert_eq!(response.headers()["x-should-retry"], "true");
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["reason"],
            "request_body_busy"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 9);
    drop((one, two));
    let chunks = payload(10 * MIB)
        .chunks(65536)
        .map(|c| Ok::<_, std::io::Error>(Bytes::copy_from_slice(c)))
        .collect::<Vec<_>>();
    let recovered = upload(&http, &addr)
        .body(reqwest::Body::wrap_stream(stream::iter(chunks)))
        .send()
        .await
        .unwrap();
    assert_eq!(recovered.status(), 200);
    assert_eq!(rx.recv().await, Some(10 * MIB));
    child.kill().await.unwrap();
    server.abort();
}

async fn replay(dir: &Path) -> Value {
    let out = isolated(dir)
        .args(["quota", "--offline", "--json", "--today"])
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["totals"].clone()
}

#[tokio::test]
async fn failovers_capture_ready_usage_once_and_replay_old_rows() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(|req: Request| async move {
        if req.uri().path().starts_with("/second/") {
            return Json(json!({"object":"response","usage":{"input_tokens":2,"output_tokens":1}}))
                .into_response();
        }
        let kind = req.headers()["idempotency-key"].to_str().unwrap();
        let mut status = StatusCode::SERVICE_UNAVAILABLE;
        let mut media = "application/json";
        let pending = |bytes: &'static str| {
            Body::from_stream(
                stream::iter([Ok::<_, std::io::Error>(bytes)]).chain(stream::pending()),
            )
        };
        let body = match kind {
            "json" => Body::from(r#"{"usage":{"input_tokens":7,"output_tokens":3}}"#),
            "slow" => pending(r#"{"usage":{"input_tokens":77}}"#),
            "sse" => {
                media = "text/event-stream";
                pending(concat!(
                    "data: {\"response\":{\"usage\":{\"output_tokens\":5}}}\r\n\r\n",
                    "data: {\"usage\":{\"output_tokens\":99}}"
                ))
            }
            "empty" => Body::empty(),
            "oversize" => Body::from(" ".repeat(70 * 1024)),
            "unreported" => {
                status = StatusCode::from_u16(529).unwrap();
                Body::from("{}")
            }
            "zero" => {
                status = StatusCode::TOO_MANY_REQUESTS;
                Body::from(r#"{"usage":{"input_tokens":0,"output_tokens":0}}"#)
            }
            _ => unreachable!(),
        };
        let mut res = (status, [(header::CONTENT_TYPE, media)], body).into_response();
        if kind == "empty" {
            for key in [
                "content-length",
                "x-usage-input-tokens",
                "x-usage-output-tokens",
            ] {
                res.headers_mut().insert(key, "0".parse().unwrap());
            }
        }
        if matches!(kind, "sse" | "oversize") {
            res.headers_mut()
                .insert("x-usage-input-tokens", "11".parse().unwrap());
        }
        res
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = client();
    for (kind, input, output, reported, complete) in [
        ("json", 7, 3, true, true),
        ("slow", 0, 0, false, false),
        ("sse", 11, 5, true, false),
        ("oversize", 11, 0, true, false),
        ("unreported", 0, 0, false, false),
        ("zero", 0, 0, true, true),
        ("empty", 0, 0, true, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mut child, addr) = launch(dir.path(), &base).await;
        let started = Instant::now();
        let res = upload(&http, &addr)
            .header("idempotency-key", kind)
            .body(payload(64))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "{kind}");
        res.bytes().await.unwrap();
        eprintln!("{kind} {:?}", started.elapsed());
        assert!(started.elapsed() < Duration::from_secs(2));
        let path = dir.path().join("usage.jsonl");
        let rows = timeout(Duration::from_secs(4), async {
            loop {
                let rows: Vec<Value> = std::fs::read_to_string(&path)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|s| serde_json::from_str(s).ok())
                    .collect();
                if rows.len() >= 2 {
                    break rows;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        child.kill().await.unwrap();
        assert_eq!(rows.len(), 2);
        let first = &rows[0];
        assert_eq!(first["failover"], true);
        assert_eq!(first["input_tokens"], input, "{kind} {first}");
        assert_eq!(first["output_tokens"], output, "{kind} {first}");
        assert_eq!(first["usage_reported"], reported);
        assert_eq!(first["usage_complete"], complete, "{kind}: {first}");
        let reason = match kind {
            "slow" => Some("error_body_probe_timeout"),
            "sse" => Some("truncated_stream"),
            "oversize" => Some("error_body_too_large"),
            "unreported" => Some("unreported_by_upstream"),
            _ => None,
        };
        assert_eq!(
            first.get("usage_unknown_reason"),
            reason.map(Value::from).as_ref(),
            "{kind}"
        );
        assert!(rows[1].get("usage_unknown_reason").is_none());
        if kind == "sse" {
            assert_eq!(first["observed_usage"]["input_tokens"], 11);
            assert_eq!(first["observed_usage"]["output_tokens"], 5);
        }
        assert_eq!(rows[1]["status"], 200);
        let totals = replay(dir.path()).await;
        assert_eq!(totals["requests"], 2);
        assert_eq!(totals["failovers"], 1);
        assert_eq!(totals["failed_usage_unknown"], u64::from(!complete));
        assert_eq!(
            totals["failed_usage_zero"],
            u64::from(matches!(kind, "zero" | "empty"))
        );
        if kind == "zero" {
            let legacy = tempfile::tempdir().unwrap();
            let mut old = first.clone();
            let map = old.as_object_mut().unwrap();
            map.remove("usage_reported");
            map.remove("usage_complete");
            std::fs::write(legacy.path().join("usage.jsonl"), format!("{old}\n")).unwrap();
            let totals = replay(legacy.path()).await;
            assert_eq!(totals["requests"], 1);
            assert_eq!(totals["failed_usage_unknown"], 1);
            assert_eq!(totals["failed_usage_zero"], 0);
        }
    }
    server.abort();
}
