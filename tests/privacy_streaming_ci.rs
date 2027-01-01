//! Exercise privacy at the HTTP boundary with synthetic canaries and a local SSE upstream.

use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::header,
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::{sleep, timeout},
};

const URLS: &[(&str, &str, &str)] = &[
    ("http://", "user:run11-secret", "localhost"),
    ("https://", "user:run11-secret", "host:8080/path"),
    ("postgres://", ":run11-secret", "[::1]:5432/db"),
    ("postgresql://", "us%40er:run11%2Fsecret%40", "host/db"),
    ("mysql://", "user:run11-secret", "host:3306/db"),
    ("redis://", "user:run11-secret", "localhost/0"),
    ("rediss://", "user:run11-secret", "cache.example.test"),
    ("mongodb://", "user:run11-secret", "db1:27017,db2:27017/db"),
    (
        "mongodb+srv://",
        "user:run11-secret",
        "cluster.example.test/db",
    ),
    ("amqp://", "user:run11-secret", "host:5672/vhost"),
    ("amqps://", "user:run11-secret", "host/vhost"),
    ("ws://", "user:run11-secret", "localhost/socket"),
    ("wss://", "user:run11-secret", "[2001:db8::1]/socket"),
    ("ftp://", "user:run11-secret", "host/directory"),
    ("ftps://", "user:p'ass%40word", "host/path"),
    ("sftp://", "user:run11-secret", "host/directory"),
    ("HTTPS://", "ghp_xxx", "github.com/org/repo"),
    ("HTTP://", "uppercase:http-secret", "host"),
    ("POSTGRES://", "uppercase:pg-secret", "host/db"),
    ("HTTPS://", URL_USERINFO, "host:8443/pkg@1.2.3"),
];
const SAFE_URLS: &str = concat!(
    "https://example.com/a@b https://example.com/a@b.test https://github.com/org/repo ",
    "https://example.com?q=a@b.test ",
    "https://example.com/pkg@1.2.3/index.js ",
    "https://cdn.jsdelivr.net/npm/@scope/pkg@1.2.3/dist/index.mjs ",
    "https://example.com/path/user@domain ",
    "https://example.com/?tag=v1@beta ",
    "https://example.com/#user@section",
);
const URL_USERINFO: &str = "Admin:P@ss";
const RAW_AT_URL: &str = "HTTPS://Admin:P@ss@host:8443/pkg@1.2.3";
const REDACTED_AT_URL: &str = "HTTPS://{{TOKEN_REDACTED}}@host:8443/pkg@1.2.3";
const LITERAL: &str = "custom🧪/run11=hide";
const URL_CANARY: &str = "http://only:upstream%40canary@[::1]:8080/a@b.test";
const URL_SAFE: &str = "http://{{TOKEN_REDACTED}}@[::1]:8080/a@b.test";
const TOOL: &str = r#"{ "url": "https://run11:args\u0040canary@db.test/p", "key": "sk\u002dproj-run11Args123456789012345", "note": "\uD83E\uDDEA quote: \" backslash: \\" }"#;
const SPECS: &[(&str, &str)] = &[
    ("sk-abcdef123456789012345", "API_KEY"),
    ("sk-proj-abcdef123456789012345", "API_KEY"),
    ("sk-ant-abcdef123456789012345", "API_KEY"),
    ("ghp_abcdefghijklmnopqrstuvwxyz0123", "API_KEY"),
    ("AKIA1234567890123456", "API_KEY"),
    ("AIzaabcdefghijklmnopqrstuvwxyz123456789", "API_KEY"),
    ("Bearer example.token+run11/1234567890=", "TOKEN"),
    ("eyJabcdefghijk.eyJabcdefghijk.run11signature", "TOKEN"),
    ("run11-mail@example.test", "EMAIL"),
    (
        "-----BEGIN PRIVATE KEY-----\nRUN11_PRIVATE_MATERIAL\n-----END PRIVATE KEY-----",
        "PRIVATE_KEY",
    ),
    ("4111-1111-1111-1111", "CARD"),
    ("4111 1111 1111 1111", "CARD"),
    ("123-45-6789", "ID_NUMBER"),
    (LITERAL, "TOKEN"),
];

fn canaries() -> (String, String) {
    let mut raw = format!("🧪\"{URL_CANARY} {RAW_AT_URL} ");
    let mut expected = format!("🧪\"{URL_SAFE} {REDACTED_AT_URL} ");
    for &(secret, kind) in SPECS {
        raw.push_str(secret);
        raw.push_str("❄ ");
        if secret.starts_with("Bearer ") {
            expected.push_str("Bearer ");
        }
        expected.push_str(&format!("{{{{{kind}_REDACTED}}}}❄ "));
    }
    raw.push_str(SAFE_URLS);
    expected.push_str(SAFE_URLS);
    raw.push_str(" safe tail");
    expected.push_str(" safe tail");
    (raw, expected)
}

fn fragments(text: &str, mode: usize) -> Vec<&str> {
    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect();
    let n = boundaries.len() - 1;
    let cuts = match mode {
        0 => (0..=n).collect(),
        1 => (0..n).step_by(2).chain([n]).collect(),
        2 if n >= 3 => {
            // Derive two reproducible pseudorandom cuts from the fixture bytes.
            let seed = text.bytes().fold(0x811c_9dc5u32, |hash, byte| {
                (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
            });
            let first = 1 + seed as usize % (n - 2);
            let second = first + 1 + seed.rotate_left(13) as usize % (n - first - 1);
            vec![0, first, second, n]
        }
        _ => vec![0, n],
    };
    cuts.windows(2)
        .map(|w| &text[boundaries[w[0]]..boundaries[w[1]]])
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Protocol {
    Chat,
    Messages,
    Responses,
}

fn emit(out: &mut String, mut data: Value, protocol: Protocol) {
    if protocol != Protocol::Chat {
        out.push_str("event: ");
        out.push_str(data["type"].as_str().unwrap());
        out.push_str("\r\n");
    }
    if protocol == Protocol::Responses {
        // Count preceding events to assign a consecutive upstream sequence.
        data["sequence_number"] = json!(out.matches("\r\n\r\n").count());
    }
    out.push_str("data: ");
    out.push_str(&data.to_string());
    out.push_str("\r\n\r\n");
}

fn wire(
    protocol: Protocol,
    text: &str,
    args: Option<&str>,
    split: usize,
    truncated: bool,
) -> String {
    let mut out = String::new();
    let mut send = |v| emit(&mut out, v, protocol);
    let response = |status, output| {
        json!({
            "id":"resp_ci","object":"response","status":status,"model":"gpt-4o","output":output,
            "usage":{"input_tokens":19,"output_tokens":7,"total_tokens":26}
        })
    };
    let text_part = |text| json!({"type":"output_text","text":text,"annotations":[]});
    let message = |status, content| {
        json!({
            "id":"msg_ci","type":"message","role":"assistant","status":status,"content":content
        })
    };
    let function = |status, args| {
        json!({
            "type":"function_call","id":"fc_ci","call_id":"call_ci","name":"lookup",
            "status":status,"arguments":args
        })
    };
    let chat = |delta, finish, usage| {
        json!({
            "id":"chatcmpl_ci","object":"chat.completion.chunk","created":1735000000,"model":"gpt-4o",
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}], "usage":usage
        })
    };

    match protocol {
        Protocol::Chat => send(chat(json!({"role":"assistant"}), Value::Null, Value::Null)),
        Protocol::Messages => {
            send(
                json!({"type":"message_start","message":{"id":"msg_ci","type":"message","role":"assistant","model":"claude-sonnet-4-20250514","content":[],"usage":{"input_tokens":19,"output_tokens":0}}}),
            );
            send(
                json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            );
        }
        Protocol::Responses => {
            send(json!({"type":"response.created","response":response("in_progress", json!([]))}));
            send(
                json!({"type":"response.output_item.added","output_index":0,"item":message("in_progress", json!([]))}),
            );
        }
    }

    for frag in fragments(text, split) {
        send(match protocol {
            Protocol::Chat => chat(json!({"content":frag}), Value::Null, Value::Null),
            Protocol::Messages => {
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":frag}})
            }
            Protocol::Responses => {
                json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"item_id":"msg_ci","delta":frag})
            }
        });
    }

    if truncated {
        out.push_str("data: {\"unterminated\":");
        return out;
    }

    let final_message = message("completed", json!([text_part(text)]));
    match protocol {
        Protocol::Chat => (),
        Protocol::Messages => send(json!({"type":"content_block_stop","index":0})),
        Protocol::Responses => {
            send(
                json!({"type":"response.output_text.done","output_index":0,"content_index":0,"item_id":"msg_ci","text":text}),
            );
            send(json!({"type":"response.output_item.done","output_index":0,"item":final_message}));
        }
    }

    if let Some(args) = args {
        match protocol {
            Protocol::Chat => send(chat(
                json!({"tool_calls":[{"index":0,"id":"call_ci","type":"function","function":{"name":"lookup","arguments":""}}]}),
                Value::Null,
                Value::Null,
            )),
            Protocol::Messages => send(
                json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call_ci","name":"lookup","input":{}}}),
            ),
            Protocol::Responses => send(
                json!({"type":"response.output_item.added","output_index":1,"item":function("in_progress", "")}),
            ),
        }
        for frag in fragments(args, split) {
            send(match protocol {
                Protocol::Chat => chat(
                    json!({"tool_calls":[{"index":0,"function":{"arguments":frag}}]}),
                    Value::Null,
                    Value::Null,
                ),
                Protocol::Messages => {
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":frag}})
                }
                Protocol::Responses => {
                    json!({"type":"response.function_call_arguments.delta","output_index":1,"item_id":"fc_ci","delta":frag})
                }
            });
        }
        match protocol {
            Protocol::Chat => (),
            Protocol::Messages => send(json!({"type":"content_block_stop","index":1})),
            Protocol::Responses => {
                send(
                    json!({"type":"response.function_call_arguments.done","output_index":1,"item_id":"fc_ci","arguments":args}),
                );
                send(
                    json!({"type":"response.output_item.done","output_index":1,"item":function("completed", args)}),
                );
            }
        }
    }

    match protocol {
        Protocol::Chat => {
            send(chat(
                json!({}),
                json!(if args.is_some() { "tool_calls" } else { "stop" }),
                Value::Null,
            ));
            send(
                json!({"id":"chatcmpl_ci","object":"chat.completion.chunk","model":"gpt-4o","choices":[],"usage":{"prompt_tokens":19,"completion_tokens":7,"total_tokens":26}}),
            );
            out.push_str("data: [DONE]\r\n\r\n");
        }
        Protocol::Messages => {
            send(
                json!({"type":"message_delta","delta":{"stop_reason":if args.is_some() {"tool_use"} else {"end_turn"},"stop_sequence":null},"usage":{"output_tokens":7}}),
            );
            send(json!({"type":"message_stop"}));
        }
        Protocol::Responses => {
            let mut output = vec![final_message];
            if let Some(args) = args {
                output.push(function("completed", args));
            }
            send(
                json!({"type":"response.completed","response":response("completed", json!(output))}),
            );
        }
    }
    out
}

#[derive(Default)]
struct MockState {
    hits: AtomicUsize,
    release: tokio::sync::Notify,
}

async fn mock(State(state): State<Arc<MockState>>, req: Request) -> Response {
    let protocol = match req.uri().path() {
        "/v1/chat/completions" => Protocol::Chat,
        "/v1/messages" => Protocol::Messages,
        "/v1/responses" => Protocol::Responses,
        path => panic!("unexpected upstream path {path}"),
    };
    let body = to_bytes(req.into_body(), 128 * 1024).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    state.hits.fetch_add(1, Ordering::Relaxed);
    if text.contains("test-prefix") {
        let start = json!({"choices":[{"index":0,"delta":{"content":"Ready now https://example.com/slow/path/"}}]});
        let chunks = async_stream::stream! {
            yield Ok::<Bytes, std::io::Error>(Bytes::from(format!("data: {start}\n\n")));
            state.release.notified().await;
            yield Ok(Bytes::from_static(b"data: [DONE]\n\n"));
        };
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            Body::from_stream(chunks),
        )
            .into_response();
    }
    if text.contains("test-window-limit") {
        let content = "x".repeat(17 * 1024);
        let held = format!("sk-proj-1{content}");
        let mut payload = String::new();
        for part in ["safe prefix! ", &held] {
            emit(
                &mut payload,
                json!({"choices":[{"index":0,"delta":{"content":part}}]}),
                protocol,
            );
        }
        payload.push_str("data: [DONE]\n\n");
        return sse(payload, &[4096]);
    }
    if text.contains("pem-boundary-") {
        let body: Value = serde_json::from_str(text).unwrap();
        let content = body["messages"][0]["content"].as_str().unwrap();
        let (case, masked) = content.split_once('\n').unwrap();
        assert!(!masked.contains(TRUNCATED_PEM_LINE));
        let count = masked.matches("{{PRIVATE_KEY_").count();
        match case {
            "pem-boundary-path" => {
                assert_eq!(count, 1);
                assert!(masked.ends_with("}}\nThanks"));
            }
            "pem-boundary-plain" | "pem-boundary-fields" | "pem-boundary-footer" => {
                let mut fields: Value = serde_json::from_str(masked).unwrap();
                while let Some(inner) = fields.as_str() {
                    fields = serde_json::from_str(inner).unwrap();
                }
                assert_eq!(fields["role"], "user");
                assert_eq!(count, if case == "pem-boundary-fields" { 2 } else { 1 });
                assert!(
                    fields["first"]
                        .as_str()
                        .unwrap()
                        .starts_with("{{PRIVATE_KEY_")
                );
                let second = fields["second"].as_str().unwrap();
                match case {
                    "pem-boundary-fields" => assert!(second.starts_with("{{PRIVATE_KEY_")),
                    "pem-boundary-footer" => assert!(second.starts_with("-----END ")),
                    _ => assert_eq!(second, "plain"),
                }
            }
            "pem-boundary-prose" => {
                assert_eq!(count, 2);
                assert!(masked.contains("}}\nThanks\n{{PRIVATE_KEY_"));
            }
            _ => panic!("unexpected case"),
        }
        return sse(wire(protocol, masked, None, 0, false), &[1, 3, 7]);
    }
    if text.contains("truncated-pem") {
        // The upstream must see neither the key payload nor a swallowed question.
        assert!(!text.contains(TRUNCATED_PEM_LINE), "{text}");
        assert!(text.contains(PEM_DISCUSSION), "{text}");
        let body: Value = serde_json::from_str(text).unwrap();
        let content = body["messages"][0]["content"].as_str().unwrap();
        let start = content.find("{{PRIVATE_KEY_").unwrap();
        // Echo the placeholder and everything after it, so the test sees
        // whether text typed after the key reached the upstream intact.
        let payload = format!("echo {}", &content[start..]);
        return sse(wire(protocol, &payload, None, 0, false), &[1, 3, 7]);
    }
    if text.contains("url-matrix") {
        for &(scheme, userinfo, host) in URLS {
            assert!(!text.contains(userinfo), "{text}");
            assert!(text.contains(&format!("{scheme}{{{{TOKEN_")), "{text}");
            assert!(text.contains(&format!("@{host}")), "{text}");
        }
        assert!(text.contains(SAFE_URLS), "{text}");
        let start = text.find("postgresql://{{TOKEN_").unwrap();
        let end = text[start..].find('@').unwrap() + start;
        let restored = &text[start..end];
        let (_, _, host) = URLS[3];
        let payload = format!("{restored}@{host}");
        // Every character of the returned placeholder is in a separate event.
        return sse(wire(protocol, &payload, None, 0, false), &[1, 2, 13]);
    }
    let split = (0..4)
        .find(|i| text.contains(&format!("split-{i}")))
        .unwrap_or(3);
    let truncated = text.contains("test-truncate");
    let (mut text, _) = if truncated {
        (format!("plain tail {URL_CANARY} ending"), String::new())
    } else {
        canaries()
    };
    if truncated {
        text.push_str(" ordinary\n-----BEGIN PRIVATE KEY-----\n");
        text.push_str(TRUNCATED_PEM_LINE);
        text.push_str("\nRUN11PARTIALkeyMATERIAL0");
    }
    let tool = (!truncated).then_some(TOOL);
    let pattern: &[usize] = match split {
        0 => &[1, 17, 91],
        1 => &[2, 21, 43],
        2 => &[3, 5, 37],
        _ => &[4096],
    };
    sse(wire(protocol, &text, tool, split, truncated), pattern)
}

fn sse(payload: String, pattern: &[usize]) -> Response {
    let bytes = Bytes::from(payload);
    let mut offset = 0;
    let chunks: Vec<_> = pattern
        .iter()
        .cycle()
        .map_while(|step| {
            if offset == bytes.len() {
                return None;
            }
            let end = (offset + step).min(bytes.len());
            let next = bytes.slice(offset..end);
            offset = end;
            Some(Ok::<_, std::io::Error>(next))
        })
        .collect();
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(stream::iter(chunks)),
    )
        .into_response()
}

struct Gateway {
    home: tempfile::TempDir,
    addr: SocketAddr,
    child: Child,
    stderr: tokio::task::JoinHandle<String>,
}

impl Gateway {
    async fn start(upstream: SocketAddr) -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("MAGPIE_RUST_") {
                cmd.env_remove(key);
            }
        }
        let mut child = cmd
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
            .env("MAGPIE_RUST_PRIVACY_LITERALS", LITERAL)
            .arg("--home")
            .arg(home.path())
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--upstream",
                &format!("http://{upstream}"),
                "--privacy",
                "--persist-sessions",
                "--duplicate-window-ms",
                "0",
                "--openai-api-key",
                "fake",
                "--anthropic-api-key",
                "fake",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().parse().unwrap();
                }
            }
            panic!("gateway did not start: {:?}", child.try_wait());
        })
        .await
        .unwrap();
        let stderr = tokio::spawn(async move {
            let mut out = String::new();
            while let Ok(Some(line)) = lines.next_line().await {
                out.push_str(&line);
            }
            out
        });
        Self {
            home,
            addr,
            child,
            stderr,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn config_dir(&self) -> PathBuf {
        self.home.path().join(".config/magpie-rust")
    }
}

async fn setup() -> (Gateway, reqwest::Client, Arc<MockState>) {
    let state = Arc::new(MockState::default());
    let router = Router::new()
        .route("/v1/chat/completions", post(mock))
        .route("/v1/messages", post(mock))
        .route("/v1/responses", post(mock))
        .with_state(Arc::clone(&state));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let gateway = Gateway::start(addr).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    (gateway, client, state)
}

fn request(path: &str, prompt: &str) -> Value {
    let messages = json!([{"role":"user","content":prompt}]);
    match path {
        "/v1/chat/completions" => json!({"model":"gpt-4o","stream":true,"messages":messages}),
        "/v1/messages" => {
            json!({"model":"claude-sonnet-4-20250514","stream":true,"max_tokens":64,"messages":messages})
        }
        "/v1/responses" => json!({"model":"gpt-4o","stream":true,"input":prompt}),
        "/bridge/v1/chat/completions" => {
            json!({"model":"claude-sonnet-4-20250514","stream":true,"stream_options":{"include_usage":true},"messages":messages})
        }
        "/bridge/v1/messages" => {
            json!({"model":"gpt-4o","stream":true,"max_tokens":64,"messages":messages})
        }
        "/bridge/v1/responses" => {
            json!({"model":"claude-sonnet-4-20250514","stream":true,"input":prompt})
        }
        _ => unreachable!(),
    }
}

async fn post_stream(client: &reqwest::Client, url: &str, body: Value) -> reqwest::Response {
    let resp = client.post(url).json(&body).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    resp
}

fn read_events(raw: &str) -> impl Iterator<Item = Value> {
    raw.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter(|data| *data != "[DONE]")
        .map(|data| serde_json::from_str(data).unwrap())
}

fn deltas(raw: &str) -> (String, String) {
    let mut text = String::new();
    let mut args = String::new();
    let mut sequence = None;
    for frame in read_events(raw) {
        if let Some(next) = frame["sequence_number"].as_u64() {
            assert!(
                sequence.is_none_or(|last| next > last),
                "bad sequence number: {frame}"
            );
            sequence = Some(next);
        }
        let contents = match frame["type"].as_str() {
            Some("response.output_text.delta") => (&frame["delta"], &Value::Null),
            Some("response.function_call_arguments.delta") => (&Value::Null, &frame["delta"]),
            Some("content_block_delta") => {
                (&frame["delta"]["text"], &frame["delta"]["partial_json"])
            }
            _ => (
                &frame["choices"][0]["delta"]["content"],
                &frame["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"],
            ),
        };
        text.push_str(contents.0.as_str().unwrap_or_default());
        args.push_str(contents.1.as_str().unwrap_or_default());
    }
    (text, args)
}

#[tokio::test]
async fn credential_urls_preserve_structure_and_round_trip() {
    let (gateway, client, hits) = setup().await;
    let matrix = URLS
        .iter()
        .map(|(scheme, userinfo, host)| format!("{scheme}{userinfo}@{host}"))
        .collect::<Vec<_>>()
        .join(" ");
    let path = "/v1/chat/completions";
    let response = post_stream(
        &client,
        &gateway.url(path),
        request(path, &format!("url-matrix {matrix} {SAFE_URLS}")),
    )
    .await
    .text()
    .await
    .unwrap();
    let (scheme, userinfo, host) = URLS[3];
    assert_eq!(deltas(&response).0, format!("{scheme}{userinfo}@{host}"));
    assert_eq!(hits.hits.load(Ordering::Relaxed), 1);
}

const TRUNCATED_PEM_LINE: &str = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCrun26Fixture/";
const PEM_DISCUSSION: &str = "-----BEGIN PRIVATE KEY----- is only the header, keep this";

#[tokio::test]
async fn pem_boundaries_survive_upstream_redaction_and_streamed_echo() {
    let (gateway, client, hits) = setup().await;
    let open = format!("-----BEGIN PRIVATE KEY-----\n{TRUNCATED_PEM_LINE}");
    let closed = format!("{open}\n-----END PRIVATE KEY-----");
    let mut cases = vec![("prose", format!("{open}\nThanks\n{closed}"))];
    for sep in ["\n", "\r\n", "\\n", "\\r\\n", "\\\\n", "\\\\r\\\\n"] {
        for path in [r"C:\dummy", r"C:\a\b\n_dir", r"C:\report", r"C:\dummy\"] {
            cases.push(("path", format!(
                "-----BEGIN PGP PRIVATE KEY BLOCK-----{sep}Comment: {path}{sep}{sep}{TRUNCATED_PEM_LINE}\nThanks"
            )));
        }
    }
    for (label, headers) in [
        ("PRIVATE KEY", ""),
        ("EC PRIVATE KEY", ""),
        ("PGP PRIVATE KEY BLOCK", "\n"),
        (
            "PGP PRIVATE KEY BLOCK",
            "Comment: C:\\a\\b\\n_dir\nComment: C:\\report\nComment: C:\\dummy\\\n\n",
        ),
    ] {
        for sep in ["\r", "\n", "\r\n"] {
            let open = format!("-----BEGIN {label}-----\n{headers}{TRUNCATED_PEM_LINE}")
                .replace('\n', sep);
            cases.push(("path", format!("{open}\nThanks")));
            let footer = format!("-----END {label}-----");
            let closed = format!("{open}{sep}{footer}");
            for (case, second) in [
                ("plain", "plain"),
                ("fields", closed.as_str()),
                ("footer", footer.as_str()),
            ] {
                let mut input = json!({"first":open,"role":"user","second":second}).to_string();
                for _ in 0..4 {
                    cases.push((case, input.clone()));
                    input = serde_json::to_string(&input).unwrap();
                }
            }
        }
    }
    for path in ["/v1/chat/completions", "/v1/messages"] {
        for (case, input) in &cases {
            let prompt = format!("pem-boundary-{case}\n{input}");
            let raw = post_stream(&client, &gateway.url(path), request(path, &prompt))
                .await
                .text()
                .await
                .unwrap();
            assert_eq!(deltas(&raw).0, *input, "{path} {case}");
        }
    }
    assert_eq!(hits.hits.load(Ordering::Relaxed), 2 * cases.len());
}

#[tokio::test]
async fn truncated_private_key_is_hidden_upstream_and_restored_downstream() {
    let (gateway, client, hits) = setup().await;
    let lines = [TRUNCATED_PEM_LINE; 3].join("\n");
    let cases = [
        (format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{lines}"), ""),
        (
            format!("-----BEGIN EC PRIVATE KEY-----\n{TRUNCATED_PEM_LINE}"),
            " ",
        ),
        (
            format!("-----BEGIN EC PRIVATE KEY-----\n{lines}"),
            "\nThanks",
        ),
        (
            format!("-----BEGIN RSA PRIVATE KEY-----\n{lines}"),
            "...\nOK\n",
        ),
        (
            format!("-----BEGIN PGP PRIVATE KEY BLOCK-----\nVersion: run26\n\n{lines}\n=Ab3x"),
            "\nThanks",
        ),
        (
            format!(
                "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\n{lines}\n-----END PGP PRIVATE KEY BLOCK-----"
            ),
            " done",
        ),
    ];
    for path in ["/v1/chat/completions", "/v1/messages"] {
        for (key, tail) in &cases {
            let prompt = format!("truncated-pem {PEM_DISCUSSION}\n{key}{tail}");
            let raw = post_stream(&client, &gateway.url(path), request(path, &prompt))
                .await
                .text()
                .await
                .unwrap();
            assert_eq!(
                deltas(&raw).0,
                format!("echo {key}{tail}"),
                "{path} {tail:?}"
            );
        }
    }
    assert_eq!(hits.hits.load(Ordering::Relaxed), 2 * cases.len());
}

const PATHS: &[&str] = &[
    "/v1/chat/completions",
    "/v1/messages",
    "/v1/responses",
    "/bridge/v1/chat/completions",
    "/bridge/v1/messages",
    "/bridge/v1/responses",
];

fn assert_private(raw: &str) {
    for &(secret, _) in SPECS {
        assert!(!raw.contains(secret), "canary in an SSE frame");
    }
    assert!(!raw.contains("upstream%40canary"));
    assert!(!raw.contains(URL_USERINFO));
    assert!(!raw.contains("args\\u0040canary"));
    assert!(!raw.contains("run11Args123456789012345"));
    assert!(!raw.contains("RUN11PARTIALkeyMATERIAL0"));
    assert!(!raw.contains(TRUNCATED_PEM_LINE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_sse_routes_redact_fragmented_text_arguments_and_terminal_snapshots() {
    let (gateway, client, _) = setup().await;
    let (_, expected) = canaries();
    for &path in PATHS {
        for mode in 0..=2 {
            let resp = post_stream(
                &client,
                &gateway.url(path),
                request(path, &format!("split-{mode}")),
            )
            .await
            .text()
            .await
            .unwrap();
            assert_private(&resp);
            let (text, args) = deltas(&resp);
            assert_eq!(text, expected, "{path}, split {mode}");
            let actual: Value = serde_json::from_str(&args).unwrap();
            assert_eq!(
                actual,
                json!({
                    "url":"https://{{TOKEN_REDACTED}}@db.test/p",
                    "key":"{{API_KEY_REDACTED}}",
                    "note":"🧪 quote: \" backslash: \\"
                }),
                "{path}, split {mode}"
            );
        }
    }
}

#[tokio::test]
async fn truncation_flushes_safe_tail_and_keeps_stream_error() {
    let (gateway, client, _) = setup().await;
    for &path in PATHS {
        let mut body = post_stream(
            &client,
            &gateway.url(path),
            request(path, "split-0 test-truncate"),
        )
        .await
        .bytes_stream();
        let mut raw = Vec::new();
        let mut error = false;
        while let Some(chunk) = body.next().await {
            match chunk {
                Ok(chunk) => raw.extend(chunk),
                Err(_) => error = true,
            }
        }
        assert!(error, "{path}");
        let raw = std::str::from_utf8(&raw).unwrap();
        assert_private(raw);
        assert_eq!(
            deltas(raw).0,
            format!("plain tail {URL_SAFE} ending ordinary\n{{{{PRIVATE_KEY_REDACTED}}}}"),
            "{path}"
        );
    }
}

#[tokio::test]
async fn safe_prefix_and_url_path_arrive_before_the_upstream_releases_the_next_event() {
    let (gateway, client, state) = setup().await;
    let path = "/v1/chat/completions";
    let received = timeout(Duration::from_secs(3), async {
        let mut response =
            post_stream(&client, &gateway.url(path), request(path, "test-prefix")).await;
        let mut raw = Vec::new();
        while !raw.ends_with(b"\n\n") {
            raw.extend(
                response
                    .chunk()
                    .await
                    .unwrap()
                    .expect("expected text delta"),
            );
        }
        (String::from_utf8(raw).unwrap(), response)
    })
    .await
    .expect("ordinary prefix was held back");
    assert_eq!(
        deltas(&received.0).0,
        "Ready now https://example.com/slow/path/"
    );
    state.release.notify_one();
    assert!(received.1.text().await.unwrap().contains("[DONE]"));
}

#[tokio::test]
async fn oversized_undecided_credential_fails_closed() {
    let (gateway, client, _) = setup().await;
    let path = "/v1/chat/completions";
    let mut body = post_stream(
        &client,
        &gateway.url(path),
        request(path, "test-window-limit"),
    )
    .await
    .bytes_stream();
    let mut raw = Vec::new();
    let mut error = false;
    while let Some(chunk) = body.next().await {
        match chunk {
            Ok(chunk) => raw.extend(chunk),
            Err(_) => error = true,
        }
    }
    let raw = std::str::from_utf8(&raw).unwrap();
    assert!(error);
    assert!(!raw.contains("sk-proj-1"));
    assert!(!raw.contains("xxxxxxxx"));
    assert_eq!(deltas(raw).0, "safe prefix! ");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixty_four_private_streams_and_exact_usage_ledger() {
    let (mut gateway, client, hits) = setup().await;
    let gate = Arc::new(tokio::sync::Barrier::new(64));
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..64 {
        // Direct routes isolate the protocol accounting from bridge usage conventions.
        let path = PATHS[i % 3];
        let url = gateway.url(path);
        let client = client.clone();
        let gate = Arc::clone(&gate);
        tasks.spawn(async move {
            gate.wait().await;
            let response = post_stream(
                &client,
                &url,
                request(
                    path,
                    &format!("split-{} stress {i}", if i < 6 { 0 } else { 2 }),
                ),
            )
            .await
            .text()
            .await
            .unwrap();
            assert_private(&response);
            assert_eq!(deltas(&response).0, canaries().1);
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert_eq!(hits.hits.load(Ordering::Relaxed), 64);

    let status: Value = timeout(Duration::from_secs(5), async {
        loop {
            let status = client
                .get(gateway.url("/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_private(&status);
            let json: Value = serde_json::from_str(&status).unwrap();
            if json["usage_ledger"]["totals"]["requests"] == 64 {
                break json;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let ledger = &status["usage_ledger"];
    let totals = &ledger["totals"];
    assert_eq!(totals["success"], 64);
    assert_eq!(totals["errors"], 0);
    assert_eq!(totals["input_tokens"], 64 * 19);
    assert_eq!(totals["output_tokens"], 64 * 7);
    assert_eq!(ledger["disk_synced"], true);
    assert_eq!(ledger["dropped_events"], 0);

    let dir = gateway.config_dir();
    let usage = fs::read_to_string(dir.join("usage.jsonl")).unwrap();
    assert_private(&usage);
    assert_eq!(usage.lines().count(), 64);
    assert_private(&fs::read_to_string(dir.join("responses-sessions.json")).unwrap());
    gateway.child.kill().await.unwrap();
    assert_private(&gateway.stderr.await.unwrap());
}
