//! Loopback regressions for `anthropic-beta` merging, table-driven reasoning
//! effort, top-level Responses `reasoning_effort` (yetone/magpie#12129) and
//! the prompt-cache prefix of tool-result continuations (#12130), through the
//! real gateway binary against a recording upstream.
use std::{
    fs,
    io::{BufRead, Write},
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
            } else if path.ends_with("/chat/completions") {
                Json(json!({
                    "id":"chatcmpl_mock","object":"chat.completion","created":1,"model":"mock",
                    "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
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

#[tokio::test]
async fn ordinary_billing_header_examples_stay_intact_across_bridges() {
    let (chat_up, chat_log) = recording_upstream().await;
    let (resp_up, resp_log) = recording_upstream().await;
    let gw = start(json!({"schema_version":1,"providers":{
        "chat":{"name":"chat","protocol":"openai","base_url":chat_up,"api_key":"sk-synthetic",
            "models":["gpt-4o"]},
        "oai":{"name":"oai","protocol":"openai-responses","base_url":resp_up,"api_key":"sk-synthetic",
            "models":["glm-5.4"]}
    },"groups":{},"agent_routes":{}}));
    let client = reqwest::Client::new();

    for middle in [
        "x-anthropic-billing-header: example=keep;",
        "x-anthropic-billing-header:",
        "x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch=abc12;",
    ] {
        let expected_sys =
            format!("Translate the next literal exactly.\n\n{middle}\n\nEnd of sample.");
        for (model, log) in [("chat/gpt-4o", &chat_log), ("oai/glm-5.4", &resp_log)] {
            let res = client
                .post(format!("http://{}/v1/messages", gw.addr))
                .json(&json!({
                    "model": model,
                    "max_tokens": 32,
                    "system": [
                        {"type":"text","text":"Translate the next literal exactly."},
                        {"type":"text","text":middle},
                        {"type":"text","text":"End of sample."}
                    ],
                    "messages":[{"role":"user","content":middle}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200, "model={model} middle={middle}");
            let seen = take(log);
            assert_eq!(seen.len(), 1);
            let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
            if model.starts_with("chat/") {
                assert_eq!(body["messages"][0]["content"], expected_sys);
                assert_eq!(body["messages"][1]["content"], middle);
            } else {
                assert_eq!(body["instructions"], expected_sys);
            }
        }
    }

    // Leading real Claude Code billing header is still stripped identically across cch rotations.
    for (model, log) in [("chat/gpt-4o", &chat_log), ("oai/glm-5.4", &resp_log)] {
        for cch in ["abc12", "xyz99"] {
            let res = client
                .post(format!("http://{}/v1/messages", gw.addr))
                .json(&json!({
                    "model": model,
                    "max_tokens": 32,
                    "system": [
                        {"type":"text","text":format!("x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch={cch};")},
                        {"type":"text","text":"You are Claude Code."}
                    ],
                    "messages":[{"role":"user","content":"hi"}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
        }
        let seen = take(log);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].body, seen[1].body);
        let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
        if model.starts_with("chat/") {
            assert_eq!(body["messages"][0]["content"], "You are Claude Code.");
        } else {
            assert_eq!(body["instructions"], "You are Claude Code.");
        }
    }

    // Only the first physical line of block 0 is stripped, at most once.
    let h = "x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch=abc12;";
    let e = "x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch=keep2;";
    for (blocks, expected) in [
        (
            json!([
                {"type":"text","text":h},
                {"type":"text","text":e},
                {"type":"text","text":"Translate the preceding line."}
            ]),
            format!("{e}\n\nTranslate the preceding line."),
        ),
        (
            json!([
                {"type":"text","text":h},
                {"type":"text","text":format!("{e}\nTranslate the preceding line.")}
            ]),
            format!("{e}\nTranslate the preceding line."),
        ),
        (
            json!([
                {"type":"text","text":format!("{h}\ncc_workload=KEEP;")},
                {"type":"text","text":"end"}
            ]),
            "cc_workload=KEEP;\n\nend".to_owned(),
        ),
    ] {
        for (model, log) in [("chat/gpt-4o", &chat_log), ("oai/glm-5.4", &resp_log)] {
            let res = client
                .post(format!("http://{}/v1/messages", gw.addr))
                .json(&json!({
                    "model": model,
                    "max_tokens": 32,
                    "system": blocks,
                    "messages":[{"role":"user","content":"hi"}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200, "model={model}");
            let seen = take(log);
            assert_eq!(seen.len(), 1);
            let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
            if model.starts_with("chat/") {
                assert_eq!(body["messages"][0]["content"], expected);
            } else {
                assert_eq!(body["instructions"], expected);
            }
        }
    }
}

#[tokio::test]
async fn unknown_lookalikes_and_explicit_model_caps_are_never_overridden() {
    let (ant, ant_log) = recording_upstream().await;
    let gw = start(json!({"schema_version":1,"providers":{
        "ant":{"name":"ant","protocol":"anthropic","base_url":ant,"api_key":"sk-synthetic",
            "models":[
                "notclaude-4-7-sonnet",
                "magnum-opus-5-5",
                "unknown-model",
                "claude-opus-5-5"
            ],
            "model_caps":{
                "notclaude-4-7-sonnet":{"reasoning":false},
                "magnum-opus-5-5":{"reasoning":false},
                "unknown-model":{"reasoning":false},
                "claude-opus-5-5":{"reasoning":false}
            }},
        "ant2":{"name":"ant2","protocol":"anthropic","base_url":ant,"api_key":"sk-synthetic",
            "models":[
                "notclaude-4-7-sonnet",
                "magnum-opus-5-5",
                "opus-5.5x",
                "claude-opus-5-5abc",
                "claude-opus-4-7abc",
                "claude-opus-5-5",
                "claude-sonnet-4-7",
                "claude-3-7-sonnet",
                "unknown-model",
                "ultra-only-model"
            ],
            "model_caps":{
                "claude-opus-5-5":{"levels":["low","high"]},
                "claude-sonnet-4-7":{"levels":["minimal"]},
                "claude-3-7-sonnet":{"levels":["low","high","ultra"]},
                "unknown-model":{"levels":["minimal","ultra"]},
                "ultra-only-model":{"levels":["ultra"]}
            }}
    },"groups":{},"agent_routes":{}}));
    let client = reqwest::Client::new();

    // Every model with `reasoning: false` is refused on both Responses and Chat, with no upstream call.
    for model in [
        "ant/notclaude-4-7-sonnet",
        "ant/magnum-opus-5-5",
        "ant/unknown-model",
        "ant/claude-opus-5-5",
    ] {
        let resp = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":model,"input":"hi","reasoning_effort":"xhigh"}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "responses {model}");
        let err: Value = resp.json().await.unwrap();
        assert_eq!(err["error"]["code"], "unsupported_reasoning_effort");

        let chat = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(&json!({"model":model,"max_tokens":128,"reasoning_effort":"xhigh","messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(chat.status(), 400, "chat {model}");
        let err: Value = chat.json().await.unwrap();
        assert_eq!(err["error"]["code"], "unsupported_reasoning_effort");
    }
    assert!(take(&ant_log).is_empty());

    // Explicit `levels` on a known Claude is respected on Responses and Chat.
    let ok = client
        .post(format!("http://{}/v1/responses", gw.addr))
        .json(&json!({"model":"ant2/claude-opus-5-5","input":"hi","reasoning":{"effort":"high"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let refused = client
        .post(format!("http://{}/v1/responses", gw.addr))
        .json(&json!({"model":"ant2/claude-opus-5-5","input":"hi","reasoning":{"effort":"xhigh"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    assert_eq!(take(&ant_log).len(), 1);

    // `minimal`-only catalog on an adaptive Claude advertises no levels and refuses `minimal`/`low`.
    for effort in ["minimal", "low"] {
        let resp = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":"ant2/claude-sonnet-4-7","input":"hi","reasoning":{"effort":effort}}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "responses minimal-only {effort}");
        let chat = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(&json!({"model":"ant2/claude-sonnet-4-7","max_tokens":128,"reasoning_effort":effort,"messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(chat.status(), 400, "chat minimal-only {effort}");
    }
    assert!(take(&ant_log).is_empty());

    // Without model_caps, lookalikes and malformed version suffixes are NOT treated as adaptive Claude.
    for model in [
        "ant2/notclaude-4-7-sonnet",
        "ant2/magnum-opus-5-5",
        "ant2/opus-5.5x",
        "ant2/claude-opus-5-5abc",
        "ant2/claude-opus-4-7abc",
    ] {
        let ok = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":model,"input":"hi","reasoning":{"effort":"xhigh"},"max_output_tokens":32768}))
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200, "{model}");
        let seen = take(&ant_log);
        assert_eq!(seen.len(), 1);
        let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
        assert_eq!(body["thinking"]["type"], "enabled", "{model}");
        assert_eq!(body["thinking"]["budget_tokens"], 16384, "{model}");
        assert!(body.get("output_config").is_none(), "{model}");
    }

    // Budget/unknown models with `ultra` in model_caps refuse `ultra` on both
    // Responses and Chat while accepting their valid mapped levels (`high`/`minimal`).
    for (model, ok_effort, expected_budget) in [
        ("ant2/claude-3-7-sonnet", "high", 8192u64),
        ("ant2/unknown-model", "minimal", 1024u64),
    ] {
        let resp_bad = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":model,"input":"hi","reasoning":{"effort":"ultra"}}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp_bad.status(), 400, "responses ultra {model}");
        let chat_bad = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(&json!({"model":model,"max_tokens":16384,"reasoning_effort":"ultra","messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(chat_bad.status(), 400, "chat ultra {model}");
        assert!(take(&ant_log).is_empty());

        let resp_ok = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({"model":model,"input":"hi","reasoning":{"effort":ok_effort},"max_output_tokens":16384}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp_ok.status(), 200, "responses {ok_effort} {model}");
        let chat_ok = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(&json!({"model":model,"max_tokens":16384,"reasoning_effort":ok_effort,"messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(chat_ok.status(), 200, "chat {ok_effort} {model}");
        let seen = take(&ant_log);
        assert_eq!(seen.len(), 2);
        for req in seen {
            let body: Value = serde_json::from_slice(&req.body).unwrap();
            assert_eq!(body["thinking"]["type"], "enabled");
            assert_eq!(body["thinking"]["budget_tokens"], expected_budget);
        }
    }

    // `/v1/models` reflects explicit denials, narrower levels, and never advertises 5 levels for lookalikes.
    let catalog: Value = client
        .get(format!("http://{}/v1/models", gw.addr))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rows = catalog["data"].as_array().unwrap();
    let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap();
    for id in [
        "ant/notclaude-4-7-sonnet",
        "ant/magnum-opus-5-5",
        "ant/unknown-model",
        "ant/claude-opus-5-5",
    ] {
        let r = row(id);
        assert_eq!(r["reasoning"], false, "{id}");
        assert!(r.get("reasoning_levels").is_none(), "{id}");
        assert!(r.get("supported_reasoning_levels").is_none(), "{id}");
    }
    assert_eq!(
        row("ant2/claude-opus-5-5")["reasoning_levels"],
        json!(["low", "high"])
    );
    let min_only = row("ant2/claude-sonnet-4-7");
    assert_eq!(min_only["reasoning"], false);
    assert!(min_only.get("reasoning_levels").is_none());
    assert!(min_only.get("supported_reasoning_levels").is_none());
    assert_eq!(
        row("ant2/claude-3-7-sonnet")["reasoning_levels"],
        json!(["low", "high"])
    );
    assert_eq!(
        row("ant2/unknown-model")["reasoning_levels"],
        json!(["minimal"])
    );
    let ultra_only = row("ant2/ultra-only-model");
    assert_eq!(ultra_only["reasoning"], false);
    assert!(ultra_only.get("reasoning_levels").is_none());
    assert!(ultra_only.get("supported_reasoning_levels").is_none());
    for id in [
        "ant2/notclaude-4-7-sonnet",
        "ant2/magnum-opus-5-5",
        "ant2/opus-5.5x",
        "ant2/claude-opus-5-5abc",
        "ant2/claude-opus-4-7abc",
    ] {
        assert!(row(id).get("reasoning_levels").is_none(), "{id}");
    }
}

#[tokio::test]
async fn escaped_responses_reasoning_effort_is_consistent_regardless_of_input_and_encoding() {
    let (ant, ant_log) = recording_upstream().await;
    let (oai, oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();
    let url = format!("http://{}/v1/responses", gw.addr);

    for (model, log, is_anthropic) in [
        ("ant/claude-opus-5-5", &ant_log, true),
        ("oai/glm-5.4", &oai_log, false),
    ] {
        for encoding in ["identity", "gzip", "zstd"] {
            for input in ["hi", "reasoning_effort", r#"\u4e2d\u6587"#] {
                let raw = format!(
                    r#"{{"model":"{model}","reasoning\u005feffort":"high","input":"{input}"}}"#
                );
                let payload = match encoding {
                    "identity" => raw.into_bytes(),
                    "gzip" => {
                        let mut enc = flate2::write::GzEncoder::new(
                            Vec::new(),
                            flate2::Compression::default(),
                        );
                        enc.write_all(raw.as_bytes()).unwrap();
                        enc.finish().unwrap()
                    }
                    "zstd" => zstd::stream::encode_all(raw.as_bytes(), 0).unwrap(),
                    _ => unreachable!(),
                };
                let mut req = client
                    .post(&url)
                    .header("content-type", "application/json")
                    .body(payload);
                if encoding != "identity" {
                    req = req.header("content-encoding", encoding);
                }
                let res = req.send().await.unwrap();
                assert_eq!(
                    res.status(),
                    200,
                    "model={model} encoding={encoding} input={input}"
                );
                let seen = take(log);
                assert_eq!(seen.len(), 1);
                let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
                if is_anthropic {
                    assert_eq!(body["thinking"], json!({"type":"adaptive"}));
                    assert_eq!(body["output_config"], json!({"effort":"high"}));
                } else {
                    assert_eq!(body["reasoning"], json!({"effort":"high"}));
                    assert!(body.get("reasoning_effort").is_none());
                }
            }
        }
    }
}

#[tokio::test]
async fn whitespace_only_text_blocks_are_not_marked_with_cache_control() {
    let (ant, ant_log) = recording_upstream().await;
    let (oai, _oai_log) = recording_upstream().await;
    let gw = start(config(&ant, &oai));
    let client = reqwest::Client::new();

    // Chat -> Messages: whitespace-only string and array text block.
    for content in [json!("   \n\t"), json!([{"type":"text","text":"   \n\t"}])] {
        let res = client
            .post(format!("http://{}/v1/chat/completions", gw.addr))
            .json(&json!({
                "model":"ant/claude-opus-5-5","max_tokens":32,
                "messages":[{"role":"user","content":content}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let seen = take(&ant_log);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0]
                .body
                .windows(13)
                .filter(|w| w == b"cache_control")
                .count(),
            0
        );
    }

    // Responses -> Messages: whitespace-only input string and input_text block.
    for input in [
        json!("   \n\t"),
        json!([{"type":"message","role":"user","content":[{"type":"input_text","text":"   \n\t"}]}]),
    ] {
        let res = client
            .post(format!("http://{}/v1/responses", gw.addr))
            .json(&json!({
                "model":"ant/claude-opus-5-5",
                "input":input
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let seen = take(&ant_log);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0]
                .body
                .windows(13)
                .filter(|w| w == b"cache_control")
                .count(),
            0
        );
    }

    // Trailing whitespace assistant message falls back to prior non-whitespace message / tool_result.
    let chat_fallback = client
        .post(format!("http://{}/v1/chat/completions", gw.addr))
        .json(&json!({
            "model":"ant/claude-opus-5-5","max_tokens":32,
            "messages":[
                {"role":"user","content":"hi"},
                {"role":"assistant","content":null,"tool_calls":[{"id":"c1","type":"function","function":{"name":"f","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"c1","content":"done"},
                {"role":"assistant","content":"   \n\t"}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(chat_fallback.status(), 200);
    let seen = take(&ant_log);
    assert_eq!(seen.len(), 1);
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body.to_string().matches("cache_control").count(), 1);
    assert_eq!(
        body["messages"][2]["content"][0]["cache_control"],
        json!({"type":"ephemeral"})
    );
    assert!(
        body["messages"][3]["content"][0]
            .get("cache_control")
            .is_none()
    );

    let resp_fallback = client
        .post(format!("http://{}/v1/responses", gw.addr))
        .json(&json!({
            "model":"ant/claude-opus-5-5",
            "input":[
                {"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]},
                {"type":"function_call","call_id":"c1","name":"f","arguments":"{}"},
                {"type":"function_call_output","call_id":"c1","output":"done"},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"   \n\t"}]}
            ]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_fallback.status(), 200);
    let seen = take(&ant_log);
    assert_eq!(seen.len(), 1);
    let body: Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body.to_string().matches("cache_control").count(), 1);
    assert_eq!(
        body["messages"][2]["content"][0]["cache_control"],
        json!({"type":"ephemeral"})
    );
    assert!(
        body["messages"][3]["content"][0]
            .get("cache_control")
            .is_none()
    );
}
