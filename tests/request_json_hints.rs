//! Malformed request bodies keep `invalid_request_json` and tell the client
//! what to fix, identically on every protocol entry point, without echoing
//! the request body. Deeply nested but valid bodies follow yetone/magpie:
//! Messages and Chat forward them unchanged; Responses keeps serde_json's
//! fixed 128-level limit and says so.

use std::{
    net::SocketAddr,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Router, body::Bytes, extract::Request, response::IntoResponse};
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

const ROUTES: [&str; 3] = ["/v1/messages", "/v1/responses", "/v1/chat/completions"];

type Seen = Arc<Mutex<Vec<(String, Bytes)>>>;

/// Starts a mock upstream that records each request's path and body.
async fn start_upstream() -> (String, Seen) {
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/prefix", listener.local_addr().unwrap());
    let app = Router::new().fallback(move |request: Request| {
        let record = record.clone();
        async move {
            let path = request.uri().path().to_owned();
            let body = axum::body::to_bytes(request.into_body(), 8 * 1024 * 1024)
                .await
                .unwrap();
            record.lock().unwrap().push((path, body));
            (
                [("content-type", "application/json")],
                r#"{"id":"mock-1","type":"message","role":"assistant","content":[],"model":"m","choices":[],"usage":{"input_tokens":1,"output_tokens":1,"prompt_tokens":1,"completion_tokens":1}}"#,
            )
                .into_response()
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

async fn start_gateway(upstream: &str) -> (Child, SocketAddr) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (key, _) in std::env::vars() {
        if key.starts_with("MAGPIE_RUST_") {
            process.env_remove(key);
        }
    }
    let mut child = process
        .env("MAGPIE_RUST_CONFIG", "/nonexistent/magpie-rust.env")
        .args(["serve", "--upstream", upstream])
        .args(["--listen", "127.0.0.1:0"])
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let address = timeout(Duration::from_secs(20), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["event"] == "listening"
            {
                return event["address"].as_str().unwrap().parse().unwrap();
            }
        }
        panic!("gateway exited before listening");
    })
    .await
    .unwrap();
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    (child, address)
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

/// A valid object whose `input` nests `depth - 1` arrays, so the whole body is
/// `depth` levels deep (the root object is level 1).
fn nested(depth: usize) -> Vec<u8> {
    let mut body = br#"{"model":"m","max_tokens":1,"messages":[],"input":"#.to_vec();
    body.extend(std::iter::repeat_n(b'[', depth - 1));
    body.extend(std::iter::repeat_n(b']', depth - 1));
    body.push(b'}');
    body
}

async fn post(address: SocketAddr, route: &str, body: Vec<u8>) -> reqwest::Response {
    client()
        .post(format!("http://{address}{route}"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer mock")
        .header("x-api-key", "mock")
        .body(body)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn malformed_json_keeps_code_and_adds_next_step_on_every_route() {
    let (upstream, seen) = start_upstream().await;
    let (_child, address) = start_gateway(&upstream).await;
    let secret = "PRIVATE-PROMPT-7f3a";
    let mut bad_utf8 = format!(r#"{{"model":"m","input":"{secret} "#).into_bytes();
    bad_utf8.extend_from_slice(&[0xff, 0xfe, 0xc3]);
    bad_utf8.extend_from_slice(br#""}"#);
    let syntax = format!(r#"{{"model":"m","input":"{secret}",}}"#).into_bytes();
    let cases: [(&str, Vec<u8>, &str); 2] = [
        (
            "bad_utf8",
            bad_utf8,
            "must be UTF-8 encoded JSON; check the client's encoding",
        ),
        (
            "syntax",
            syntax,
            "Check the JSON your client generates near line 1 column",
        ),
    ];
    for route in ROUTES {
        for (name, body, next_step) in &cases {
            let response = post(address, route, body.clone()).await;
            assert_eq!(response.status(), 400, "{route} {name}");
            let json = response.json::<Value>().await.unwrap();
            let error = &json["error"];
            assert_eq!(error["code"], "invalid_request_json", "{route} {name}");
            assert_eq!(error["reason"], "invalid_request_json", "{route} {name}");
            let message = error["message"].as_str().unwrap();
            assert!(message.contains(next_step), "{route} {name}: {message}");
            assert!(!message.contains(secret), "{route} {name}: {message}");
        }
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "malformed bodies reached upstream"
    );
}

/// yetone/magpie forwards deep tool schemas unchanged; so do Messages and Chat.
#[tokio::test]
async fn deep_json_is_forwarded_once_unchanged_on_messages_and_chat() {
    let (upstream, seen) = start_upstream().await;
    let (_child, address) = start_gateway(&upstream).await;
    for route in ["/v1/messages", "/v1/chat/completions"] {
        for depth in [127, 128, 150] {
            seen.lock().unwrap().clear();
            let body = nested(depth);
            let response = post(address, route, body.clone()).await;
            let status = response.status();
            let text = response.text().await.unwrap();
            assert!(
                status.is_success(),
                "{route} depth {depth}: {status} {text}"
            );
            let seen = seen.lock().unwrap();
            assert_eq!(
                seen.len(),
                1,
                "{route} depth {depth} forwarded {} times",
                seen.len()
            );
            assert_eq!(
                seen[0].0,
                format!("/prefix{route}"),
                "{route} depth {depth}"
            );
            assert_eq!(
                seen[0].1.as_ref(),
                body.as_slice(),
                "{route} depth {depth} bytes"
            );
        }
    }
}

/// Responses parses the body into a tree for its bridges and normalization,
/// and serde_json's recursion limit is fixed at 128 without new dependencies.
/// 127 levels pass; deeper bodies get a 400 that states the limit and are
/// never forwarded.
#[tokio::test]
async fn responses_keeps_the_fixed_nesting_limit_and_states_it() {
    let (upstream, seen) = start_upstream().await;
    let (_child, address) = start_gateway(&upstream).await;
    let body = nested(127);
    let response = post(address, "/v1/responses", body.clone()).await;
    assert!(response.status().is_success(), "{}", response.status());
    assert_eq!(seen.lock().unwrap().len(), 1);
    seen.lock().unwrap().clear();
    for depth in [128, 150] {
        let response = post(address, "/v1/responses", nested(depth)).await;
        assert_eq!(response.status(), 400, "depth {depth}");
        let json = response.json::<Value>().await.unwrap();
        assert_eq!(json["error"]["code"], "invalid_request_json");
        let message = json["error"]["message"].as_str().unwrap();
        assert!(
            message
                .contains("JSON nesting exceeds the limit of 127 levels; reduce the nesting depth"),
            "{message}"
        );
        assert!(!message.contains("[[["), "{message}");
    }
    assert!(
        seen.lock().unwrap().is_empty(),
        "deep Responses body was forwarded"
    );
}
