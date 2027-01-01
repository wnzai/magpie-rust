//! Exercises production bridge, SSE validation and privacy through a loopback upstream.

use std::{io, process::Stdio, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::Request,
    http::header,
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

const ORIGINAL: &str = "caller🧪/restore";
const UPSTREAM_ONLY: &str = "upstream🧪/hide";
const ARGUMENTS: &str = "{\"city\":\"東京\",\"note\":\"a\\nb\\t雪\"}";

#[derive(Clone, Copy)]
enum Protocol {
    Chat,
    Messages,
    Responses,
}

impl Protocol {
    fn usage(self, value: &Value) -> (&Value, &Value) {
        match self {
            Self::Chat => (
                &value["usage"]["prompt_tokens"],
                &value["usage"]["completion_tokens"],
            ),
            Self::Messages | Self::Responses => (
                &value["usage"]["input_tokens"],
                &value["usage"]["output_tokens"],
            ),
        }
    }

    fn answer(self) -> Value {
        let args: Value = serde_json::from_str(ARGUMENTS).unwrap();
        match self {
            Self::Chat => json!({
                "id":"chat_run23","object":"chat.completion","model":"gpt-4o",
                "choices":[{"index":0,"finish_reason":"tool_calls","message":{
                    "role":"assistant","content":"safe 🧪","reasoning_content":"think 雪",
                    "tool_calls":[{"id":"call_run23","type":"function","function":{"name":"lookup","arguments":ARGUMENTS}}]
                }}],
                "usage":{"prompt_tokens":19,"completion_tokens":7,"total_tokens":26}
            }),
            Self::Messages => json!({
                "id":"msg_run23","type":"message","model":"claude-sonnet-4-20250514","role":"assistant",
                "content":[{"type":"thinking","thinking":"think 雪"},{"type":"text","text":"safe 🧪"},
                    {"type":"tool_use","id":"call_run23","name":"lookup","input":args}],
                "stop_reason":"tool_use","stop_sequence":null,"usage":{"input_tokens":19,"output_tokens":7}
            }),
            Self::Responses => json!({
                "id":"resp_run23","object":"response","model":"gpt-4o","status":"completed",
                "output":[{"id":"rs_run23","type":"reasoning","summary":[{"type":"summary_text","text":"think 雪"}]},
                    {"id":"msg_run23","type":"message","role":"assistant","content":[{"type":"output_text","text":"safe 🧪"}]},
                    response_tool("completed", ARGUMENTS)],
                "usage":{"input_tokens":19,"output_tokens":7,"total_tokens":26}
            }),
        }
    }
}

fn response_tool(status: &str, arguments: &str) -> Value {
    json!({"type":"function_call","id":"fc_run23","call_id":"call_run23","name":"lookup","status":status,"arguments":arguments})
}

fn frames(protocol: Protocol, fragments: &[&str], failure: Option<&str>) -> String {
    let mut out = String::from(": heartbeat\r\n\r\n");
    let mut emit = |v: Value| {
        if let Some(kind) = v["type"].as_str() {
            out.push_str(&format!("event: {kind}\r\n"));
        }
        out.push_str(&format!("data: {v}\r\n\r\n"));
    };
    let chat = |delta: Value, finish: Value| {
        json!({"id":"chat_run23","object":"chat.completion.chunk","model":"gpt-4o",
               "choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    };
    let anth_delta = |i, delta| json!({"type":"content_block_delta","index":i,"delta":delta});
    let response_message = |status, content| json!({"id":"msg_run23","type":"message","role":"assistant","status":status,"content":content});
    let mut initial = Protocol::Responses.answer();
    initial["status"] = json!("in_progress");
    initial["output"] = json!([]);
    initial["usage"] = Value::Null;
    match protocol {
        Protocol::Chat => {
            emit(chat(json!({"role":"assistant"}), Value::Null));
            emit(chat(json!({"reasoning_content":"think 雪"}), Value::Null));
        }
        Protocol::Messages => {
            emit(
                json!({"type":"message_start","message":{"id":"msg_run23","type":"message","role":"assistant","model":"claude-sonnet-4-20250514","content":[],"usage":{"input_tokens":19,"output_tokens":0}}}),
            );
            emit(
                json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            );
            emit(anth_delta(
                0,
                json!({"type":"thinking_delta","thinking":"think 雪"}),
            ));
            emit(json!({"type":"content_block_stop","index":0}));
            emit(
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            );
        }
        Protocol::Responses => {
            emit(json!({"type":"response.created","response":initial}));
            let reasoning = Protocol::Responses.answer()["output"][0].clone();
            emit(
                json!({"type":"response.output_item.added","output_index":2,"item":{"type":"reasoning","id":"rs_run23","summary":[]}}),
            );
            emit(
                json!({"type":"response.reasoning_summary_text.delta","output_index":2,"item_id":"rs_run23","summary_index":0,"delta":"think 雪"}),
            );
            emit(json!({"type":"response.output_item.done","output_index":2,"item":reasoning}));
            emit(
                json!({"type":"response.output_item.added","output_index":0,"item":response_message("in_progress", json!([]))}),
            );
        }
    }
    for &text in fragments {
        emit(match protocol {
            Protocol::Chat => chat(json!({"content":text}), Value::Null),
            Protocol::Messages => anth_delta(1, json!({"type":"text_delta","text":text})),
            Protocol::Responses => {
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_run23","delta":text})
            }
        });
    }
    if let Some(failure) = failure {
        match failure {
            "oversized-run23" => {
                out.push_str("data: ");
                out.extend(std::iter::repeat_n('x', 32 * 1024 * 1024 + 1));
                out.push_str("\r\n\r\n");
            }
            "invalid-run23" => out.push_str("data: {\"oops\":!!}\r\n\r\n"),
            _ => out.push_str("data: {\"unterminated\":"),
        }
        return out;
    }
    match protocol {
        Protocol::Chat => {
            emit(chat(
                json!({"tool_calls":[{"index":0,"id":"call_run23","type":"function","function":{"name":"lookup","arguments":""}}]}),
                Value::Null,
            ));
            for part in [&ARGUMENTS[..12], &ARGUMENTS[12..]] {
                emit(chat(
                    json!({"tool_calls":[{"index":0,"function":{"arguments":part}}]}),
                    Value::Null,
                ));
            }
            emit(chat(json!({}), json!("tool_calls")));
            emit(
                json!({"id":"chat_run23","object":"chat.completion.chunk","model":"gpt-4o","choices":[],"usage":{"prompt_tokens":19,"completion_tokens":7,"total_tokens":26}}),
            );
            out.push_str("data: [DONE]\n\n");
        }
        Protocol::Messages => {
            emit(json!({"type":"content_block_stop","index":1}));
            emit(
                json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"call_run23","name":"lookup","input":{}}}),
            );
            for part in [&ARGUMENTS[..12], &ARGUMENTS[12..]] {
                emit(anth_delta(
                    2,
                    json!({"type":"input_json_delta","partial_json":part}),
                ));
            }
            emit(json!({"type":"content_block_stop","index":2}));
            emit(
                json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":7}}),
            );
            emit(json!({"type":"message_stop"}));
        }
        Protocol::Responses => {
            let message = response_message(
                "completed",
                json!([{"type":"output_text","text":fragments.concat(),"annotations":[]}]),
            );
            emit(json!({"type":"response.output_item.done","output_index":0,"item":message}));
            emit(
                json!({"type":"response.output_item.added","output_index":1,"item":response_tool("in_progress", "")}),
            );
            for part in [&ARGUMENTS[..12], &ARGUMENTS[12..]] {
                emit(
                    json!({"type":"response.function_call_arguments.delta","output_index":1,"item_id":"fc_run23","delta":part}),
                );
            }
            emit(
                json!({"type":"response.function_call_arguments.done","output_index":1,"item_id":"fc_run23","arguments":ARGUMENTS}),
            );
            emit(
                json!({"type":"response.output_item.done","output_index":1,"item":response_tool("completed", ARGUMENTS)}),
            );
            let mut response = Protocol::Responses.answer();
            response["output"] = json!([
                response["output"][0],
                message,
                response_tool("completed", ARGUMENTS)
            ]);
            emit(json!({"type":"response.completed","response":response}));
        }
    }
    out
}

async fn upstream(req: Request) -> Response {
    let protocol = match req.uri().path() {
        "/v1/chat/completions" => Protocol::Chat,
        "/v1/messages" => Protocol::Messages,
        "/v1/responses" => Protocol::Responses,
        _ => return axum::http::StatusCode::NOT_FOUND.into_response(),
    };
    let body = axum::body::to_bytes(req.into_body(), 64 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    if value["stream"] != true {
        return axum::Json(protocol.answer()).into_response();
    }
    let body = std::str::from_utf8(&body).unwrap();
    assert!(!body.contains(ORIGINAL), "request leaked the caller canary");
    let placeholder = body.find("{{TOKEN_").map(|start| {
        let end = body[start..].find("}}").unwrap() + start + 2;
        &body[start..end]
    });
    let failure = ["oversized-run23", "invalid-run23", "truncated-run23"]
        .into_iter()
        .find(|kind| body.contains(kind));
    let mut fragments = vec!["safe 🧪 "];
    if body.contains("private-run23") {
        let placeholder = placeholder.expect("request did not redact the caller canary");
        fragments.extend([
            "upstream🧪",
            "/hide ",
            &placeholder[..9],
            &placeholder[9..],
            " done.",
        ]);
    }
    let wire = frames(protocol, &fragments, failure);
    let utf8_split = wire.find("🧪").unwrap() + 2;
    let wire = Bytes::from(wire);
    let chunks = async_stream::stream! {
        yield Ok::<_, io::Error>(wire.slice(..utf8_split));
        tokio::time::sleep(Duration::from_millis(5)).await;
        for start in (utf8_split..wire.len()).step_by(4093) {
            yield Ok(wire.slice(start..(start + 4093).min(wire.len())));
        }
    };
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(chunks),
    )
        .into_response()
}

struct Gateway {
    addr: std::net::SocketAddr,
    _child: Child,
    _home: tempfile::TempDir,
}

impl Gateway {
    async fn start() -> Self {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream_addr = socket.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(socket, Router::new().fallback(post(upstream)))
                .await
                .unwrap();
        });
        let home = tempfile::Builder::new()
            .prefix("orca-magpie-rust-run23-hotpath-")
            .tempdir()
            .unwrap();
        let command = || {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            for key in [
                "CODEX_HOME",
                "CLAUDE_CONFIG_DIR",
                "XDG_CONFIG_HOME",
                "OPENCODE_CONFIG",
                "GEMINI_CLI_HOME",
            ] {
                cmd.env_remove(key);
            }
            for (key, _) in std::env::vars_os() {
                if key.to_string_lossy().starts_with("MAGPIE_RUST_") {
                    cmd.env_remove(key);
                }
            }
            cmd.env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
                .env(
                    "MAGPIE_RUST_PRIVACY_LITERALS",
                    format!("{ORIGINAL},{UPSTREAM_ONLY}"),
                )
                .arg("--home")
                .arg(home.path());
            cmd
        };
        let url = format!("http://{upstream_addr}");
        let provider = command()
            .args([
                "provider",
                "add",
                "run23-responses",
                "--protocol",
                "openai-responses",
                "--base-url",
                &url,
                "--api-key",
                "fake",
            ])
            .output()
            .await
            .unwrap();
        assert!(
            provider.status.success(),
            "{}",
            String::from_utf8_lossy(&provider.stderr)
        );
        let mut child = command()
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--upstream",
                &format!("http://{upstream_addr}"),
                "--privacy",
                "--duplicate-window-ms",
                "0",
                "--openai-api-key",
                "fake",
                "--anthropic-api-key",
                "fake",
            ])
            .kill_on_drop(true)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = timeout(Duration::from_secs(15), async {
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
        .unwrap();
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self {
            addr,
            _child: child,
            _home: home,
        }
    }

    async fn request(
        &self,
        route: &str,
        model: &str,
        prompt: &str,
        streaming: bool,
    ) -> reqwest::Response {
        let mut v = if route.ends_with("/responses") {
            json!({"model":model,"input":prompt,"stream":streaming})
        } else {
            json!({"model":model,"messages":[{"role":"user","content":prompt}],"stream":streaming})
        };
        if route.ends_with("/messages") {
            v["max_tokens"] = json!(128);
        }
        if streaming && route.ends_with("/chat/completions") {
            v["stream_options"] = json!({"include_usage":true});
        }
        let res = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
            .post(format!("http://{}{route}", self.addr))
            .json(&v)
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200, "{route}");
        res
    }
}

const BRIDGES: &[(&str, &str, Protocol)] = &[
    ("/v1/messages", "run23-responses/gpt-4o", Protocol::Messages),
    (
        "/bridge/v1/chat/completions",
        "claude-sonnet-4-20250514",
        Protocol::Chat,
    ),
    ("/bridge/v1/messages", "gpt-4o", Protocol::Messages),
    (
        "/bridge/v1/responses",
        "claude-sonnet-4-20250514",
        Protocol::Responses,
    ),
];

fn parsed_events(raw: &str) -> impl Iterator<Item = Value> {
    raw.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|line| *line != "[DONE]")
        .map(|line| serde_json::from_str(line).unwrap())
}

#[tokio::test]
async fn bridge_tools_usage_and_private_utf8_round_trip() {
    let gateway = Gateway::start().await;
    for &(path, model, client) in BRIDGES {
        let answer = gateway
            .request(path, model, "plain fixture", false)
            .await
            .json::<Value>()
            .await
            .unwrap();
        let (input, output) = client.usage(&answer);
        assert_eq!(
            (input.as_u64(), output.as_u64()),
            (Some(19), Some(7)),
            "{path}"
        );
        let (text, thinking, args) = match client {
            Protocol::Chat => {
                let msg = &answer["choices"][0]["message"];
                assert_eq!(answer["choices"][0]["finish_reason"], "tool_calls");
                assert_eq!(msg["tool_calls"][0]["id"], "call_run23");
                (
                    &msg["content"],
                    &msg["reasoning_content"],
                    serde_json::from_str(
                        msg["tool_calls"][0]["function"]["arguments"]
                            .as_str()
                            .unwrap(),
                    )
                    .unwrap(),
                )
            }
            Protocol::Messages => {
                assert_eq!(answer["stop_reason"], "tool_use");
                assert_eq!(answer["content"][2]["id"], "call_run23");
                (
                    &answer["content"][1]["text"],
                    &answer["content"][0]["thinking"],
                    answer["content"][2]["input"].clone(),
                )
            }
            Protocol::Responses => {
                assert_eq!(answer["status"], "completed");
                assert_eq!(answer["output"][2]["call_id"], "call_run23");
                (
                    &answer["output"][1]["content"][0]["text"],
                    &answer["output"][0]["summary"][0]["text"],
                    serde_json::from_str(answer["output"][2]["arguments"].as_str().unwrap())
                        .unwrap(),
                )
            }
        };
        assert_eq!(text, "safe 🧪");
        assert_eq!(thinking, "think 雪");
        assert_eq!(args, serde_json::from_str::<Value>(ARGUMENTS).unwrap());

        let wire = gateway
            .request(path, model, &format!("private-run23 {ORIGINAL}"), true)
            .await
            .text()
            .await
            .unwrap();
        assert!(!wire.contains(UPSTREAM_ONLY), "{path}");
        assert!(
            !wire.replace("{{TOKEN_REDACTED}}", "").contains("{{TOKEN_"),
            "{path}"
        );
        let mut text = String::new();
        let mut thinking = String::new();
        let mut args = String::new();
        let mut counts = (None, None);
        for event in parsed_events(&wire) {
            let (t, r, a, usage) = match client {
                Protocol::Chat => {
                    let delta = &event["choices"][0]["delta"];
                    (
                        &delta["content"],
                        &delta["reasoning_content"],
                        &delta["tool_calls"][0]["function"]["arguments"],
                        &event,
                    )
                }
                Protocol::Messages => {
                    let delta = &event["delta"];
                    (
                        &delta["text"],
                        &delta["thinking"],
                        &delta["partial_json"],
                        if event["type"] == "message_start" {
                            &event["message"]
                        } else {
                            &event
                        },
                    )
                }
                Protocol::Responses => (
                    if event["type"] == "response.output_text.delta" {
                        &event["delta"]
                    } else {
                        &Value::Null
                    },
                    if event["type"] == "response.reasoning_summary_text.delta" {
                        &event["delta"]
                    } else {
                        &Value::Null
                    },
                    if event["type"] == "response.function_call_arguments.delta" {
                        &event["delta"]
                    } else {
                        &Value::Null
                    },
                    &event["response"],
                ),
            };
            text.push_str(t.as_str().unwrap_or_default());
            thinking.push_str(r.as_str().unwrap_or_default());
            args.push_str(a.as_str().unwrap_or_default());
            let (input, output) = client.usage(usage);
            counts.0 = input.as_u64().or(counts.0);
            counts.1 = output.as_u64().or(counts.1);
        }
        assert_eq!(
            text,
            format!("safe 🧪 {{{{TOKEN_REDACTED}}}} {ORIGINAL} done."),
            "{path}"
        );
        assert_eq!(thinking, "think 雪", "{path}");
        assert_eq!(
            serde_json::from_str::<Value>(&args).unwrap(),
            serde_json::from_str::<Value>(ARGUMENTS).unwrap(),
            "{path}"
        );
        assert_eq!(counts, (Some(19), Some(7)), "{path}");
    }
}

#[tokio::test]
async fn malformed_truncated_and_oversized_sse_fail_after_the_safe_prefix() {
    let gateway = Gateway::start().await;
    for prompt in ["invalid-run23", "truncated-run23", "oversized-run23"] {
        let mut stream = gateway
            .request("/bridge/v1/messages", "gpt-4o", prompt, true)
            .await
            .bytes_stream();
        let mut observed = Vec::new();
        let mut failed = false;
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => observed.extend_from_slice(&bytes),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        let observed = std::str::from_utf8(&observed).unwrap();
        assert!(failed, "{prompt}");
        assert!(observed.contains("safe 🧪"), "{prompt}");
        assert!(!observed.contains("message_stop"), "{prompt}");
        assert!(observed.len() < 4096, "{prompt}");
    }
}
