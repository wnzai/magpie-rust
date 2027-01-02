//! Exercise the real gateway, including live registry edits and error-body replay.
use axum::{
    Router,
    body::Body,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    fs,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    sync::Notify,
    time::timeout,
};

const A: &str = "synthetic-A-private";
const B: &str = "synthetic-B-private";
const C: &str = "synthetic-C-private";
const D: &str = "synthetic-D-private";
const OK: &str = r#"{"content":[{"type":"text","text":"ok"}],"error":false}"#;
const OVER: &str = r#"{"type":"error","error":{"type":"overloaded_error","message":"busy"}}"#;
const REFUSAL: &str = r#"{"error":{"cause":{"code":"content_policy_violation"}}}"#;
const LIMIT: &str = r#"{"error":{"message":"Budget exceeded for gpt-4o"}}"#;

#[derive(Default)]
struct Hits {
    keys: Mutex<Vec<String>>,
    entered: Notify,
    release: Notify,
}

struct Gateway {
    home: tempfile::TempDir,
    base: String,
    client: reqwest::Client,
    hits: Arc<Hits>,
    sequence: std::sync::atomic::AtomicUsize,
    _child: Child,
}

fn reply(status: u16, body: &'static str) -> Response {
    (
        StatusCode::from_u16(status).unwrap(),
        [("content-type", "application/json")],
        body,
    )
        .into_response()
}

fn limited(body: &'static str, chunked: bool, slow: bool) -> Response {
    let mut r = reply(429, body);
    r.headers_mut()
        .insert("retry-after", "120".parse().unwrap());
    if chunked {
        let stream = async_stream::stream! {
            yield Ok::<_,std::io::Error>(&body[..8]);
            if slow {tokio::time::sleep(Duration::from_secs(4)).await;}
            yield Ok(&body[8..]);
        };
        *r.body_mut() = Body::from_stream(stream);
    }
    r
}

impl Gateway {
    async fn start(
        keys: &[&str],
        respond: impl Fn() -> Response + Send + Sync + 'static,
        delay: bool,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(Hits::default());
        let log = hits.clone();
        let respond = Arc::new(respond);
        let app = Router::new().fallback(move |req: Request| {
            let log = log.clone();
            let respond = respond.clone();
            async move {
                let key = req.headers()["x-api-key"].to_str().unwrap().to_owned();
                log.keys.lock().unwrap().push(key.clone());
                if key == A || key == "also-fails" {
                    if delay {
                        log.entered.notify_one();
                        log.release.notified().await;
                    }
                    respond()
                } else {
                    reply(200, OK)
                }
            }
        });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let home = tempfile::tempdir().unwrap();
        let command = || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            for (k, _) in std::env::vars().filter(|(k, _)| k.starts_with("MAGPIE_RUST_")) {
                cmd.env_remove(k);
            }
            cmd.arg("--home").arg(home.path());
            cmd
        };
        for args in [
            vec![
                "provider",
                "add",
                "pool",
                "--protocol",
                "anthropic",
                "--base-url",
                &url,
                "--api-key",
                A,
                "--models",
                "gpt-4o,other",
            ],
            vec![
                "provider",
                "add",
                "good",
                "--protocol",
                "anthropic",
                "--base-url",
                &url,
                "--api-key",
                "backup",
                "--models",
                "other",
            ],
            vec![
                "group",
                "add",
                "sibling",
                "models=pool/other,good/other",
                "routing=failover",
            ],
            vec![
                "group",
                "add",
                "team",
                "models=pool/gpt-4o,good/other",
                "routing=failover",
            ],
        ] {
            let out = command().args(args).output().await.unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Self::write_keys(&home, keys);
        let mut child = command()
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--duplicate-window-ms",
                "0",
            ])
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let line = timeout(Duration::from_secs(10), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        let base = format!("http://{}", ready["address"].as_str().unwrap());
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self {
            home,
            base,
            hits,
            sequence: Default::default(),
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            _child: child,
        }
    }

    fn write_keys(home: &tempfile::TempDir, keys: &[&str]) {
        let path = home.path().join(".config/magpie-rust/magpie.json");
        let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        v["providers"]["pool"]["api_key"] = json!(keys[0]);
        v["providers"]["pool"]["api_keys"] = json!(&keys[1..]);
        fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
    }

    async fn send(&self, model: &str) -> reqwest::Response {
        self.client
            .post(format!("{}/v1/messages", self.base))
            .json(&json!({
                "model": model,
                "max_tokens": 16,
                "messages": [{"role": "user", "content": format!("hello {}",self.sequence.fetch_add(1,std::sync::atomic::Ordering::Relaxed))}]
            }))
            .send()
            .await
            .unwrap()
    }

    async fn status(&self) -> Value {
        let text = self
            .client
            .get(format!("{}/api/status", self.base))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        for key in [A, B, C, D] {
            assert!(!text.contains(key));
        }
        serde_json::from_str(&text).unwrap()
    }
}

#[tokio::test]
async fn only_safe_errors_switch_and_failed_attempts_are_charged_as_errors() {
    for (code, body, reason) in [
        (529, OVER, "http_529"),
        (200, OVER, "upstream_error_in_200"),
        (
            200,
            r#"{"error":{"message":"unknown","code":123}}"#,
            "upstream_error_in_200",
        ),
    ] {
        let g = Gateway::start(&[A], move || reply(code, body), false).await;
        let r = g.send("group/team").await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["x-magpie-failover-reason"], reason);
        assert_eq!(r.text().await.unwrap(), OK);
        let status = g.status().await;
        let usage = &status["usage_ledger"]["by_provider"];
        assert_eq!(usage["pool"]["errors"], 1);
        assert_eq!(usage["pool"]["success"], 0);
        assert_eq!(usage["good"]["success"], 1);
        let single = g.send("pool/gpt-4o").await;
        assert_eq!(single.status(), code);
        assert_eq!(single.text().await.unwrap(), body);
        let status = g.status().await;
        let pool = &status["usage_ledger"]["by_provider"]["pool"];
        assert_eq!(pool["errors"], 2);
        assert_eq!(pool["success"], 0);
        assert_eq!(pool["failovers"], 1);
        assert_eq!(pool["failed_usage_unknown"], 2);
        assert_eq!(pool["estimated_requests"], 0);
    }
}

#[tokio::test]
async fn ordinary_503_refusals_and_valid_output_never_switch() {
    for (code, body, want) in [
        (503, OVER, 503),
        (529, REFUSAL, 529),
        (200, REFUSAL, 200),
        (
            200,
            r#"{"type":"error","error":{"code":"context_length_exceeded"}}"#,
            200,
        ),
        (200, OK, 200),
        (200, r#"{"choices":[{}],"error":null}"#, 200),
    ] {
        let g = Gateway::start(&[A], move || reply(code, body), false).await;
        let r = g.send("group/team").await;
        assert_eq!(r.status(), want);
        if code == 503 {
            assert_eq!(
                r.headers()["x-magpie-failover-skipped"],
                "http_503:requires_idempotency_or_failover_on_5xx"
            );
        }
        assert_eq!(r.text().await.unwrap(), body);
        assert_eq!(g.status().await["cooldowns"], json!([]));
        assert_eq!(*g.hits.keys.lock().unwrap(), [A]);
    }
}

#[tokio::test]
async fn cooldown_tracks_actual_credential_across_live_edits() {
    let g = Gateway::start(
        &[A, B],
        || limited(r#"{"error":"busy"}"#, false, false),
        false,
    )
    .await;
    assert_eq!(g.send("pool/gpt-4o").await.text().await.unwrap(), OK);
    for (keys, slot, cooled) in [
        (vec![B, A], "1/2", Some("pool#key2/2")),
        (vec![A, B, C], "2/3", Some("pool#key1/3")),
        (vec![A, C], "2/2", Some("pool#key1/2")),
        (vec![D, B], "1/2", None),
    ] {
        Gateway::write_keys(&g.home, &keys);
        let r = g.send("pool/gpt-4o").await;
        assert_eq!(r.headers()["x-magpie-key-slot"], slot);
        if let Some(label) = cooled {
            assert!(
                r.headers()["x-magpie-skipped-targets"]
                    .to_str()
                    .unwrap()
                    .starts_with(label)
            );
        }
        assert_eq!(r.text().await.unwrap(), OK);
        assert_eq!(g.status().await["cooldowns"][0]["key"].as_str(), cooled);
    }
    assert_eq!(*g.hits.keys.lock().unwrap(), [A, B, B, B, C, D]);
}

#[tokio::test]
async fn late_429_cannot_cool_replacement() {
    let g = Gateway::start(&[A, B], || limited(LIMIT, true, false), true).await;
    let slow = g.send("pool/gpt-4o");
    tokio::pin!(slow);
    tokio::select! {
        _=g.hits.entered.notified()=>{},
        r=&mut slow=>panic!("early response {r:?}"),
    }
    Gateway::write_keys(&g.home, &[D, A]);
    assert_eq!(g.send("pool/gpt-4o").await.text().await.unwrap(), OK);
    g.hits.release.notify_one();
    assert_eq!(slow.await.text().await.unwrap(), OK);
    assert_eq!(
        g.status().await["cooldowns"][0]["key"],
        "pool/gpt-4o#key2/2"
    );
    assert_eq!(g.send("pool/gpt-4o").await.text().await.unwrap(), OK);
    assert_eq!(*g.hits.keys.lock().unwrap(), [A, D, B, D]);
}

#[tokio::test]
async fn chunked_and_fixed_429_replay_identically_with_equal_scope() {
    for (body, scope) in [
        (LIMIT, "pool/gpt-4o"),
        (
            r#"{"error":{"message":"third-party usage limit reached"}}"#,
            "pool/gpt-4o",
        ),
        (r#"{"error":"account busy"}"#, "pool"),
    ] {
        for chunked in [true, false] {
            let g = Gateway::start(
                &[A],
                move || {
                    let mut response = limited(body, chunked, false);
                    if scope != "pool" {
                        response.headers_mut().remove("retry-after");
                    }
                    response
                },
                false,
            )
            .await;
            let r = g.send("pool/gpt-4o").await;
            assert_eq!(r.status(), 429);
            assert_eq!(r.text().await.unwrap(), body);
            assert_eq!(g.status().await["cooldowns"][0]["key"], scope);
            let sibling = g.send("group/sibling").await;
            assert_eq!(sibling.text().await.unwrap(), OK);
            let hits = g.hits.keys.lock().unwrap();
            if scope == "pool" {
                assert_eq!(*hits, [A, "backup"]);
            } else {
                assert_eq!(*hits, [A, A, "backup"]);
            }
        }
    }
}

#[tokio::test]
async fn slow_chunks_have_a_deadline_and_replay_the_suffix() {
    let g = Gateway::start(&[A], || limited(LIMIT, true, true), false).await;
    let r = timeout(Duration::from_secs(3), g.send("pool/gpt-4o"))
        .await
        .unwrap();
    assert_eq!(r.status(), 429);
    assert_eq!(r.text().await.unwrap(), LIMIT);
}

#[tokio::test]
async fn messages_null_counters_are_numbers_on_the_wire() {
    let body = r#"{"type":"message","content":[],"usage":{"input_tokens":null,"output_tokens":null,"cache_creation_input_tokens":null,"cache_read_input_tokens":null,"service_tier":null}}"#;
    let g = Gateway::start(&[A], move || reply(200, body), false).await;
    let result: Value =
        serde_json::from_str(&g.send("pool/gpt-4o").await.text().await.unwrap()).unwrap();
    assert_eq!(
        result["usage"],
        json!({"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"service_tier":null})
    );
    let status = g.status().await;
    let pool = &status["usage_ledger"]["by_provider"]["pool"];
    assert_eq!(pool["estimated_requests"], 0);
    assert_eq!(pool["total_tokens"], 0);
    let wire = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12,\"cache_read_input_tokens\":null,\"cache_creation_input_tokens\":null}}}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"input_tokens\":null,\"output_tokens\":null,\"cache_read_input_tokens\":null}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    );
    let g = Gateway::start(
        &[A],
        move || ([("content-type", "text/event-stream")], wire).into_response(),
        false,
    )
    .await;
    let result = g.send("pool/gpt-4o").await.text().await.unwrap();
    let events: Vec<Value> = result
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        events[0]["message"]["usage"],
        json!({"input_tokens":12,"cache_read_input_tokens":0,"cache_creation_input_tokens":0})
    );
    assert_eq!(events[1]["usage"], json!({"output_tokens":0}));
    let status = g.status().await;
    let pool = &status["usage_ledger"]["by_provider"]["pool"];
    assert_eq!(pool["estimated_requests"], 0);
    assert_eq!(pool["total_tokens"], 12);
}

#[tokio::test]
async fn bare_stream_errors_switch_only_before_output_and_only_for_member_failures() {
    let bad = r#"{"error":{"type":"invalid_request_error","message":"invalid argument"}}"#;
    let mid = format!("data: {{\"type\":\"ping\"}}\n\n{OVER}\n");
    for (wire, model, switch) in [
        (OVER.to_owned(), "group/team", true),
        (format!("{OVER}\r\n"), "group/team", true),
        (bad.to_owned(), "group/team", false),
        (OVER.to_owned(), "pool/gpt-4o", false),
        (mid, "group/team", false),
    ] {
        let g = Gateway::start(
            &[A],
            move || ([("content-type", "text/event-stream")], wire.clone()).into_response(),
            false,
        )
        .await;
        let r = g.send(model).await;
        assert_eq!(r.status(), 200);
        if switch {
            assert_eq!(
                r.headers()["x-magpie-failover-reason"],
                "upstream_error_in_200"
            );
            assert_eq!(r.text().await.unwrap(), OK);
            assert_eq!(*g.hits.keys.lock().unwrap(), [A, "backup"]);
        } else {
            let body = r.text().await.unwrap();
            assert!(
                body.contains("event: error\ndata: ") && !body.contains("upstream_stream_cut"),
                "{body}"
            );
            assert_eq!(*g.hits.keys.lock().unwrap(), [A]);
        }
        let status = g.status().await;
        let pool = &status["usage_ledger"]["by_provider"]["pool"];
        assert_eq!(pool["errors"], 1);
        assert_eq!(pool["success"], 0);
        assert_eq!(pool["failovers"], u64::from(switch));
    }
}

#[tokio::test]
async fn sse_errors_after_output_never_replay_the_request() {
    let data = format!("data: {{\"type\":\"ping\"}}\n\nevent: error\ndata: {OVER}\n\n");
    let expected = data.clone();
    let g = Gateway::start(
        &[A],
        move || ([("content-type", "text/event-stream")], data.clone()).into_response(),
        false,
    )
    .await;
    let r = g.send("group/team").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), expected);
    assert_eq!(*g.hits.keys.lock().unwrap(), [A]);
    let status = g.status().await;
    let pool = &status["usage_ledger"]["by_provider"]["pool"];
    assert_eq!(pool["errors"], 1);
    assert_eq!(pool["failovers"], 0);
    assert_eq!(pool["failed_usage_unknown"], 1);
}

#[tokio::test]
async fn an_open_429_stream_cannot_hold_up_failover() {
    let g = Gateway::start(
        &[A],
        || {
            let mut response = reply(429, LIMIT);
            *response.body_mut() = Body::from_stream(futures_util::stream::pending::<
                Result<String, std::io::Error>,
            >());
            response
        },
        false,
    )
    .await;
    let r = timeout(Duration::from_secs(3), g.send("group/team"))
        .await
        .unwrap();
    assert_eq!(r.headers()["x-magpie-failover-reason"], "http_429");
    assert_eq!(r.text().await.unwrap(), OK);
}

#[tokio::test]
async fn wrapped_errors_do_not_label_the_backup_with_a_previous_slot() {
    let g = Gateway::start(&[A, "also-fails"], || reply(200, OVER), false).await;
    let r = g.send("group/team").await;
    assert_eq!(r.headers()["x-magpie-provider"], "good");
    assert!(!r.headers().contains_key("x-magpie-key-slot"));
    assert_eq!(r.text().await.unwrap(), OK);
    assert_eq!(*g.hits.keys.lock().unwrap(), [A, "also-fails", "backup"]);
}

#[tokio::test]
async fn long_retry_after_is_bounded_on_the_wire_and_in_cooldowns() {
    let g = Gateway::start(
        &[A],
        || {
            let mut r = reply(429, OVER);
            r.headers_mut()
                .insert("retry-after", "3600".parse().unwrap());
            r.headers_mut()
                .insert("retry-after-ms", "3600000".parse().unwrap());
            r
        },
        false,
    )
    .await;
    let r = g.send("pool/gpt-4o").await;
    assert_eq!(r.status(), 429);
    assert_eq!(r.headers()["retry-after"], "600");
    assert_eq!(r.headers()["retry-after-ms"], "600000");
    assert_eq!(r.text().await.unwrap(), OVER);
    assert_eq!(g.status().await["cooldowns"][0]["retry_after_seconds"], 600);
    assert_eq!(*g.hits.keys.lock().unwrap(), [A]);
}
