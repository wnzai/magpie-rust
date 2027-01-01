//! Loopback regressions for `anthropic-beta` merging, table-driven reasoning
//! effort, top-level Responses `reasoning_effort` (yetone/magpie#12129) and
//! the prompt-cache prefix of tool-result continuations (#12130), through the
//! real gateway binary against a recording upstream.
use std::{
    fs,
    io::BufRead,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::{Bytes, to_bytes},
    extract::Request,
    http::HeaderMap,
    response::IntoResponse,
};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;

#[derive(Clone)]
struct Seen {
    path: String,
    headers: HeaderMap,
    body: Bytes,
}

type Log = Arc<Mutex<Vec<Seen>>>;

async fn recording_upstream() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = Arc::clone(&log);
    let app = Router::new().fallback(move |req: Request| {
        let seen = Arc::clone(&seen);
        async move {
            let path = req.uri().path().to_owned();
            let headers = req.headers().clone();
            let body = to_bytes(req.into_body(), 16 << 20).await.unwrap();
            seen.lock().unwrap().push(Seen {
                path: path.clone(),
                headers,
                body,
            });
            if path.ends_with("/responses") {
                Json(json!({
                    "id":"resp_mock","object":"response","status":"completed","model":"mock",
                    "output":[{"type":"message","id":"m","role":"assistant","status":"completed",
                        "content":[{"type":"output_text","text":"ok","annotations":[]}]}],
                    "usage":{"input_tokens":1,"output_tokens":1,"total_tokens":2}
                }))
                .into_response()
            } else {
                Json(json!({
                    "id":"msg_mock","type":"message","role":"assistant","model":"mock",
                    "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn",
                    "usage":{"input_tokens":1,"output_tokens":1}
                }))
                .into_response()
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, log)
}

struct Gateway {
    child: Child,
    addr: String,
    _home: TempDir,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(config: Value) -> Gateway {
    let home = TempDir::new().unwrap();
    let dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("magpie.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    let mut command = clean(home.path());
    let mut child = command
        .arg("serve")
        .args(["--listen", "127.0.0.1:0", "--duplicate-window-ms", "0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stderr.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let addr = ready["address"].as_str().unwrap().to_owned();
    Gateway {
        child,
        addr,
        _home: home,
    }
}

fn clean(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_")
            || matches!(
                k.as_str(),
                "HOME" | "USERPROFILE" | "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY"
            )
        {
            c.env_remove(k);
        }
    }
    c.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home)
        .env("MAGPIE_RUST_CONFIG", "/nonexistent/magpie-rust.env");
    c
}

fn config(anthropic: &str, responses: &str) -> Value {
    json!({"schema_version":1,"providers":{
        "ant":{"name":"ant","protocol":"anthropic","base_url":anthropic,"api_key":"sk-synthetic",
            "models":["claude-opus-5-5","claude-sonnet-4-6","claude-sonnet-4-5"]},
        "oai":{"name":"oai","protocol":"openai-responses","base_url":responses,"api_key":"sk-synthetic",
            "models":["glm-5.4"]}
    },"groups":{},"agent_routes":{}})
}

fn take(log: &Log) -> Vec<Seen> {
    std::mem::take(&mut *log.lock().unwrap())
}

fn betas(seen: &Seen) -> Vec<String> {
    seen.headers
        .get_all("anthropic-beta")
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn beta_lines_merge_and_never_cross_protocols() {
    let (ant, ant_log) = recording_upstream().await;
    let (oai, oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();
    let messages = json!({"model":"ant/claude-opus-5-5","max_tokens":16,"messages":[{"role":"user","content":"hi"}]});

    // Two header lines, the second carrying the files beta, against one line.
    let two = client
        .post(format!("http://{}/v1/messages", gw.addr))
        .header("anthropic-beta", "context-1m-2025-08-07")
        .header(
            "anthropic-beta",
            "files-api-2025-04-14, context-1m-2025-08-07",
        )
        .json(&messages)
        .send()
        .await
        .unwrap();
    assert_eq!(two.status(), 200);
    let one = client
        .post(format!("http://{}/v1/messages", gw.addr))
        .header(
            "anthropic-beta",
            "context-1m-2025-08-07,files-api-2025-04-14",
        )
        .json(&messages)
        .send()
        .await
        .unwrap();
    assert_eq!(one.status(), 200);
    let seen = take(&ant_log);
    assert_eq!(seen.len(), 2);
    let want = vec!["context-1m-2025-08-07,files-api-2025-04-14".to_owned()];
    assert_eq!(betas(&seen[0]), want);
    assert_eq!(betas(&seen[1]), want);
    // The native body is the client's, with only the provider prefix taken
    // off the model name.
    let mut native = messages.clone();
    native["model"] = json!("claude-opus-5-5");
    assert_eq!(seen[0].body, Bytes::from(native.to_string()));

    // A Messages client bridged to an OpenAI Responses upstream: no
    // Anthropic beta header follows it there.
    let bridged = client
        .post(format!("http://{}/v1/messages", gw.addr))
        .header("anthropic-beta", "files-api-2025-04-14")
        .json(&json!({"model":"oai/glm-5.4","max_tokens":16,"messages":[{"role":"user","content":"hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(bridged.status(), 200);
    let seen = take(&oai_log);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].path, "/v1/responses");
    assert!(!seen[0].headers.contains_key("anthropic-beta"));
}

#[tokio::test]
async fn top_level_responses_effort_is_normalized_and_other_bodies_keep_bytes() {
    let (ant, _ant_log) = recording_upstream().await;
    let (oai, oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();
    let url = format!("http://{}/v1/responses", gw.addr);
    let send = |body: String| {
        let client = client.clone();
        let url = url.clone();
        async move {
            let response = client
                .post(url)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
        }
    };

    send(r#"{"model":"oai/glm-5.4","input":"hi","store":false,"reasoning_effort":"low","reasoning":{"summary":"auto"}}"#.to_owned()).await;
    send(r#"{"model":"oai/glm-5.4","input":"hi","reasoning":{"effort":"high"},"reasoning_effort":"low"}"#.to_owned()).await;
    let untouched = r#"{"model":"oai/glm-5.4",  "input":"hi","reasoning":{"effort":"medium","summary":"auto"}, "z":1, "a":2}"#;
    send(untouched.to_owned()).await;

    let seen = take(&oai_log);
    assert_eq!(seen.len(), 3);
    let first: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(first["reasoning"], json!({"effort":"low","summary":"auto"}));
    assert!(first.get("reasoning_effort").is_none());
    let second: Value = serde_json::from_slice(&seen[1].body).unwrap();
    assert_eq!(second["reasoning"], json!({"effort":"high"}));
    assert!(second.get("reasoning_effort").is_none());
    // A body without the top-level field is what main already sends: the
    // client's JSON with only the model rewritten (the Responses route has
    // always re-serialized it for that rewrite, the same bytes every turn).
    let mut expected: Value = serde_json::from_str(untouched).unwrap();
    expected["model"] = json!("glm-5.4");
    assert_eq!(seen[2].body, Bytes::from(expected.to_string()));
}

#[tokio::test]
async fn bridged_efforts_follow_the_model_table_and_name_the_model_when_refused() {
    let (ant, ant_log) = recording_upstream().await;
    let (oai, _oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();
    for effort in ["low", "medium", "high", "xhigh", "max"] {
        let response = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(
                &json!({"model":"ant/claude-opus-5-5","max_tokens":300,"reasoning_effort":effort,
                "messages":[{"role":"user","content":"hi"}]}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
    let seen = take(&ant_log);
    assert_eq!(seen.len(), 5);
    for (seen, effort) in seen.iter().zip(["low", "medium", "high", "xhigh", "max"]) {
        let body: Value = serde_json::from_slice(&seen.body).unwrap();
        assert_eq!(body["thinking"], json!({"type":"adaptive"}));
        assert_eq!(body["output_config"], json!({"effort": effort}));
        assert_eq!(body["max_tokens"], 300);
    }

    let refused = client
        .post(format!("http://{}/v1/responses", gw.addr))
        .json(&json!({"model":"ant/claude-sonnet-4-6","input":"hi","reasoning":{"effort":"xhigh"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let error: Value = refused.json().await.unwrap();
    assert_eq!(error["error"]["code"], "unsupported_reasoning_effort");
    let message = error["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("claude-sonnet-4-6") && message.contains("xhigh"),
        "{message}"
    );
    assert!(take(&ant_log).is_empty(), "a refused effort is never sent");

    // A model that takes budgets keeps levels apart and within the limit.
    let mut budgets = Vec::new();
    for effort in ["high", "xhigh", "max"] {
        let response = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":"ant/claude-sonnet-4-5","input":"hi","reasoning":{"effort":effort},"max_output_tokens":20000}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
    for seen in take(&ant_log) {
        let body: Value = serde_json::from_slice(&seen.body).unwrap();
        assert_eq!(body["max_tokens"], 20000);
        budgets.push(body["thinking"]["budget_tokens"].as_u64().unwrap());
    }
    assert_eq!(budgets, [8192, 16384, 19999]);
}

#[tokio::test]
async fn codex_tool_result_turns_reach_anthropic_with_the_same_cached_prefix() {
    let (ant, ant_log) = recording_upstream().await;
    let (oai, _oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();
    let tools = json!([
        {"type":"function","name":"exec_command","parameters":{"type":"object","properties":{"cmd":{"type":"string"}}}},
        {"type":"function","name":"apply_patch","parameters":{"type":"object"}}
    ]);
    let user = json!({"type":"message","role":"user","content":[{"type":"input_text","text":"fix the build"}]});
    let call = json!({"type":"function_call","call_id":"call_1","name":"exec_command","arguments":"{\"cmd\":\"cargo build\"}"});
    let output = json!({"type":"function_call_output","call_id":"call_1","output":"error[E0308]"});
    for input in [json!([user]), json!([user, call, output])] {
        let response = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(
                &json!({"model":"ant/claude-opus-5-5","instructions":"You are Codex.","store":false,
                "reasoning":{"effort":"high","summary":"auto"},"tools":tools,"input":input}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
    }
    let seen = take(&ant_log);
    assert_eq!(seen.len(), 2);
    let first: Value = serde_json::from_slice(&seen[0].body).unwrap();
    let second: Value = serde_json::from_slice(&seen[1].body).unwrap();
    // Tools and system are the same bytes, with the stable mark in place.
    assert_eq!(first["tools"].to_string(), second["tools"].to_string());
    assert_eq!(
        first["tools"][1]["cache_control"],
        json!({"type":"ephemeral"})
    );
    assert_eq!(first["system"], second["system"]);
    assert_eq!(first["thinking"], second["thinking"]);
    assert_eq!(first["output_config"], second["output_config"]);
    // The second turn starts with the first turn's user message, and the
    // mark moves to the tool result, the end of what the next turn reuses.
    let mut prior = first["messages"][0].clone();
    prior["content"][0]
        .as_object_mut()
        .unwrap()
        .remove("cache_control");
    assert_eq!(second["messages"][0].to_string(), prior.to_string());
    assert_eq!(
        second["messages"][2]["content"][0],
        json!({"type":"tool_result","tool_use_id":"call_1","content":"error[E0308]","cache_control":{"type":"ephemeral"}})
    );
    assert_eq!(
        seen[1]
            .body
            .windows(13)
            .filter(|w| w == b"cache_control")
            .count(),
        2
    );
}
