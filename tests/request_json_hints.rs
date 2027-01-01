//! Malformed request bodies keep `invalid_request_json` and tell the client
//! what to fix, identically on every protocol entry point, without echoing
//! the request body.

use std::{net::SocketAddr, process::Stdio, time::Duration};

use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const ROUTES: [&str; 3] = ["/v1/messages", "/v1/responses", "/v1/chat/completions"];

async fn start_gateway() -> (Child, SocketAddr) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (key, _) in std::env::vars() {
        if key.starts_with("MAGPIE_RUST_") {
            process.env_remove(key);
        }
    }
    let mut child = process
        .env("MAGPIE_RUST_CONFIG", "/nonexistent/magpie-rust.env")
        .args(["serve", "--upstream", "http://127.0.0.1:9/never"])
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

fn nested(depth: usize) -> Vec<u8> {
    let mut body = br#"{"model":"m","input":"#.to_vec();
    body.extend(std::iter::repeat_n(b'[', depth));
    body.extend(std::iter::repeat_n(b']', depth));
    body.push(b'}');
    body
}

#[tokio::test]
async fn malformed_json_keeps_code_and_adds_next_step_on_every_route() {
    let (_child, address) = start_gateway().await;
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let secret = "PRIVATE-PROMPT-7f3a";
    let mut bad_utf8 = format!(r#"{{"model":"m","input":"{secret} "#).into_bytes();
    bad_utf8.extend_from_slice(&[0xff, 0xfe, 0xc3]);
    bad_utf8.extend_from_slice(br#""}"#);
    let syntax = format!(r#"{{"model":"m","input":"{secret}",}}"#).into_bytes();
    let cases: [(&str, Vec<u8>, &str); 3] = [
        (
            "bad_utf8",
            bad_utf8,
            "must be UTF-8 encoded JSON; check the client's encoding",
        ),
        (
            "too_deep",
            nested(150),
            "nesting exceeds the limit of 127 levels; reduce the nesting depth",
        ),
        (
            "syntax",
            syntax,
            "Check the JSON your client generates near line 1 column",
        ),
    ];
    for route in ROUTES {
        for (name, body, next_step) in &cases {
            let response = http
                .post(format!("http://{address}{route}"))
                .header("content-type", "application/json")
                .header("authorization", "Bearer mock")
                .body(body.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 400, "{route} {name}");
            let json = response.json::<Value>().await.unwrap();
            let error = &json["error"];
            assert_eq!(error["code"], "invalid_request_json", "{route} {name}");
            assert_eq!(error["reason"], "invalid_request_json", "{route} {name}");
            let message = error["message"].as_str().unwrap();
            assert!(message.contains(next_step), "{route} {name}: {message}");
            assert!(!message.contains(secret), "{route} {name}: {message}");
            assert!(!message.contains("[[["), "{route} {name}: {message}");
        }
    }
}
