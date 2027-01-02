//! Exercise the public Gemini endpoints and the persisted ledger with real HTTP 200 upstreams.
use std::{fs, process::Stdio, time::Duration};

use axum::{Router, http::header::CONTENT_TYPE, routing::post};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::Command,
    time::timeout,
};

fn upstream(messages: bool, stream: bool, error: &Value) -> String {
    if !stream {
        return if messages {
            json!({"type":"message","content":[{"type":"text","text":"Hello世界"}],
                   "stop_reason":"end_turn","usage":{"input_tokens":7,"output_tokens":3},"error":error})
        } else {
            json!({"choices":[{"index":0,"message":{"role":"assistant","content":"Hello世界"},"finish_reason":"stop"}],
                   "usage":{"prompt_tokens":7,"completion_tokens":3},"error":error})
        }.to_string();
    }
    if messages {
        [
            json!({"type":"message_start","message":{"role":"assistant","content":[],"usage":{"input_tokens":7,"output_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo世界"},"error":error}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}),
            json!({"type":"message_stop"}),
        ].iter().map(|v|format!("event: {}\ndata: {v}\n\n",v["type"].as_str().unwrap())).collect()
    } else {
        let frames = [
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":"Hel"}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"lo世界"}}],"error":error}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        ];
        frames
            .iter()
            .map(|v| format!("data: {v}\n\n"))
            .collect::<String>()
            + "data: [DONE]\n\n"
    }
}

async fn check(protocol: &str, stream: bool, error: Value) {
    let failed = !error.is_null();
    let case = format!("{protocol} stream={stream} error={error}");
    let body = upstream(protocol == "anthropic", stream, &error);
    let mime = if stream {
        "text/event-stream"
    } else {
        "application/json"
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    // Gemini ingress currently addresses OpenAI Responses providers via Chat too.
    let path = if protocol == "anthropic" {
        "/v1/messages"
    } else {
        "/v1/chat/completions"
    };
    let app = Router::new().route(
        path,
        post(move || async move { ([(CONTENT_TYPE, mime)], body) }),
    );
    let mock = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let home = tempfile::tempdir().unwrap();
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        // Inherit system variables (including Windows SystemRoot, WINDIR and PATH).
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("MAGPIE_RUST_") {
                cmd.env_remove(key);
            }
        }
        cmd.arg("--home").arg(home.path());
        cmd
    };
    let added = command()
        .args([
            "provider",
            "add",
            "p",
            "--protocol",
            protocol,
            "--base-url",
            &url,
            "--api-key",
            "dummy",
            "--models",
            "gpt-4o",
        ])
        .output()
        .await
        .unwrap();
    assert!(added.status.success(), "{added:?}");
    let mut child = command()
        .args(["serve", "--listen", "127.0.0.1:0"])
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
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let method = if stream {
        "streamGenerateContent?alt=sse"
    } else {
        "generateContent"
    };
    let mut response = client
        .post(format!("{base}/v1beta/models/p/gpt-4o:{method}"))
        .json(&json!({"contents":[{"role":"user","parts":[{"text":"test"}]}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.status().as_u16(),
        if failed && !stream { 502 } else { 200 },
        "{case}"
    );
    // The gateway closes the HTTP body with an error after flushing the SSE error event.
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            Ok(None) => break,
            Err(_) if stream && failed => break,
            Err(e) => panic!("{case}: {e}"),
        }
    }
    let body = String::from_utf8(bytes).unwrap();
    let events: Vec<Value> = if stream {
        body.lines()
            .filter_map(|s| s.strip_prefix("data: "))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    } else {
        vec![serde_json::from_str(&body).unwrap()]
    };
    let text: String = events
        .iter()
        .filter_map(|v| v["candidates"][0]["content"]["parts"][0]["text"].as_str())
        .collect();
    let last = events.last().expect("gateway response");
    if failed {
        assert_eq!(last["error"]["code"], 502, "{case}: {body}");
        assert!(!body.contains("STOP"), "{case}: {body}");
        assert_eq!(text, if stream { "Hel" } else { "" }, "{case}");
    } else {
        assert_eq!(text, "Hello世界", "{case}");
        assert_eq!(last["candidates"][0]["finishReason"], "STOP", "{case}");
    }
    client
        .get(format!("{base}/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let ledger = fs::read_to_string(home.path().join(".config/magpie-rust/usage.jsonl")).unwrap();
    let record: Value = serde_json::from_str(&ledger).unwrap();
    assert_eq!(record["failed"], failed, "{case}: {record}");
    child.kill().await.unwrap();
    mock.abort();
}

#[tokio::test]
async fn gemini_bridge_error_envelopes() {
    for protocol in ["openai", "anthropic", "openai-responses"] {
        for stream in [false, true] {
            for error in [
                Value::Null,
                json!({"type":"server_error","message":"broken stream"}),
                json!({}),
                json!(""),
            ] {
                check(protocol, stream, error).await;
            }
        }
    }
}
