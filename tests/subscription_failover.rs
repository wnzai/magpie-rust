//! Subscription-first, API-key-fallback failover matrix.
//!
//! A failover group puts an OAuth subscription member (Codex, Claude or
//! Gemini) in front of an API-key member. When the subscription member fails
//! before any response byte reaches the client, and the failure belongs to
//! the account, its credentials or its quota (or the upstream could not be
//! reached at all), the gateway must move to the next member and cool the
//! failed member down. A client's own malformed request (400) must not move.
//!
//! Every case runs against loopback mock upstreams in a temporary home.

use std::{
    collections::HashMap,
    fs,
    net::SocketAddr,
    path::Path,
    process::{Command as StdCommand, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::timeout,
};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_ok(home: &Path, args: &[&str]) {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd.arg("--home").arg(home).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "magpie-rust {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Gateway {
    address: SocketAddr,
    stderr: Arc<Mutex<Vec<String>>>,
    _drain: tokio::task::JoinHandle<()>,
    _child: Child,
}

impl Gateway {
    async fn start(home: &Path, extra: &[&str]) -> Self {
        let mut cmd = Command::new(magpie_bin());
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd
            .arg("--home")
            .arg(home)
            .arg("serve")
            .args(["--listen", "127.0.0.1:0", "--duplicate-window-ms", "0"])
            .args(extra)
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let first = timeout(Duration::from_secs(10), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&first).unwrap_or_else(|e| panic!("{e}: {first}"));
        assert_eq!(ready["event"], "listening");
        let stderr = Arc::new(Mutex::new(vec![first]));
        let sink = Arc::clone(&stderr);
        let drain = tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                sink.lock().unwrap().push(line);
            }
        });
        Self {
            address: ready["address"].as_str().unwrap().parse().unwrap(),
            stderr,
            _drain: drain,
            _child: child,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn stderr_text(&self) -> String {
        self.stderr.lock().unwrap().join("\n")
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap()
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn b64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let chars = chunk.len() + 1;
        for i in 0..chars {
            out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

fn codex_jwt(exp: u64) -> String {
    let payload = json!({
        "exp": exp,
        "https://api.openai.com/auth": {"chatgpt_account_id": "acct-matrix", "chatgpt_plan_type": "plus"}
    });
    format!(
        "{}.{}.sig",
        b64url(br#"{"alg":"RS256","typ":"JWT"}"#),
        b64url(payload.to_string().as_bytes())
    )
}

/// What the mock subscription upstream does with the next request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Ok,
    Unauthorized,
    Forbidden,
    Deactivated,
    UsageLimit,
    Budget422,
    Bad422,
    Budget422Stream,
    Bad422Stream,
    ServerError,
    BadGateway,
    Overloaded,
    Overloaded529,
    SlowHeaders,
    NotFound,
    BadRequest,
    TooLarge,
    WrappedError,
    WrappedBody(&'static str, bool),
    ToolCut,
    Param422,
    Param422Stream,
    PolicyRefusal403,
    WrappedRefusal502,
    AccountDisabled403,
    Context400,
    Context409,
    ChineseRate429,
    ChineseBudget422,
    /// A verbatim upstream error: status, media type and body bytes.
    Raw(u16, &'static str, &'static str),
    /// A verbatim upstream error sent with an optional Retry-After and, when
    /// `chunk_ms` is set, as two HTTP/1.1 chunks (first 8 bytes, then the
    /// rest after `chunk_ms`) with no Content-Length.
    Sent(&'static R4Row),
}

impl Fault {
    fn label(self) -> &'static str {
        match self {
            Fault::Raw(..) => "raw",
            Fault::Sent(..) => "sent",
            Fault::Ok => "ok",
            Fault::Unauthorized => "401",
            Fault::Forbidden => "403",
            Fault::Deactivated => "deactivated",
            Fault::UsageLimit => "usage_limit",
            Fault::Budget422 => "budget_422",
            Fault::Bad422 => "bad_422",
            Fault::Budget422Stream => "budget_422_stream",
            Fault::Bad422Stream => "bad_422_stream",
            Fault::ServerError => "500",
            Fault::BadGateway => "502",
            Fault::Overloaded => "503",
            Fault::Overloaded529 => "529",
            Fault::SlowHeaders => "slow_headers",
            Fault::NotFound => "404",
            Fault::BadRequest => "400",
            Fault::TooLarge => "413",
            Fault::ToolCut => "tool_cut",
            Fault::Param422 => "param_422",
            Fault::Param422Stream => "param_422_stream",
            Fault::WrappedError | Fault::WrappedBody(..) => "wrapped_error",
            Fault::PolicyRefusal403 => "policy_403",
            Fault::WrappedRefusal502 => "wrapped_refusal_502",
            Fault::AccountDisabled403 => "account_disabled_403",
            Fault::Context400 => "context_400",
            Fault::Context409 => "context_409",
            Fault::ChineseRate429 => "chinese_429",
            Fault::ChineseBudget422 => "chinese_422",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Codex,
    Claude,
    Gemini,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Codex => "codex-oauth",
            Kind::Claude => "claude-oauth",
            Kind::Gemini => "gemini-oauth",
        }
    }
}

/// Error body each subscription vendor sends for a fault, in its own shape.
fn fault_response(kind: Kind, fault: Fault) -> Response {
    let (status, body) = match (fault, kind) {
        (Fault::Unauthorized, Kind::Codex) => (
            401,
            json!({"error": {"message": "Your authentication token has been invalidated. Please try signing in again.", "type": "invalid_request_error", "code": "token_invalidated"}}),
        ),
        (Fault::Unauthorized, Kind::Claude) => (
            401,
            json!({"type": "error", "error": {"type": "authentication_error", "message": "OAuth token has expired. Please obtain a new token or refresh your existing token."}}),
        ),
        (Fault::Unauthorized, Kind::Gemini) => (
            401,
            json!({"error": {"code": 401, "message": "Request had invalid authentication credentials.", "status": "UNAUTHENTICATED"}}),
        ),
        (Fault::Forbidden, Kind::Claude) => (
            403,
            json!({"type": "error", "error": {"type": "permission_error", "message": "OAuth authentication is currently not allowed for this organization."}}),
        ),
        (Fault::Forbidden, _) => (
            403,
            json!({"error": {"code": 403, "message": "The caller does not have permission", "status": "PERMISSION_DENIED"}}),
        ),
        (Fault::Deactivated, Kind::Codex) => {
            (402, json!({"detail": {"code": "deactivated_workspace"}}))
        }
        (Fault::Deactivated, Kind::Claude) => (
            400,
            json!({"type": "error", "error": {"type": "invalid_request_error", "message": "This organization has been disabled."}}),
        ),
        (Fault::Deactivated, Kind::Gemini) => (
            403,
            json!({"error": {"code": 403, "message": "This service has been disabled in this account for violation of Terms of Service. Please submit an appeal to continue using this product.", "status": "PERMISSION_DENIED"}}),
        ),
        (Fault::UsageLimit, Kind::Codex) => (
            429,
            json!({"error": {"type": "usage_limit_reached", "message": "The usage limit has been reached", "plan_type": "plus", "resets_in_seconds": 3600}}),
        ),
        (Fault::UsageLimit, Kind::Claude) => (
            429,
            json!({"type": "error", "error": {"type": "rate_limit_error", "message": "This request would exceed your account's rate limit. Please try again later."}}),
        ),
        (Fault::UsageLimit, Kind::Gemini) => (
            429,
            json!({"error": {"code": 429, "message": "You have exhausted your capacity on this model. Your quota will reset after 1h.", "status": "RESOURCE_EXHAUSTED"}}),
        ),
        (Fault::Budget422, _) => (
            422,
            json!({"error": {"code": "budget_exceeded", "message": "Budget has been exceeded"}}),
        ),
        (Fault::Bad422, _) => (
            422,
            json!({"error": {"code": "context_length_exceeded", "message": "context budget exceeded"}}),
        ),
        (Fault::PolicyRefusal403, _) => (
            403,
            json!({"error": {"code": "content_policy_rejected", "message": "Your request was flagged by our usage policy check."}}),
        ),
        (Fault::WrappedRefusal502, _) => (
            502,
            json!({"error": {"type": "upstream_error", "message": "upstream said: {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"API Error: Claude's safeguards flagged this message (https://www.anthropic.com/legal/aup)\"}}"}}),
        ),
        (Fault::AccountDisabled403, _) => (
            403,
            json!({"error": {"code": "account_disabled", "message": "This account has been disabled."}}),
        ),
        (Fault::Context400, _) => (
            400,
            json!({"error": {"code": "context_length_exceeded", "message": "context budget exceeded"}}),
        ),
        (Fault::Context409, _) => (
            409,
            json!({"error": {"code": "context_length_exceeded", "message": "context budget exceeded"}}),
        ),
        (Fault::ChineseRate429, _) => (
            429,
            json!({"error": {"type": "rate_limit_error", "message": "rate for 模型-mini"}}),
        ),
        (Fault::ChineseBudget422, _) => (
            422,
            json!({"error": {"code": "budget_exceeded", "message": "budget exceeded for 模型-mini"}}),
        ),
        (Fault::ServerError, _) => (500, json!({"error": {"message": "internal error"}})),
        (Fault::BadGateway, _) => (502, json!({"error": {"message": "bad gateway"}})),
        (Fault::Overloaded, _) => (
            503,
            json!({"error": {"message": "The server is overloaded", "code": "server_is_overloaded"}}),
        ),
        (Fault::NotFound, _) => (404, json!({"detail": "Not Found"})),
        (Fault::Overloaded529, _) => (529, json!({"error": {"type": "overloaded_error"}})),
        (Fault::TooLarge, _) => (413, json!({"error": {"type": "request_too_large"}})),
        (Fault::BadRequest, _) => (
            400,
            json!({"error": {"message": "Unsupported parameter: 'frobnicate'.", "type": "invalid_request_error", "param": "frobnicate", "code": "unsupported_parameter"}}),
        ),
        (
            Fault::Ok
            | Fault::Param422
            | Fault::Param422Stream
            | Fault::ToolCut
            | Fault::WrappedError
            | Fault::WrappedBody(..)
            | Fault::SlowHeaders
            | Fault::Budget422Stream
            | Fault::Bad422Stream
            | Fault::Raw(..)
            | Fault::Sent(..),
            _,
        ) => {
            unreachable!()
        }
    };
    (
        StatusCode::from_u16(status).unwrap(),
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

fn responses_json(text: &str, model: &str) -> Value {
    json!({
        "id": "resp_m", "object": "response", "status": "completed", "model": model,
        "output": [{"type": "message", "id": "msg_m", "role": "assistant", "status": "completed",
                    "content": [{"type": "output_text", "text": text, "annotations": []}]}],
        "usage": {"input_tokens": 3, "output_tokens": 1, "total_tokens": 4}
    })
}

fn responses_sse(text: &str, model: &str) -> String {
    let done = responses_json(text, model);
    let mut s = String::new();
    s.push_str(&format!(
        "event: response.created\ndata: {}\n\n",
        json!({"type": "response.created", "response": {"id": "resp_m", "object": "response", "status": "in_progress", "model": model, "output": []}})
    ));
    s.push_str(&format!(
        "event: response.output_item.added\ndata: {}\n\n",
        json!({"type": "response.output_item.added", "output_index": 0, "item": {"type": "message", "id": "msg_m", "role": "assistant", "status": "in_progress", "content": []}})
    ));
    s.push_str(&format!(
        "event: response.content_part.added\ndata: {}\n\n",
        json!({"type": "response.content_part.added", "output_index": 0, "item_id": "msg_m", "content_index": 0, "part": {"type": "output_text", "text": "", "annotations": []}})
    ));
    s.push_str(&format!(
        "event: response.output_text.delta\ndata: {}\n\n",
        json!({"type": "response.output_text.delta", "output_index": 0, "item_id": "msg_m", "content_index": 0, "delta": text})
    ));
    s.push_str(&format!(
        "event: response.output_text.done\ndata: {}\n\n",
        json!({"type": "response.output_text.done", "output_index": 0, "item_id": "msg_m", "content_index": 0, "text": text})
    ));
    s.push_str(&format!(
        "event: response.content_part.done\ndata: {}\n\n",
        json!({"type": "response.content_part.done", "output_index": 0, "item_id": "msg_m", "content_index": 0, "part": {"type": "output_text", "text": text, "annotations": []}})
    ));
    s.push_str(&format!(
        "event: response.output_item.done\ndata: {}\n\n",
        json!({"type": "response.output_item.done", "output_index": 0, "item": done["output"][0]})
    ));
    s.push_str(&format!(
        "event: response.completed\ndata: {}\n\n",
        json!({"type": "response.completed", "response": done})
    ));
    s
}

fn chat_json(text: &str, model: &str) -> Value {
    json!({
        "id": "chatcmpl_m", "object": "chat.completion", "created": 1, "model": model,
        "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4}
    })
}

fn chat_sse(text: &str, model: &str) -> String {
    let c1 = json!({"id": "chatcmpl_m", "object": "chat.completion.chunk", "created": 1, "model": model,
        "choices": [{"index": 0, "delta": {"role": "assistant", "content": text}, "finish_reason": null}]});
    let c2 = json!({"id": "chatcmpl_m", "object": "chat.completion.chunk", "created": 1, "model": model,
        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4}});
    format!("data: {c1}\n\ndata: {c2}\n\ndata: [DONE]\n\n")
}

fn messages_json(text: &str, model: &str) -> Value {
    json!({
        "id": "msg_m", "type": "message", "role": "assistant", "model": model,
        "content": [{"type": "text", "text": text}], "stop_reason": "end_turn", "stop_sequence": null,
        "usage": {"input_tokens": 3, "output_tokens": 1}
    })
}

fn messages_sse(text: &str, model: &str) -> String {
    let events = [
        (
            "message_start",
            json!({"type": "message_start", "message": {"id": "msg_m", "type": "message", "role": "assistant", "model": model, "content": [], "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 3, "output_tokens": 0}}}),
        ),
        (
            "content_block_start",
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
        ),
        (
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}),
        ),
        (
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 0}),
        ),
        (
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"output_tokens": 1}}),
        ),
        ("message_stop", json!({"type": "message_stop"})),
    ];
    events
        .iter()
        .map(|(e, d)| format!("event: {e}\ndata: {d}\n\n"))
        .collect()
}

/// Answers a successful request in the shape of the upstream path it was sent to.
fn success(path: &str, body: &Value, text: &str, force_sse: bool) -> Response {
    let model = body["model"].as_str().unwrap_or("m").to_owned();
    let stream = force_sse || body["stream"].as_bool().unwrap_or(false);
    let sse =
        |s: String| ([(header::CONTENT_TYPE, "text/event-stream")], Body::from(s)).into_response();
    if path.ends_with("/responses") {
        if stream {
            sse(responses_sse(text, &model))
        } else {
            Json(responses_json(text, &model)).into_response()
        }
    } else if path.ends_with("/chat/completions") {
        if stream {
            sse(chat_sse(text, &model))
        } else {
            Json(chat_json(text, &model)).into_response()
        }
    } else if path.ends_with("/messages") {
        if stream {
            sse(messages_sse(text, &model))
        } else {
            Json(messages_json(text, &model)).into_response()
        }
    } else {
        (StatusCode::NOT_FOUND, "no such path").into_response()
    }
}

#[derive(Clone)]
struct MockUpstream {
    addr: SocketAddr,
    fault: Arc<Mutex<Fault>>,
    hits: Arc<AtomicUsize>,
}

async fn spawn_subscription(kind: Kind) -> MockUpstream {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let fault = Arc::new(Mutex::new(Fault::Ok));
    let hits = Arc::new(AtomicUsize::new(0));
    let (f, h) = (Arc::clone(&fault), Arc::clone(&hits));
    let app = Router::new().fallback(move |req: Request| {
        let (f, h) = (Arc::clone(&f), Arc::clone(&h));
        async move {
            h.fetch_add(1, Ordering::SeqCst);
            let path = req.uri().path().to_owned();
            let raw = axum::body::to_bytes(req.into_body(), 1 << 22)
                .await
                .unwrap_or_default();
            let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            let fault = *f.lock().unwrap();
            match fault {
                Fault::Ok => success(&path, &body, "sub-ok", kind == Kind::Codex),
                Fault::Param422 | Fault::Param422Stream => {
                    let (media, data) = if matches!(fault, Fault::Param422Stream) {
                        ("text/event-stream", format!("event: error\ndata: {PARAM_ERROR}\n\n"))
                    } else {
                        ("application/json", PARAM_ERROR.to_owned())
                    };
                    (StatusCode::UNPROCESSABLE_ENTITY, [(header::CONTENT_TYPE, media)], Body::from(data)).into_response()
                }
                Fault::ToolCut => {
                    let fragment = if path.ends_with("/messages") {
                        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tool_a\",\"name\":\"lookup\",\"input\":{}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\"}}\n\n"
                    } else {
                        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_a\",\"call_id\":\"call_a\",\"name\":\"lookup\",\"arguments\":\"\"}}\n\nevent: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_a\",\"output_index\":0,\"delta\":\"{\"}\n\n"
                    };
                    (StatusCode::OK, [(header::CONTENT_TYPE, "text/event-stream")], Body::from(fragment)).into_response()
                }
                Fault::WrappedBody(error, stream) => {
                    let media = if stream { "text/event-stream" } else { "application/json" };
                    ([(header::CONTENT_TYPE, media)], wrapped_body(&path, error, stream)).into_response()
                }
                Fault::WrappedError => {
                    let usage = if path.ends_with("/chat/completions") {
                        json!({"prompt_tokens":7,"completion_tokens":3,"total_tokens":10})
                    } else {
                        json!({"input_tokens":7,"output_tokens":3})
                    };
                    let error = json!({"type":"error","error":{"type":"overloaded_error","message":"busy","code":"mock200"},"usage":usage});
                    if body["stream"] == true {
                        let frames = async_stream::stream! {
                            yield Ok::<_, std::io::Error>("event: error\r\ndata: ".to_owned());
                            tokio::time::sleep(Duration::from_millis(10)).await;
                            yield Ok(format!("{error}\r\n\r\n"));
                            std::future::pending::<()>().await;
                        };
                        ([(header::CONTENT_TYPE,"text/event-stream")],Body::from_stream(frames)).into_response()
                    } else {
                        Json(error).into_response()
                    }
                }
                Fault::Budget422Stream => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from("data: {\"error\":{\"message\":\"Budget has been exceeded for sub-model\"}}\n\n"),
                )
                    .into_response(),
                Fault::Bad422Stream => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from(BAD_FRAME),
                )
                    .into_response(),
                Fault::SlowHeaders => {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    success(&path, &body, "sub-late", kind == Kind::Codex)
                }
                Fault::Sent(row) => row.response(),
                Fault::Raw(status, media, data) => (
                    StatusCode::from_u16(status).unwrap(),
                    [(header::CONTENT_TYPE, media)],
                    Body::from(data),
                )
                    .into_response(),
                other => fault_response(kind, other),
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    MockUpstream { addr, fault, hits }
}

async fn spawn_backup() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    let app = Router::new().fallback(move |req: Request| {
        let h = Arc::clone(&h);
        async move {
            h.fetch_add(1, Ordering::SeqCst);
            let path = req.uri().path().to_owned();
            let raw: Bytes = axum::body::to_bytes(req.into_body(), 1 << 22)
                .await
                .unwrap_or_default();
            let body: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            success(&path, &body, "backup-ok", false)
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, hits)
}

/// Token endpoint that refuses every refresh as a revoked grant.
async fn spawn_refusing_token_server() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = Arc::clone(&hits);
    let app = Router::new().fallback(move || {
        let h = Arc::clone(&h);
        async move {
            h.fetch_add(1, Ordering::SeqCst);
            (
                StatusCode::BAD_REQUEST,
                Json(
                    json!({"error": "invalid_grant", "error_description": "refresh token revoked"}),
                ),
            )
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, hits)
}

/// A port with nothing listening on it.
async fn dead_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    port
}

const SUB_MODEL: &str = "sub-model";

fn import_oauth(home: &Path, kind: Kind, name: &str, base_url: &str, token_url: &str, exp: u64) {
    let file = home.join(format!("{name}.json"));
    let (source, creds) = match kind {
        Kind::Codex => (
            "codex",
            json!({"tokens": {"access_token": codex_jwt(exp), "refresh_token": "rt-codex", "account_id": "acct-matrix"}}),
        ),
        Kind::Claude => (
            "claude",
            json!({"claudeAiOauth": {"accessToken": "sk-ant-oat-matrix", "refreshToken": "rt-claude", "expiresAt": exp * 1000, "subscriptionType": "max"}}),
        ),
        Kind::Gemini => (
            "gemini",
            json!({"access_token": "ya29.matrix", "refresh_token": "1//rt-gemini", "client_id": "cid", "client_secret": "GOCSPX-x", "expiry_date": exp * 1000}),
        ),
    };
    fs::write(&file, creds.to_string()).unwrap();
    run_ok(
        home,
        &[
            "auth",
            "import",
            source,
            "--name",
            name,
            "--from",
            file.to_str().unwrap(),
            "--base-url",
            base_url,
            "--token-url",
            token_url,
        ],
    );
    // Make the subscription member serve the test model.
    let cfg_path = home.join(".config/magpie-rust/magpie.json");
    let mut cfg: Value = serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    cfg["providers"][name]["models"] = json!([SUB_MODEL]);
    fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
}

fn base_url_for(kind: Kind, addr: SocketAddr) -> String {
    match kind {
        Kind::Codex => format!("http://{addr}/backend-api/codex"),
        Kind::Claude => format!("http://{addr}"),
        Kind::Gemini => format!("http://{addr}/v1beta/openai"),
    }
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Chat,
    Responses,
    Messages,
}

impl Route {
    fn path(self) -> &'static str {
        match self {
            Route::Chat => "/v1/chat/completions",
            Route::Responses => "/v1/responses",
            Route::Messages => "/v1/messages",
        }
    }

    fn body(self, model: &str, stream: bool) -> Value {
        match self {
            Route::Chat => json!({"model": model, "stream": stream,
                "messages": [{"role": "user", "content": "ping"}]}),
            Route::Responses => json!({"model": model, "stream": stream, "input": "ping"}),
            Route::Messages => json!({"model": model, "stream": stream, "max_tokens": 16,
                "messages": [{"role": "user", "content": "ping"}]}),
        }
    }
}

struct Outcome {
    status: u16,
    provider: String,
    reason: String,
    skipped: String,
    body: String,
}

async fn send(gw: &Gateway, route: Route, model: &str, stream: bool) -> Outcome {
    send_body(gw, route, route.body(model, stream)).await
}

async fn send_body(gw: &Gateway, route: Route, body: Value) -> Outcome {
    let mut req = client()
        .post(gw.url(route.path()))
        .header("content-type", "application/json");
    if matches!(route, Route::Messages) {
        req = req.header("anthropic-version", "2023-06-01");
    }
    let r = req.body(body.to_string()).send().await.unwrap();
    let h = |n: &str| {
        r.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned()
    };
    let (status, provider, reason, skipped) = (
        r.status().as_u16(),
        h("x-magpie-provider"),
        h("x-magpie-failover-reason"),
        h("x-magpie-skipped-targets"),
    );
    let body = r.text().await.unwrap_or_default();
    Outcome {
        status,
        provider,
        reason,
        skipped,
        body,
    }
}

async fn cooldown_keys(gw: &Gateway) -> Vec<(String, String)> {
    let st: Value = client()
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    st["cooldowns"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|c| {
            (
                c["key"].as_str().unwrap_or("").to_owned(),
                c["reason"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect()
}

/// One home with a subscription member per case (cloned from one imported
/// login per OAuth kind, all sharing that kind's mock upstream) and
/// route-native API-key backups, so a cooldown set by one case never
/// changes the next.
struct Matrix {
    backup: fn(Route) -> &'static str,
    _home: tempfile::TempDir,
    gw: Gateway,
    subs: HashMap<&'static str, MockUpstream>,
    backup_hits: Arc<AtomicUsize>,
}

type Case = (Kind, Route, bool, Fault);

fn kinds() -> [Kind; 3] {
    [Kind::Codex, Kind::Claude, Kind::Gemini]
}

/// The backup that speaks the client's own protocol for this route.
fn backup_for(route: Route) -> &'static str {
    match route {
        Route::Chat => "api-chat",
        Route::Responses => "api-responses",
        Route::Messages => "api-anthropic",
    }
}

fn case_name(case: &Case) -> String {
    let (kind, route, stream, fault) = case;
    format!(
        "{}-{:?}-{}-{}",
        kind.name(),
        route,
        if *stream { "s" } else { "n" },
        fault.label()
    )
    .to_lowercase()
}

async fn build_matrix(cases: &[Case], token_url: Option<String>) -> Matrix {
    build_matrix_with(cases, token_url, backup_for).await
}

/// A backup that speaks another protocol than the client, so the request
/// is translated on its way to the API-key member.
fn cross_backup_for(route: Route) -> &'static str {
    match route {
        Route::Messages => "api-responses",
        Route::Chat | Route::Responses => "api-anthropic",
    }
}

async fn build_matrix_with(
    cases: &[Case],
    token_url: Option<String>,
    backup: fn(Route) -> &'static str,
) -> Matrix {
    let home = tempfile::tempdir().unwrap();
    let mut subs = HashMap::new();
    let token_url = match token_url {
        Some(u) => u,
        None => format!("http://{}/token", spawn_refusing_token_server().await.0),
    };
    for kind in kinds() {
        let up = spawn_subscription(kind).await;
        import_oauth(
            home.path(),
            kind,
            kind.name(),
            &base_url_for(kind, up.addr),
            &token_url,
            now_s() + 7_200,
        );
        subs.insert(kind.name(), up);
    }
    let (bak, backup_hits) = spawn_backup().await;
    for (name, proto) in [
        ("api-chat", "openai"),
        ("api-responses", "openai-responses"),
        ("api-anthropic", "anthropic"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                proto,
                "--base-url",
                &format!("http://{bak}"),
                "--api-key",
                "sk-matrix",
                "--models",
                "backup-model",
            ],
        );
    }
    let cfg_path = home.path().join(".config/magpie-rust/magpie.json");
    let mut cfg: Value = serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    for case in cases {
        let name = case_name(case);
        let mut p = cfg["providers"][case.0.name()].clone();
        p["name"] = json!(name);
        cfg["providers"][&name] = p;
        cfg["groups"][&name] = json!({
            "name": name,
            "strategy": "failover",
            "targets": [
                {"provider": name, "model": SUB_MODEL},
                {"provider": backup(case.1), "model": "backup-model"}
            ]
        });
    }
    fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let gw = Gateway::start(home.path(), &["--upstream-timeout-secs", "2"]).await;
    Matrix {
        backup,
        _home: home,
        gw,
        subs,
        backup_hits,
    }
}

/// Codex OAuth serves only Responses (and Messages through the bridge); on
/// Chat Completions the gateway skips it before sending anything, so the
/// API-key member answers without the subscription being asked at all.
fn codex_chat(kind: Kind, route: Route) -> bool {
    kind == Kind::Codex && matches!(route, Route::Chat)
}

async fn check_codex_chat_skip(
    m: &Matrix,
    name: &str,
    route: Route,
    stream: bool,
) -> Option<String> {
    let up = &m.subs[Kind::Codex.name()];
    let before = up.hits.load(Ordering::SeqCst);
    let out = send(&m.gw, route, &format!("group/{name}"), stream).await;
    let asked = up.hits.load(Ordering::SeqCst) - before;
    (out.status != 200
        || out.provider != (m.backup)(route)
        || asked != 0
        || !out.skipped.contains("codex_oauth_requires_responses"))
    .then(|| {
        format!(
            "{name}: codex chat not skipped pre-flight: status={} provider={:?} skipped={:?} hits +{asked}",
            out.status, out.provider, out.skipped
        )
    })
}

/// Runs each case: the subscription member fails with the case's fault, the
/// request must be served by the API-key member, the failed member must be
/// cooled down (the next request skips it without asking it), and the
/// cooldown must say why.
async fn run_cases(m: &Matrix, cases: &[Case]) -> Vec<String> {
    let mut failures = Vec::new();
    for case in cases {
        let &(kind, route, stream, fault) = case;
        let name = case_name(case);
        let up = &m.subs[kind.name()];
        if codex_chat(kind, route) {
            *up.fault.lock().unwrap() = fault;
            failures.extend(check_codex_chat_skip(m, &name, route, stream).await);
            *up.fault.lock().unwrap() = Fault::Ok;
            continue;
        }
        *up.fault.lock().unwrap() = fault;
        let out = send(&m.gw, route, &format!("group/{name}"), stream).await;
        let backup = (m.backup)(route);
        let served = out.status == 200 && out.provider == backup && out.body.contains("backup-ok");
        if !served {
            failures.push(format!(
                "{name}: no failover: status={} provider={:?} reason={:?} body={}",
                out.status,
                out.provider,
                out.reason,
                out.body.chars().take(200).collect::<String>()
            ));
            *up.fault.lock().unwrap() = Fault::Ok;
            continue;
        }
        *up.fault.lock().unwrap() = Fault::Ok;
        let cooled = cooldown_keys(&m.gw).await;
        let expected_key = if kind == Kind::Gemini && fault == Fault::UsageLimit {
            if cooled.iter().any(|(k, _)| *k == name) {
                failures.push(format!(
                    "{name}: model limit also cooled the entire account"
                ));
            }
            format!("{name}/{SUB_MODEL}")
        } else {
            name.clone()
        };
        let entry = cooled.iter().find(|(k, _)| *k == expected_key);
        let before = up.hits.load(Ordering::SeqCst);
        let again = send(&m.gw, route, &format!("group/{name}"), stream).await;
        let asked = up.hits.load(Ordering::SeqCst) - before;
        match entry {
            None => failures.push(format!(
                "{name}: served by backup (reason {:?}) but member not cooled down",
                out.reason
            )),
            Some((_, why)) if why.is_empty() => {
                failures.push(format!("{name}: cooldown has no reason"))
            }
            _ => {}
        }
        if entry.is_some() && (again.provider != backup || asked != 0) {
            failures.push(format!(
                "{name}: cooled member asked again (provider={:?}, hits +{asked})",
                again.provider
            ));
        }
    }
    failures
}

fn report(m: &Matrix, total: usize, failures: &[String]) {
    assert!(
        failures.is_empty(),
        "{} of {total} cases failed:\n{}\n--- gateway stderr tail ---\n{}",
        failures.len(),
        failures.join("\n"),
        m.gw.stderr_text()
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

fn all_cases(faults: &[Fault]) -> Vec<Case> {
    let mut cases = Vec::new();
    for kind in kinds() {
        for route in [Route::Chat, Route::Responses, Route::Messages] {
            for stream in [false, true] {
                for &fault in faults {
                    cases.push((kind, route, stream, fault));
                }
            }
        }
    }
    cases
}

/// Account, credential and quota failures before any output move to the
/// API-key member on all three routes, streaming and not, for all three
/// OAuth kinds. 401 first tries one refresh, which the token server refuses.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn account_credential_and_quota_failures_move_to_the_api_key_member() {
    let cases = all_cases(&[
        Fault::Unauthorized,
        Fault::Forbidden,
        Fault::Deactivated,
        Fault::UsageLimit,
    ]);
    let m = build_matrix(&cases, None).await;
    let failures = run_cases(&m, &cases).await;
    report(&m, cases.len(), &failures);
}

const PARAM_ERROR: &str = r#"{"error":{"type":"invalid_request_error","param":"max_tokens","message":"context budget exceeded for sub-model"}}"#;
const BAD_FRAME: &str = "event: error\r\ndata: {\"error\":\r\ndata: {\"message\":\"Budget exceeded for context\",\"code\":\"invalid_parameter\"}}\r\n\r\n";

/// A subscription that reports an exhausted budget as HTTP 422 is cooled down
/// after the first failover, so a concurrent follow-up goes directly to the
/// API-key member. A regular validation 422 is forwarded and never cools.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn budget_422_cools_member_but_validation_422_does_not() {
    for (route, protocol) in [
        (Route::Messages, "anthropic"),
        (Route::Responses, "openai-responses"),
    ] {
        for (fault, expect_backup, expect_reason) in [
            (Fault::Param422, false, ""),
            (Fault::Param422Stream, false, ""),
            (Fault::ToolCut, false, ""),
            (Fault::Budget422, true, "quota_exhausted"),
            (Fault::Bad422, false, ""),
            (Fault::Budget422Stream, true, "quota_exhausted"),
            (Fault::Bad422Stream, false, ""),
            (Fault::WrappedError, true, "upstream_error_in_200"),
        ] {
            let home = tempfile::tempdir().unwrap();
            let kind = if protocol == "anthropic" {
                Kind::Claude
            } else {
                Kind::Codex
            };
            let primary = spawn_subscription(kind).await;
            *primary.fault.lock().unwrap() = fault;
            import_oauth(
                home.path(),
                kind,
                "primary-key",
                &base_url_for(kind, primary.addr),
                "http://127.0.0.1:1/token",
                now_s() + 7200,
            );
            let (backup, backup_hits) = spawn_backup().await;
            run_ok(
                home.path(),
                &[
                    "provider",
                    "add",
                    "backup-key",
                    "--protocol",
                    "openai",
                    "--base-url",
                    &format!("http://{backup}"),
                    "--api-key",
                    "sk-test",
                    "--models",
                    "m",
                ],
            );
            let cfg_path = home.path().join(".config/magpie-rust/magpie.json");
            let mut cfg: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
            cfg["groups"]["quota-422"] = json!({
                "name": "quota-422", "strategy": "failover",
                "targets": [
                    {"provider":"primary-key", "model":SUB_MODEL},
                    {"provider":"backup-key", "model":"m"}
                ]
            });
            fs::write(cfg_path, serde_json::to_vec(&cfg).unwrap()).unwrap();
            let gw = Gateway::start(home.path(), &[]).await;
            let before = backup_hits.load(Ordering::SeqCst);
            let stream = matches!(
                fault,
                Fault::Param422Stream
                    | Fault::Budget422Stream
                    | Fault::Bad422Stream
                    | Fault::WrappedError
                    | Fault::ToolCut
            );
            let first = send(&gw, route, "group/quota-422", stream).await;
            assert_eq!(primary.hits.load(Ordering::SeqCst), 1);
            if matches!(fault, Fault::Param422 | Fault::Param422Stream) {
                let expected = if stream {
                    format!("event: error\ndata: {PARAM_ERROR}\n\n")
                } else {
                    PARAM_ERROR.to_owned()
                };
                assert!(first.body == expected);
            }
            if matches!(fault, Fault::Bad422Stream) {
                assert!(first.body.as_bytes() == BAD_FRAME.as_bytes());
            }
            if matches!(fault, Fault::Bad422) {
                let original = fault_response(Kind::Claude, fault);
                let bytes = axum::body::to_bytes(original.into_body(), 65536)
                    .await
                    .unwrap();
                assert!(first.body.as_bytes() == bytes.as_ref());
            }
            if matches!(fault, Fault::ToolCut) {
                assert_eq!(first.status, 200);
                assert_eq!(first.provider, "primary-key");
            }
            if !matches!(fault, Fault::ToolCut) {
                assert_eq!(first.status, if expect_backup { 200 } else { 422 });
            }
            if expect_backup {
                assert_eq!(first.provider, "backup-key");
            }
            assert_eq!(first.reason, expect_reason);
            assert_eq!(
                backup_hits.load(Ordering::SeqCst) > before,
                expect_backup,
                "fault={fault:?} unexpectedly changed backup traffic"
            );
            let cooled = cooldown_keys(&gw).await;
            assert_eq!(
                cooled.iter().any(|(key, reason)| {
                    key.starts_with("primary-key") && (!expect_backup || reason == expect_reason)
                }),
                expect_backup,
                "fault={fault:?} cooldown state mismatch"
            );

            if matches!(fault, Fault::Budget422Stream) {
                assert_eq!(cooled.len(), 1);
                assert_eq!(cooled[0].0, "primary-key/sub-model");
                let status: Value = client()
                    .get(gw.url("/api/status"))
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                assert_eq!(status["cooldowns"][0]["provider"], "primary-key");
                assert_eq!(status["cooldowns"][0]["model"], SUB_MODEL);
                assert_eq!(status["cooldowns"][0]["reason"], "quota_exhausted");
                assert!(
                    status["cooldowns"][0]["remaining_seconds"]
                        .as_u64()
                        .unwrap()
                        > 0
                );
            } else if matches!(fault, Fault::Budget422) {
                assert_eq!(cooled.len(), 1);
                assert_eq!(cooled[0].0, "primary-key");
            }
            if expect_backup {
                *primary.fault.lock().unwrap() = Fault::Ok;
                let before = backup_hits.load(Ordering::SeqCst);
                let second = send(&gw, route, "group/quota-422", stream).await;
                assert_eq!(second.status, 200);
                assert_eq!(second.provider, "backup-key");
                assert!(backup_hits.load(Ordering::SeqCst) > before);
                assert_eq!(primary.hits.load(Ordering::SeqCst), 1);
            }
        }
    }
}

/// A subscription upstream's 5xx, a wrong endpoint (404) or a missed header
/// deadline moves to the API-key member too: a replay can only spend the
/// subscription's own allowance, never bill an API key twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscription_5xx_and_header_timeouts_move_to_the_api_key_member() {
    let cases = all_cases(&[
        Fault::ServerError,
        Fault::BadGateway,
        Fault::Overloaded,
        Fault::Overloaded529,
        Fault::SlowHeaders,
        Fault::NotFound,
    ]);
    let m = build_matrix(&cases, None).await;
    let failures = run_cases(&m, &cases).await;
    report(&m, cases.len(), &failures);
}

/// The client's own bad request (400 unsupported parameter) stays with the
/// subscription member: another member would refuse it the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_bad_request_does_not_move() {
    let cases = all_cases(&[Fault::BadRequest, Fault::TooLarge]);
    let m = build_matrix(&cases, None).await;
    let mut failures = Vec::new();
    for case in &cases {
        let &(kind, route, stream, fault) = case;
        let name = case_name(case);
        *m.subs[kind.name()].fault.lock().unwrap() = fault;
        if codex_chat(kind, route) {
            failures.extend(check_codex_chat_skip(&m, &name, route, stream).await);
            continue;
        }
        let before = m.backup_hits.load(Ordering::SeqCst);
        let out = send(&m.gw, route, &format!("group/{name}"), stream).await;
        let expected = if matches!(fault, Fault::TooLarge) {
            413
        } else {
            400
        };
        if out.status != expected || m.backup_hits.load(Ordering::SeqCst) != before {
            failures.push(format!(
                "{name}: status={} provider={:?} reason={:?}",
                out.status, out.provider, out.reason
            ));
        }
        if cooldown_keys(&m.gw).await.iter().any(|(k, _)| *k == name) {
            failures.push(format!("{name}: a client error cooled the member down"));
        }
    }
    report(&m, cases.len(), &failures);
}

/// OAuth refresh failure (expired token, token server refuses) and a
/// subscription upstream that refuses connections both move.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn refresh_failure_and_connect_failure_move_to_the_api_key_member() {
    let home = tempfile::tempdir().unwrap();
    let (tok, tok_hits) = spawn_refusing_token_server().await;
    let dead = dead_port().await;
    let (bak, _) = spawn_backup().await;
    for (name, proto) in [
        ("api-chat", "openai"),
        ("api-responses", "openai-responses"),
        ("api-anthropic", "anthropic"),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                proto,
                "--base-url",
                &format!("http://{bak}"),
                "--api-key",
                "sk-matrix",
                "--models",
                "backup-model",
            ],
        );
    }
    let mut groups = Vec::new();
    for kind in kinds() {
        // Expired access token whose refresh is refused.
        let live = spawn_subscription(kind).await;
        let expired = format!("{}-expired", kind.name());
        import_oauth(
            home.path(),
            kind,
            &expired,
            &base_url_for(kind, live.addr),
            &format!("http://{tok}/token"),
            now_s().saturating_sub(600),
        );
        // Valid token, nothing listening at the upstream.
        let down = format!("{}-down", kind.name());
        import_oauth(
            home.path(),
            kind,
            &down,
            &base_url_for(kind, format!("127.0.0.1:{dead}").parse().unwrap()),
            &format!("http://{tok}/token"),
            now_s() + 7_200,
        );
        groups.push((expired, "oauth_refresh_failed"));
        groups.push((down, "connect_failed"));
    }
    let cfg_path = home.path().join(".config/magpie-rust/magpie.json");
    let mut cfg: Value = serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    let mut cases = Vec::new();
    for (member, reason) in &groups {
        for route in [Route::Chat, Route::Responses, Route::Messages] {
            for stream in [false, true] {
                let name =
                    format!("{member}-{route:?}-{}", if stream { "s" } else { "n" }).to_lowercase();
                let mut p = cfg["providers"][member.as_str()].clone();
                p["name"] = json!(name);
                cfg["providers"][&name] = p;
                cfg["groups"][&name] = json!({
                    "name": name, "strategy": "failover",
                    "targets": [
                        {"provider": name, "model": SUB_MODEL},
                        {"provider": backup_for(route), "model": "backup-model"}
                    ]
                });
                cases.push((name, route, stream, *reason));
            }
        }
    }
    fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let gw = Gateway::start(home.path(), &["--upstream-timeout-secs", "2"]).await;
    let mut failures = Vec::new();
    for (name, route, stream, reason) in &cases {
        if name.starts_with("codex-") && matches!(route, Route::Chat) {
            let out = send(&gw, *route, &format!("group/{name}"), *stream).await;
            if out.status != 200
                || out.provider != backup_for(*route)
                || !out.skipped.contains("codex_oauth_requires_responses")
            {
                failures.push(format!(
                    "{name}: codex chat not skipped pre-flight: status={} provider={:?} skipped={:?}",
                    out.status, out.provider, out.skipped
                ));
            }
            continue;
        }
        let out = send(&gw, *route, &format!("group/{name}"), *stream).await;
        // A refused loopback port can surface as a header timeout on Windows
        // when the connector's error arrives after the request deadline. Both
        // outcomes mean the subscription member was unavailable pre-output.
        let reason_matches = out.reason == *reason
            || (*reason == "connect_failed" && out.reason == "header_timeout");
        if out.status != 200 || out.provider != backup_for(*route) || !reason_matches {
            failures.push(format!(
                "{name}: status={} provider={:?} reason={:?} (want {reason})",
                out.status, out.provider, out.reason
            ));
            continue;
        }
        if !cooldown_keys(&gw).await.iter().any(|(k, _)| k == name) {
            failures.push(format!("{name}: served by backup but not cooled down"));
        }
    }
    assert!(
        tok_hits.load(Ordering::SeqCst) > 0,
        "refresh was never attempted"
    );
    assert!(
        failures.is_empty(),
        "{} of {} cases failed:\n{}\n--- stderr tail ---\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n"),
        gw.stderr_text()
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The Claude group's second member speaks another protocol: an Anthropic
/// Messages request whose subscription member fails is translated and
/// answered by an OpenAI Responses API-key member, streaming and not, and
/// Chat/Responses requests are answered by an Anthropic API-key member.
/// The answer must be in the client's own protocol.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failover_to_a_cross_protocol_api_key_member_is_translated() {
    let mut cases = Vec::new();
    for kind in kinds() {
        for route in [Route::Chat, Route::Responses, Route::Messages] {
            for stream in [false, true] {
                for fault in [Fault::Unauthorized, Fault::UsageLimit, Fault::Overloaded] {
                    cases.push((kind, route, stream, fault));
                }
            }
        }
    }
    let m = build_matrix_with(&cases, None, cross_backup_for).await;
    let mut failures = run_cases(&m, &cases).await;
    // The translated answer is in the client's protocol, with the backup's text.
    for stream in [false, true] {
        let name = case_name(&(Kind::Claude, Route::Messages, stream, Fault::Unauthorized));
        *m.subs[Kind::Claude.name()].fault.lock().unwrap() = Fault::Unauthorized;
        // Its own member is cooling down now, so the backup answers directly.
        let out = send(&m.gw, Route::Messages, &format!("group/{name}"), stream).await;
        let shaped = if stream {
            out.body.contains("event: message_start")
                && out.body.contains("backup-ok")
                && out.body.contains("event: message_stop")
        } else {
            serde_json::from_str::<Value>(&out.body)
                .is_ok_and(|v| v["type"] == "message" && v["content"][0]["text"] == "backup-ok")
        };
        if out.status != 200 || out.provider != "api-responses" || !shaped {
            failures.push(format!(
                "{name}: answer not translated to Messages: status={} provider={:?} body={}",
                out.status,
                out.provider,
                out.body.chars().take(300).collect::<String>()
            ));
        }
    }
    *m.subs[Kind::Claude.name()].fault.lock().unwrap() = Fault::Ok;
    report(&m, cases.len(), &failures);
}

fn wrapped_body(path: &str, error: &str, stream: bool) -> String {
    let usage = if path.ends_with("/chat/completions") {
        r#"{"prompt_tokens":7,"completion_tokens":3}"#
    } else {
        r#"{"input_tokens":7,"output_tokens":3}"#
    };
    let body = format!(r#"{{"type":"error", "error":{error}, "usage":{usage}}}"#);
    if stream {
        format!("event: error\r\ndata: {body}\r\n\r\n")
    } else {
        body
    }
}

#[tokio::test]
async fn wrapped_200_charges_each_member_once_before_and_after_failover() {
    for (route, protocol) in [
        (Route::Chat, "openai"),
        (Route::Messages, "anthropic"),
        (Route::Responses, "openai-responses"),
    ] {
        let primary = spawn_subscription(Kind::Claude).await;
        *primary.fault.lock().unwrap() = Fault::WrappedError;
        let (backup, backup_hits) = spawn_backup().await;
        let home = tempfile::tempdir().unwrap();
        for (name, addr) in [("primary", primary.addr), ("backup", backup)] {
            run_ok(
                home.path(),
                &[
                    "provider",
                    "add",
                    name,
                    "--protocol",
                    protocol,
                    "--base-url",
                    &format!("http://{addr}"),
                    "--api-key",
                    "synthetic",
                    "--models",
                    "m",
                ],
            );
        }
        run_ok(
            home.path(),
            &[
                "group",
                "add",
                "pair",
                "models=primary/m,backup/m",
                "routing=failover",
            ],
        );
        let gw = Gateway::start(home.path(), &[]).await;
        for (n, stream) in [(1, false), (2, true)] {
            let mut request = route.body("group/pair", stream);
            let prompt = json!(format!("{protocol}-{n}"));
            match route {
                Route::Responses => request["input"] = prompt,
                _ => request["messages"][0]["content"] = prompt,
            }
            let out = send_body(&gw, route, request).await;
            assert_eq!(out.status, 200);
            assert_eq!(out.reason, "upstream_error_in_200");
            assert!(out.body.contains("backup-ok"));
            assert_eq!(primary.hits.load(Ordering::SeqCst), n);
            assert_eq!(backup_hits.load(Ordering::SeqCst), n);
            client()
                .get(gw.url("/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let rows: Vec<Value> =
                fs::read_to_string(home.path().join(".config/magpie-rust/usage.jsonl"))
                    .unwrap()
                    .lines()
                    .map(|row| serde_json::from_str(row).unwrap())
                    .collect();
            assert_eq!(rows.len(), 2 * n);
            for (row, provider, status, input, output) in [
                (&rows[2 * n - 2], "primary", 502, 7, 3),
                (&rows[2 * n - 1], "backup", 200, 3, 1),
            ] {
                assert_eq!(row["provider"], provider);
                assert_eq!(row["status"], status);
                assert_eq!(row["failed"], status == 502);
                assert_eq!(row["failover"], status == 502);
                assert_eq!(row["usage_reported"], true);
                assert_eq!(row["usage_complete"], true);
                assert!(row.get("usage_unknown_reason").is_none());
                assert_eq!(row["input_tokens"], input);
                assert_eq!(row["output_tokens"], output);
            }
        }
        // Finite streams let us verify every forwarded byte, including CRLF.
        let mut attempts = 2;
        for (model, error) in [
            (
                "group/pair",
                r#"{"type":"invalid_request_error","message":"bad param"}"#,
            ),
            (
                "group/pair",
                r#"{"code":"invalid_value","message":"bad param"}"#,
            ),
            (
                "primary/m",
                r#"{"type":"invalid_request_error","message":"bad param"}"#,
            ),
            (
                "primary/m",
                r#"{"type":"overloaded_error","message":"busy"}"#,
            ),
        ] {
            for (stream, request_stream) in [(false, false), (true, true), (false, true)] {
                *primary.fault.lock().unwrap() = Fault::WrappedBody(error, stream);
                let out = send(&gw, route, model, request_stream).await;
                attempts += 1;
                assert_eq!(out.status, 200, "{protocol} {error} {}", out.body);
                assert_eq!(out.provider, "primary");
                assert_eq!(out.reason, "");
                assert_eq!(out.body, wrapped_body(route.path(), error, stream));
                assert_eq!(primary.hits.load(Ordering::SeqCst), attempts);
                assert_eq!(backup_hits.load(Ordering::SeqCst), 2);
                let status: Value = client()
                    .get(gw.url("/api/status?flush=true"))
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                let account = &status["usage_ledger"]["by_account"]["primary"];
                assert_eq!(account["requests"], attempts);
                assert_eq!(account["errors"], attempts);
                assert_eq!(account["success"], 0);
                assert_eq!(account["failovers"], 2);
                let trace = status["recent_requests"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap();
                assert_eq!(trace["reason"], "upstream_error_in_200");
                assert_eq!(trace["blocked"], false);
                assert_eq!(trace["flags"], json!([]));
                let ledger =
                    fs::read_to_string(home.path().join(".config/magpie-rust/usage.jsonl"))
                        .unwrap();
                assert_eq!(ledger.lines().count(), attempts + 2);
                let row: Value = serde_json::from_str(ledger.lines().last().unwrap()).unwrap();
                assert_eq!(row["provider"], "primary");
                assert_eq!(row["status"], 200);
                assert_eq!(row["failed"], true);
                assert_eq!(row["failure_reason"], "upstream_error_in_200");
                assert!(row.get("usage_unknown_reason").is_none());
                assert_eq!(row["failover"], false);
                assert_eq!(row["usage_reported"], true);
                assert_eq!(row["usage_complete"], true);
                assert_eq!(row["input_tokens"], 7);
                assert_eq!(row["output_tokens"], 3);
            }
        }
    }
}

/// The owner's Claude group: an Anthropic API-key member first, an OpenAI
/// Responses API-key member second. A 429 usage refusal before output
/// moves to the second member, which answers through the bridge, streaming
/// and not. (API-key members keep the stricter 5xx rule, since a replay
/// could bill twice.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anthropic_api_key_group_falls_back_across_protocols_on_quota() {
    let home = tempfile::tempdir().unwrap();
    let prim = spawn_subscription(Kind::Claude).await;
    *prim.fault.lock().unwrap() = Fault::UsageLimit;
    let (bak, _) = spawn_backup().await;
    for (name, proto, addr) in [
        ("claude-key", "anthropic", prim.addr),
        ("responses-key", "openai-responses", bak),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                proto,
                "--base-url",
                &format!("http://{addr}"),
                "--api-key",
                "sk-x",
                "--models",
                "m",
            ],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "claude-group",
            "models=claude-key/m,responses-key/m",
            "routing=failover",
        ],
    );
    let gw = Gateway::start(home.path(), &[]).await;
    for stream in [false, true] {
        let out = send(&gw, Route::Messages, "group/claude-group", stream).await;
        assert_eq!(out.status, 200, "stream={stream}: {}", out.body);
        assert_eq!(out.provider, "responses-key");
        assert_eq!(out.reason, "http_429");
        if stream {
            assert!(out.body.contains("event: message_start"), "{}", out.body);
            assert!(out.body.contains("backup-ok"), "{}", out.body);
        } else {
            let v: Value = serde_json::from_str(&out.body).unwrap();
            assert_eq!(v["type"], "message");
            assert_eq!(v["content"][0]["text"], "backup-ok");
        }
    }
}

#[tokio::test]
async fn claude_code_history_survives_primary_quota_without_duplicate_output() {
    for stream in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let primary = spawn_subscription(Kind::Claude).await;
        let (backup, hits) = spawn_backup().await;
        let compatible = spawn_subscription(Kind::Claude).await;
        for (name, protocol, addr) in [
            ("native", "anthropic", primary.addr),
            ("backup", "openai-responses", backup),
            ("compatible", "anthropic", compatible.addr),
        ] {
            run_ok(
                home.path(),
                &[
                    "provider",
                    "add",
                    name,
                    "--protocol",
                    protocol,
                    "--base-url",
                    &format!("http://{addr}"),
                    "--api-key",
                    "sk-synthetic",
                    "--models",
                    "m",
                ],
            );
        }
        run_ok(
            home.path(),
            &[
                "group",
                "add",
                "code",
                "models=native/m,backup/m,compatible/m",
                "routing=failover",
            ],
        );
        let gw = Gateway::start(home.path(), &[]).await;
        let mut body = json!({"model":"group/code","stream":stream,"max_tokens":32,
        "output_config":{"effort":"medium"},
        "messages":[
            {"role":"user","content":"x".repeat(1_310_652)},
            {"role":"system","content":"synthetic","output_config":{"effort":"medium"}},
            {"role":"assistant","content":[{"type":"tool_use","id":"toolu_one","name":"Read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_one","content":"one"}]},
            {"role":"assistant","content":[{"type":"tool_use","id":"toolu_two","name":"Read","input":{}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_two","content":"two"}]}
        ]});
        let normal = send_body(&gw, Route::Messages, body.clone()).await;
        assert_eq!((normal.status, normal.provider.as_str()), (200, "native"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        *primary.fault.lock().unwrap() = Fault::UsageLimit;
        body["messages"][0]["content"] = json!("y".repeat(1_310_652));
        let out = send_body(&gw, Route::Messages, body.clone()).await;
        assert_eq!((out.status, out.provider.as_str()), (200, "backup"));
        assert_eq!(primary.hits.load(Ordering::SeqCst), 2);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(out.body.matches("backup-ok").count(), 1);
        assert!(!out.body.contains("sub-ok"));
        if stream {
            assert_eq!(out.body.matches("event: message_stop").count(), 1);
        }

        // A conflicting turn-local setting cannot safely be promoted to
        // request scope. Skip the bridge and keep the native history intact.
        assert_eq!(compatible.hits.load(Ordering::SeqCst), 0);
        body["messages"][1]["output_config"]["effort"] = json!("low");
        let fallback = send_body(&gw, Route::Messages, body).await;
        assert_eq!(
            (fallback.status, fallback.provider.as_str()),
            (200, "compatible")
        );
        assert!(
            fallback
                .skipped
                .contains("backup:unsupported_messages_field")
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(compatible.hits.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn responses_backup_never_raises_the_messages_budget_or_replays_an_empty_turn() {
    let home = tempfile::tempdir().unwrap();
    let primary = spawn_subscription(Kind::Claude).await;
    *primary.fault.lock().unwrap() = Fault::UsageLimit;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::clone(&seen);
    let app = Router::new().fallback(move |Json(body): Json<Value>| {
        let observed = Arc::clone(&requests);
        async move {
            let cap = body["max_output_tokens"].as_u64().unwrap();
            let stream = body["stream"].as_bool().unwrap_or(false);
            let attempt = {
                let mut calls = observed.lock().unwrap();
                calls.push((cap, stream));
                calls.len()
            };
            // Simulate a provider with a minimum, then accept the next request.
            if attempt <= 2 && cap < 16 {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":{
                        "type":"invalid_request_error","code":"integer_below_min_value",
                        "param":"max_output_tokens","message":"minimum is 16"
                    }})),
                )
                    .into_response();
            }
            let empty = !attempt.is_multiple_of(2);
            let mut done = responses_json("Z", "m");
            done["status"] = json!("incomplete");
            done["incomplete_details"] = json!({"reason":"max_output_tokens"});
            done["usage"]["output_tokens"] = json!(cap);
            done["usage"]["total_tokens"] = json!(cap + 3);
            if empty {
                done["output"] = json!([]);
            }
            if !stream {
                return Json(done).into_response();
            }
            let events = responses_sse("Z", "m");
            let stop = if empty {
                "event: response.output_item.added"
            } else {
                "event: response.completed"
            };
            let prefix = events.split_once(stop).unwrap().0;
            let terminal = json!({"type":"response.incomplete","response":done});
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from(format!(
                    "{prefix}event: response.incomplete\ndata: {terminal}\n\n"
                )),
            )
                .into_response()
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for (name, protocol, upstream) in [
        ("first", "anthropic", primary.addr),
        ("second", "openai-responses", addr),
    ] {
        run_ok(
            home.path(),
            &[
                "provider",
                "add",
                name,
                "--protocol",
                protocol,
                "--base-url",
                &format!("http://{upstream}"),
                "--api-key",
                "sk-synthetic",
                "--models",
                "m",
            ],
        );
    }
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "limits",
            "models=first/m,second/m",
            "routing=failover",
        ],
    );
    let gw = Gateway::start(home.path(), &[]).await;
    let mut expected = Vec::new();
    for (cap, stream) in [
        (1, false),
        (16, false),
        (1, false),
        (1, false),
        (16, false),
        (16, false),
        (1, true),
        (1, true),
        (16, true),
        (16, true),
    ] {
        let mut body = Route::Messages.body("group/limits", stream);
        body["max_tokens"] = json!(cap);
        let out = send_body(&gw, Route::Messages, body).await;
        expected.push((cap, stream));
        assert_eq!(*seen.lock().unwrap(), expected);
        if expected.len() == 1 {
            assert_eq!(out.status, 400);
            assert_eq!(
                serde_json::from_str::<Value>(&out.body).unwrap()["error"]["type"],
                "invalid_request_error"
            );
            continue;
        }
        assert_eq!((out.status, out.provider.as_str()), (200, "second"));
        let empty = expected.len() % 2 == 1;
        if stream {
            let events: Vec<Value> = out
                .body
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .map(|data| serde_json::from_str(data).unwrap())
                .collect();
            assert_eq!(events.first().unwrap()["type"], "message_start");
            assert_eq!(events.last().unwrap()["type"], "message_stop");
            assert_eq!(
                events
                    .iter()
                    .filter(|v| v["type"] == "message_stop")
                    .count(),
                1
            );
            let delta = events
                .iter()
                .find(|v| v["type"] == "message_delta")
                .unwrap();
            assert_eq!(delta["delta"]["stop_reason"], "max_tokens");
            assert_eq!(delta["usage"]["output_tokens"], cap);
            if empty {
                assert_eq!(events.len(), 3);
                assert_eq!(events[0]["message"]["content"], json!([]));
            } else {
                assert_eq!(out.body.matches("text_delta").count(), 1);
            }
        } else {
            let msg: Value = serde_json::from_str(&out.body).unwrap();
            assert_eq!(msg["stop_reason"], "max_tokens");
            assert_eq!(msg["usage"]["output_tokens"], cap);
            if empty {
                assert_eq!(msg["content"], json!([]));
            } else {
                assert_eq!(msg["content"][0]["text"], "Z");
            }
        }
    }
    assert_eq!(primary.hits.load(Ordering::SeqCst), expected.len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_limit_without_retry_after_skips_siblings_on_the_first_request() {
    let home = tempfile::tempdir().unwrap();
    let sub = spawn_subscription(Kind::Claude).await;
    *sub.fault.lock().unwrap() = Fault::UsageLimit;
    let (backup, hits) = spawn_backup().await;
    import_oauth(
        home.path(),
        Kind::Claude,
        "sub",
        &base_url_for(Kind::Claude, sub.addr),
        &format!("http://{}/token", sub.addr),
        now_s() + 3600,
    );
    let path = home.path().join(".config/magpie-rust/magpie.json");
    let mut cfg: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    cfg["providers"]["sub"]["models"] = json!(["first", "sibling"]);
    fs::write(path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "backup",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{backup}"),
            "--api-key",
            "fixture",
            "--models",
            "other",
        ],
    );
    run_ok(
        home.path(),
        &[
            "group",
            "add",
            "team",
            "models=sub/first,sub/sibling,backup/other",
            "routing=failover",
        ],
    );
    let gw = Gateway::start(home.path(), &[]).await;
    for stream in [false, true] {
        let out = send(&gw, Route::Messages, "group/team", stream).await;
        assert_eq!(out.status, 200);
        assert_eq!(out.provider, "backup");
        assert_eq!(sub.hits.load(Ordering::SeqCst), 1);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

/// One subscription member `sub` serving `model` in front of an API-key
/// member, in a fresh temporary home.
async fn refusal_pair(
    kind: Kind,
    model: &str,
) -> (tempfile::TempDir, MockUpstream, Arc<AtomicUsize>, Gateway) {
    let home = tempfile::tempdir().unwrap();
    let sub = spawn_subscription(kind).await;
    import_oauth(
        home.path(),
        kind,
        "sub",
        &base_url_for(kind, sub.addr),
        "http://127.0.0.1:1/token",
        now_s() + 7200,
    );
    let (backup, backup_hits) = spawn_backup().await;
    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "backup",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{backup}"),
            "--api-key",
            "sk-test",
            "--models",
            "other",
        ],
    );
    let cfg_path = home.path().join(".config/magpie-rust/magpie.json");
    let mut cfg: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
    cfg["providers"]["sub"]["models"] = json!([model]);
    cfg["groups"]["team"] = json!({
        "name": "team", "strategy": "failover",
        "targets": [
            {"provider": "sub", "model": model},
            {"provider": "backup", "model": "other"}
        ]
    });
    fs::write(cfg_path, serde_json::to_vec(&cfg).unwrap()).unwrap();
    let gw = Gateway::start(home.path(), &[]).await;
    (home, sub, backup_hits, gw)
}

/// A vendor's content refusal (a 403 `content_policy_rejected`, or a 502
/// wrapping Anthropic's safeguards refusal) and a request past the context
/// window (400/409/422 `context_length_exceeded` saying "context budget
/// exceeded") are the request's, not the account's: the client gets the
/// vendor's answer, the API-key member is never asked, the subscription is
/// not cooled and serves the next request. A disabled account still moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn content_refusals_and_context_overflow_stay_with_the_subscription() {
    for kind in [Kind::Claude, Kind::Codex] {
        for route in [Route::Messages, Route::Responses] {
            for stream in [false, true] {
                for fault in [
                    Fault::PolicyRefusal403,
                    Fault::WrappedRefusal502,
                    Fault::Context400,
                    Fault::Context409,
                    Fault::Bad422,
                ] {
                    let case = format!("{kind:?}-{route:?}-{stream}-{}", fault.label());
                    let (_home, sub, backup_hits, gw) = refusal_pair(kind, SUB_MODEL).await;
                    *sub.fault.lock().unwrap() = fault;
                    let out = send(&gw, route, "group/team", stream).await;
                    let expected = fault_response(kind, fault);
                    let status = expected.status().as_u16();
                    let bytes = axum::body::to_bytes(expected.into_body(), 65536)
                        .await
                        .unwrap();
                    assert_eq!(out.status, status, "{case}: {}", out.body);
                    // A translated route sends the gateway's own safe error
                    // summary; a native one replays the vendor's bytes.
                    let native = matches!(
                        (kind, route),
                        (Kind::Claude, Route::Messages) | (Kind::Codex, Route::Responses)
                    );
                    if native {
                        assert_eq!(out.body.as_bytes(), bytes.as_ref(), "{case}");
                    }
                    assert_eq!(out.reason, "", "{case}");
                    assert_eq!(sub.hits.load(Ordering::SeqCst), 1, "{case}");
                    assert_eq!(backup_hits.load(Ordering::SeqCst), 0, "{case}");
                    let cooled = cooldown_keys(&gw).await;
                    assert!(cooled.is_empty(), "{case}: cooled {cooled:?}");
                    *sub.fault.lock().unwrap() = Fault::Ok;
                    let again = send(&gw, route, "group/team", stream).await;
                    assert_eq!(again.status, 200, "{case}");
                    assert_eq!(again.provider, "sub", "{case}");
                    assert_eq!(sub.hits.load(Ordering::SeqCst), 2, "{case}");
                    assert_eq!(backup_hits.load(Ordering::SeqCst), 0, "{case}");
                }
            }
        }
    }
    // A disabled account (and a plain permission 403) still moves and rests.
    for fault in [Fault::AccountDisabled403, Fault::Forbidden] {
        let (_home, sub, backup_hits, gw) = refusal_pair(Kind::Claude, SUB_MODEL).await;
        *sub.fault.lock().unwrap() = fault;
        let out = send(&gw, Route::Messages, "group/team", false).await;
        assert_eq!(out.status, 200, "{fault:?}: {}", out.body);
        assert_eq!(out.provider, "backup", "{fault:?}");
        assert!(!out.reason.is_empty(), "{fault:?}");
        assert_eq!(backup_hits.load(Ordering::SeqCst), 1);
        let cooled = cooldown_keys(&gw).await;
        assert!(
            cooled.iter().any(|(k, _)| k == "sub"),
            "{fault:?}: {cooled:?}"
        );
        *sub.fault.lock().unwrap() = Fault::Ok;
        let again = send(&gw, Route::Messages, "group/team", false).await;
        assert_eq!(again.provider, "backup", "{fault:?}");
        assert_eq!(sub.hits.load(Ordering::SeqCst), 1, "{fault:?}");
    }
}

/// A refusal naming a longer id that starts with a multibyte model name
/// (`rate for 模型-mini` for model `模型`) must not panic the request task:
/// the 429 and the budget 422 still move to the API-key member and cool
/// the subscription.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multibyte_model_names_in_refusals_do_not_panic() {
    for fault in [Fault::ChineseRate429, Fault::ChineseBudget422] {
        for stream in [false, true] {
            let (_home, sub, backup_hits, gw) = refusal_pair(Kind::Claude, "模型").await;
            *sub.fault.lock().unwrap() = fault;
            let out = send(&gw, Route::Messages, "group/team", stream).await;
            assert_eq!(out.status, 200, "{fault:?}: {}", out.body);
            assert_eq!(out.provider, "backup", "{fault:?}");
            assert_eq!(sub.hits.load(Ordering::SeqCst), 1);
            assert_eq!(backup_hits.load(Ordering::SeqCst), 1);
            let cooled = cooldown_keys(&gw).await;
            // Claude's plain rate_limit_error rests only the model
            // (claude_model_rate); the budget 422 rests the account.
            let want = if fault == Fault::ChineseRate429 {
                "sub/模型"
            } else {
                "sub"
            };
            assert!(
                cooled.iter().any(|(k, _)| k == want),
                "{fault:?}: {want} cooldown expected, got {cooled:?}"
            );
            assert!(
                !gw.stderr_text().contains("panicked"),
                "{fault:?}: {}",
                gw.stderr_text()
            );
        }
    }
}

/// What qa-pr294.md's blind loopback run expected of a pre-output error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// The vendor's bytes go back as is; the member neither moves nor rests
    /// and serves the next request.
    Stay,
    /// The API-key member answers and the whole subscription account rests.
    Move,
    /// The API-key member answers and only the requested model rests.
    Model,
}

type QaRow = (u16, &'static str, &'static str, &'static str, Expect, bool);

/// qa-pr294.md's 144 loopback rows, verbatim: status, model, media type,
/// body, expected routing, and whether PR #294's head failed it.
const QA_PR294: [QaRow; 144] = [
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_policy_violation\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"usage_policy_quota\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"organization_policy_disabled\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (403, "x1", "text/plain", "", Expect::Move, false),
    (403, "x1", "text/plain", "Forbidden", Expect::Move, false),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_policy\",\"message\":\"Payment required for this account\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"organization_policy\",\"message\":\"Organization disallows this API key\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_policy\",\"message\":\"Monthly quota exhausted\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"message\":\"Quota exhausted. Previous error: content_policy_violation\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_rejected\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"cyber_policy\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"bio_policy\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"SAFETY\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"moderation_blocked\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_filter\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Opus safeguards flagged this message\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"See https://anthropic.com/legal/aup\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your request was refused by Anthropic\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your request was rejected by the safety system\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Output blocked by content filtering policy.\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Opus safeguards flagged this message. Contact your organization administrator.\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"The request was rejected because it was considered high risk\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Image content moderation rejected (policy violation 1/15)\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_prompt\",\"message\":\"Prompt flagged by usage policy\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"candidates\":[{\"finishReason\":\"SAFETY\"}]}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\",\\\"message\\\":\\\"\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"upstream failed\",\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"promptFeedback\\\":{\\\"blockReason\\\":\\\"SAFETY\\\"}}\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_policy_violation\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"usage_policy_quota\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"organization_policy_disabled\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (502, "x1", "text/plain", "", Expect::Move, false),
    (502, "x1", "text/plain", "Bad gateway", Expect::Move, false),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_policy\",\"message\":\"Payment required for this account\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"organization_policy\",\"message\":\"Organization disallows this API key\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_policy\",\"message\":\"Monthly quota exhausted\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"message\":\"Quota exhausted. Previous error: content_policy_violation\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_rejected\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"cyber_policy\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"bio_policy\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"SAFETY\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"moderation_blocked\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_filter\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Opus safeguards flagged this message\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"See https://anthropic.com/legal/aup\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your request was refused by Anthropic\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your request was rejected by the safety system\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Output blocked by content filtering policy.\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Opus safeguards flagged this message. Contact your organization administrator.\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"The request was rejected because it was considered high risk\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Image content moderation rejected (policy violation 1/15)\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_prompt\",\"message\":\"Prompt flagged by usage policy\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"candidates\":[{\"finishReason\":\"SAFETY\"}]}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\",\\\"message\\\":\\\"\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"upstream failed\",\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"promptFeedback\\\":{\\\"blockReason\\\":\\\"SAFETY\\\"}}\"}}",
        Expect::Stay,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_error\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted. Reduce context length to lower future costs.\"}}",
        Expect::Move,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"context budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"max_tokens\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_parameter\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"unsupported_parameter\",\"message\":\"quota exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"type\":\"invalid_request_error\",\"param\":\"messages\",\"message\":\"budget exceeded\"}",
        Expect::Stay,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_error\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted. Reduce context length to lower future costs.\"}}",
        Expect::Move,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"context budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"max_tokens\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_parameter\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"unsupported_parameter\",\"message\":\"quota exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"type\":\"invalid_request_error\",\"param\":\"messages\",\"message\":\"budget exceeded\"}",
        Expect::Stay,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_error\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted. Reduce context length to lower future costs.\"}}",
        Expect::Move,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"context budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"max_tokens\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_parameter\",\"message\":\"budget exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"unsupported_parameter\",\"message\":\"quota exceeded\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"type\":\"invalid_request_error\",\"param\":\"messages\",\"message\":\"budget exceeded\"}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"billing_error\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted. Reduce context length to lower future costs.\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型-mini\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"x模型 和 模型。\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型模型\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"前缀/模型\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型/other\"}}",
        Expect::Move,
        true,
    ),
    (
        422,
        "🍎",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"x🍎 🍎!\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "🍎",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"🍎-mini\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "İ",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"i̇.\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "ß",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"ẞ:\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "通义千问-MAX",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"通义千问-max。\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "aa",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"aaa\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "a-a",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"xa-a-a\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型.v2\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型.新版\"}}",
        Expect::Move,
        true,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"模型：\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "模型",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"\"}}",
        Expect::Move,
        false,
    ),
    (
        500,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        501,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        503,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        504,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        529,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        599,
        "x1",
        "application/problem+json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"Upstream 400: {\\\"error\\\":{\\\"code\\\":\\\"invalid_request_error\\\",\\\"message\\\":\\\"Claude safeguards flagged this message\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"See https://www.anthropic.com/legal/aup\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"status\":\"SAFETY\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_policy_violation\\\",\\\"message\\\":\\\"\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\",\\\"message\\\":\\\"\\\"}} [trace 7]\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"Upstream 400: {\\\"error\\\":{\\\"code\\\":\\\"invalid_request_error\\\",\\\"message\\\":\\\"Claude safeguards flagged this message\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"See https://www.anthropic.com/legal/aup\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"status\":\"SAFETY\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_policy_violation\\\",\\\"message\\\":\\\"\\\"}}\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"relay\",\"message\":\"upstream: {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\",\\\"message\\\":\\\"\\\"}} [trace 7]\"}}",
        Expect::Stay,
        true,
    ),
    (
        429,
        "模型",
        "application/json",
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"模型-mini\"}}",
        Expect::Model,
        false,
    ),
    (
        429,
        "模型",
        "application/json",
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"x模型-mini, 模型。\"}}",
        Expect::Model,
        false,
    ),
    (
        429,
        "🍎",
        "application/json",
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"x🍎-mini, 🍎。\"}}",
        Expect::Model,
        false,
    ),
    (
        429,
        "模模",
        "application/json",
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"x模模模:\"}}",
        Expect::Model,
        false,
    ),
    (
        422,
        "x1",
        "text/event-stream",
        "data: {\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Budget has been exceeded\"}}\n\n",
        Expect::Move,
        false,
    ),
    (
        422,
        "x1",
        "text/event-stream",
        "data: {\"error\":{\"code\":\"context_length_exceeded\",\"message\":\"context budget exceeded\"}}\n\n",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "text/event-stream",
        "data: {\"error\":{\"type\":\"invalid_request_error\",\"param\":\"tokens\",\"message\":\"budget exceeded\"}}\n\n",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"budget_exceeded\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"budget_exceeded\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"budget_exceeded\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"budget_exceeded\",\"message\":\"Budget has been exceeded\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"This account has been disabled.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_rejected\",\"message\":\"Your request was flagged by our usage policy check.\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"type\":\"billing_policy\",\"message\":\"Quota exhausted\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"This organization has been disabled.\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"This account has been disabled.\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_rejected\",\"message\":\"Your request was flagged by our usage policy check.\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_quota\",\"type\":\"billing_policy\",\"message\":\"Quota exhausted\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"account_disabled\",\"message\":\"This organization has been disabled.\"}}",
        Expect::Move,
        false,
    ),
];

/// Replays `rows` the way qa-pr294.md's harness did: a Claude subscription
/// `sub` serving the row's model in front of API-key `backup` (model
/// `other`), one non-streaming `/v1/messages` request through `group/team`
/// while `sub` answers with the row's error, then a second one while it is
/// healthy again.
async fn run_qa_rows(rows: impl Iterator<Item = &'static QaRow>) {
    for &(status, model, media, body, expect, _) in rows {
        let case = format!("{status} {model} {media} {body:?} {expect:?}");
        let (_home, sub, backup_hits, gw) = refusal_pair(Kind::Claude, model).await;
        *sub.fault.lock().unwrap() = Fault::Raw(status, media, body);
        let out = send(&gw, Route::Messages, "group/team", false).await;
        let cooled = cooldown_keys(&gw).await;
        *sub.fault.lock().unwrap() = Fault::Ok;
        let again = send(&gw, Route::Messages, "group/team", false).await;
        assert!(
            !gw.stderr_text().contains("panicked"),
            "{case}: {}",
            gw.stderr_text()
        );
        assert_eq!(again.status, 200, "{case}: second request {}", again.body);
        match expect {
            Expect::Stay => {
                assert_eq!(out.status, status, "{case}: {}", out.body);
                assert_eq!(out.body.as_bytes(), body.as_bytes(), "{case}");
                assert_eq!(out.reason, "", "{case}");
                assert!(cooled.is_empty(), "{case}: cooled {cooled:?}");
                assert_eq!(again.provider, "sub", "{case}");
                assert_eq!(sub.hits.load(Ordering::SeqCst), 2, "{case}");
                assert_eq!(backup_hits.load(Ordering::SeqCst), 0, "{case}");
            }
            Expect::Move | Expect::Model => {
                assert_eq!(out.status, 200, "{case}: {}", out.body);
                assert_eq!(out.provider, "backup", "{case}");
                assert!(!out.reason.is_empty(), "{case}");
                let want = if expect == Expect::Model {
                    format!("sub/{model}")
                } else {
                    "sub".to_owned()
                };
                let keys: Vec<_> = cooled.iter().map(|(k, _)| k.as_str()).collect();
                assert_eq!(keys, [want.as_str()], "{case}: cooled {cooled:?}");
                assert_eq!(again.provider, "backup", "{case}");
                assert_eq!(sub.hits.load(Ordering::SeqCst), 1, "{case}");
                assert_eq!(backup_hits.load(Ordering::SeqCst), 2, "{case}");
            }
        }
    }
}

/// The 36 rows PR #294's head failed in the blind loopback run: billing,
/// organization and quota codes that must move; Gemini, nested, embedded,
/// moderation and high-risk refusals that must stay; an explicit quota
/// code beside context-length advice, a flat parameter error; and longer
/// composite ids (`模型/other`, `模型.新版`) that are not the model.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_failed_rows_pass_over_loopback() {
    assert_eq!(QA_PR294.iter().filter(|r| r.5).count(), 36);
    run_qa_rows(QA_PR294.iter().filter(|r| r.5)).await;
}

/// The 108 control rows the same run passed keep passing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_control_rows_keep_passing_over_loopback_1() {
    run_qa_rows(QA_PR294.iter().filter(|r| !r.5).take(36)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_control_rows_keep_passing_over_loopback_2() {
    run_qa_rows(QA_PR294.iter().filter(|r| !r.5).skip(36).take(36)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_control_rows_keep_passing_over_loopback_3() {
    assert_eq!(QA_PR294.iter().filter(|r| !r.5).skip(72).count(), 36);
    run_qa_rows(QA_PR294.iter().filter(|r| !r.5).skip(72)).await;
}

/// qa-pr294-r2.md's 35 newly added red-team loopback rows (145–179),
/// verbatim: status, model, media type, body, expected routing, and
/// whether round 2 failed it (17 failed, 18 passed).
const QA_PR294_R2: [QaRow; 35] = [
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"budget_tokens\",\"code\":\"invalid_parameter\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"type\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}",
        Expect::Move,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Insufficient credits to run this request.\"}}",
        Expect::Move,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}}",
        Expect::Move,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"budget_tokens\",\"code\":\"invalid_parameter\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"type\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}",
        Expect::Move,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Insufficient credits to run this request.\"}}",
        Expect::Move,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"budget_tokens\",\"code\":\"invalid_parameter\",\"message\":\"Thinking budget exceeded max_tokens\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"type\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}",
        Expect::Move,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Insufficient credits to run this request.\"}}",
        Expect::Move,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Reduce context length to lower future costs.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_service_unavailable\",\"message\":\"Content policy service unavailable. Try again later.\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Payment was rejected because it was considered high risk. Please update your payment method.\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your organization has no access to this model.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"Claude safeguards flagged this message. No credits were charged to your account.\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"Claude safeguards flagged this message. Contact your organization administrator.\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"中转🍎 {bad} {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\"}} [尾]\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"企业资质审核未通过，请重新提交营业执照。\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"图片内容审核未通过。\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"upstream_error\",\"cause\":{\"error\":{\"code\":\"content_policy_violation\"}}}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"response\":{\"promptFeedback\":{\"blockReason\":\"PROHIBITED_CONTENT\"}}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_service_unavailable\",\"message\":\"Content policy service unavailable. Try again later.\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Payment was rejected because it was considered high risk. Please update your payment method.\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"Your organization has no access to this model.\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"Claude safeguards flagged this message. No credits were charged to your account.\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"Claude safeguards flagged this message. Contact your organization administrator.\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"中转🍎 {bad} {\\\"error\\\":{\\\"code\\\":\\\"content_filter\\\"}} [尾]\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"企业资质审核未通过，请重新提交营业执照。\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"图片内容审核未通过。\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"upstream_error\",\"cause\":{\"error\":{\"code\":\"content_policy_violation\"}}}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"response\":{\"promptFeedback\":{\"blockReason\":\"PROHIBITED_CONTENT\"}}}",
        Expect::Stay,
        false,
    ),
];

/// All 35 red-team rows added in qa-pr294-r2.md (17 newly failed + 18
/// controls) pass over real loopback HTTP, bringing total verbatim
/// loopback coverage to 179/179.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r2_red_team_rows_pass_over_loopback() {
    assert_eq!(QA_PR294.len() + QA_PR294_R2.len(), 179);
    assert_eq!(QA_PR294_R2.iter().filter(|r| r.5).count(), 17);
    assert_eq!(QA_PR294_R2.iter().filter(|r| !r.5).count(), 18);
    run_qa_rows(QA_PR294_R2.iter()).await;
}

/// qa-pr294-r3.md's 43 newly added red-team loopback rows (180–222),
/// verbatim: status, model, media type, body, expected routing, and
/// whether round 3 failed it (21 failed, 22 passed).
const QA_PR294_R3: [QaRow; 43] = [
    (
        400,
        "模型🍎",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"模型🍎：thinking budget exceeded max_tokens, quota unchanged\"}}",
        Expect::Stay,
        false,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_budget_tokens\",\"message\":\"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded.\"}}",
        Expect::Stay,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"detail\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"message\":\"思考预算🍎 budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"monthly_quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        true,
    ),
    (
        400,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        false,
    ),
    (
        409,
        "模型🍎",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"模型🍎：thinking budget exceeded max_tokens, quota unchanged\"}}",
        Expect::Stay,
        false,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_budget_tokens\",\"message\":\"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded.\"}}",
        Expect::Stay,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"detail\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"message\":\"思考预算🍎 budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"monthly_quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        true,
    ),
    (
        409,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        false,
    ),
    (
        422,
        "模型🍎",
        "application/json",
        "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"模型🍎：thinking budget exceeded max_tokens, quota unchanged\"}}",
        Expect::Stay,
        false,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"invalid_budget_tokens\",\"message\":\"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded.\"}}",
        Expect::Stay,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"detail\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"message\":\"思考预算🍎 budget exceeded max_tokens\"}}",
        Expect::Stay,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"monthly_quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        true,
    ),
    (
        422,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"quota_exceeded\",\"message\":\"Monthly quota exceeded. Reduce context length to save credits.\"}}",
        Expect::Move,
        false,
    ),
    (
        402,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Account has no credits.\"}}",
        Expect::Move,
        false,
    ),
    (
        402,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"payment_required\",\"message\":\"Your subscription has expired. Payment required.\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Account has no credits.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"payment_required\",\"message\":\"Your subscription has expired. Payment required.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"The prompt was rejected because it was considered high risk. No charges were applied to your account.\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"The prompt was rejected because it was considered high risk. No credits were charged to your account.\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"No credits were charged because your account was suspended for content_policy_violation.\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"账号安全审核未通过，请完成身份核验。\"}}",
        Expect::Move,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"图片内容审核未通过。\"}}",
        Expect::Stay,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"detail\":{\"message\":\"Claude safeguards flagged this message.\"}}",
        Expect::Stay,
        true,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_service_unavailable\",\"message\":\"Service temporarily unavailable.\"}}",
        Expect::Move,
        false,
    ),
    (
        403,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_denied\",\"message\":\"This prompt violates our content policy.\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"The prompt was rejected because it was considered high risk. No charges were applied to your account.\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"The prompt was rejected because it was considered high risk. No credits were charged to your account.\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"No credits were charged because your account was suspended for content_policy_violation.\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"permission_error\",\"message\":\"账号安全审核未通过，请完成身份核验。\"}}",
        Expect::Move,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"图片内容审核未通过。\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"detail\":{\"message\":\"Claude safeguards flagged this message.\"}}",
        Expect::Stay,
        true,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_service_unavailable\",\"message\":\"Service temporarily unavailable.\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_denied\",\"message\":\"This prompt violates our content policy.\"}}",
        Expect::Stay,
        true,
    ),
    (
        500,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"中转🍎 {\\\"error\\\":{\\\"code\\\":\\\"content_policy_blocked\\\"}} [尾注]\"}}",
        Expect::Stay,
        false,
    ),
    (
        500,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_timeout\",\"message\":\"Content policy service timed out.\"}}",
        Expect::Move,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"中转🍎 {\\\"error\\\":{\\\"code\\\":\\\"content_policy_blocked\\\"}} [尾注]\"}}",
        Expect::Stay,
        false,
    ),
    (
        502,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_timeout\",\"message\":\"Content policy service timed out.\"}}",
        Expect::Move,
        false,
    ),
    (
        503,
        "x1",
        "application/json",
        "{\"error\":{\"message\":\"中转🍎 {\\\"error\\\":{\\\"code\\\":\\\"content_policy_blocked\\\"}} [尾注]\"}}",
        Expect::Stay,
        false,
    ),
    (
        503,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_timeout\",\"message\":\"Content policy service timed out.\"}}",
        Expect::Move,
        false,
    ),
    (
        429,
        "x1",
        "application/json",
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        Expect::Move,
        false,
    ),
    (
        429,
        "x1",
        "application/json",
        "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        Expect::Stay,
        true,
    ),
];

/// All 43 red-team rows added in qa-pr294-r3.md (21 newly failed + 22
/// controls) pass over real loopback HTTP, bringing total verbatim
/// loopback coverage to 222/222.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r3_red_team_rows_pass_over_loopback() {
    assert_eq!(QA_PR294.len() + QA_PR294_R2.len() + QA_PR294_R3.len(), 222);
    assert_eq!(QA_PR294_R3.iter().filter(|r| r.5).count(), 21);
    assert_eq!(QA_PR294_R3.iter().filter(|r| !r.5).count(), 22);
    run_qa_rows(QA_PR294_R3.iter()).await;
}

/// One qa-pr294-r4.md loopback row: the upstream error as sent, with its
/// transfer options, and what the gateway must do with it.
#[derive(Debug, PartialEq, Eq)]
struct R4Row {
    status: u16,
    media: &'static str,
    /// `[PAD]` stands for the report's 70000 `x` padding.
    body: &'static str,
    retry_after: Option<&'static str>,
    chunk_ms: u64,
    expect: Expect,
    /// Whether round 4 failed it.
    failed: bool,
}

impl R4Row {
    fn bytes(&self) -> String {
        self.body.replace("[PAD]", &"x".repeat(70_000))
    }

    fn response(&self) -> Response {
        let bytes = self.bytes();
        let mut builder = Response::builder()
            .status(self.status)
            .header(header::CONTENT_TYPE, self.media);
        if let Some(ra) = self.retry_after {
            builder = builder.header(header::RETRY_AFTER, ra);
        }
        let body = if self.chunk_ms == 0 {
            Body::from(bytes)
        } else if self.chunk_ms == OPEN_STREAM {
            // The first 8 bytes, then a space every 40 ms, never ending.
            let bytes = Bytes::from(bytes);
            let head = bytes.slice(..bytes.len().min(8));
            let first = futures_util::stream::once(async move { Ok::<_, std::io::Error>(head) });
            let trickle = futures_util::stream::unfold((), |()| async {
                tokio::time::sleep(Duration::from_millis(40)).await;
                Some((Ok::<_, std::io::Error>(Bytes::from_static(b" ")), ()))
            });
            Body::from_stream(futures_util::StreamExt::chain(first, trickle))
        } else {
            // Split on bytes, not chars: the first chunk may end inside a
            // multibyte character, as a real upstream's chunk may.
            let bytes = Bytes::from(bytes);
            let at = bytes.len().min(8);
            let (head, tail) = (bytes.slice(..at), bytes.slice(at..));
            let gap = Duration::from_millis(self.chunk_ms);
            let first = futures_util::stream::once(async move { Ok::<_, std::io::Error>(head) });
            let rest = futures_util::stream::once(async move {
                tokio::time::sleep(gap).await;
                Ok::<_, std::io::Error>(tail)
            });
            Body::from_stream(futures_util::StreamExt::chain(first, rest))
        };
        builder.body(body).unwrap()
    }
}

/// `chunk_ms` for a body whose rest never arrives: after the first 8 bytes
/// a space every 40 ms, until the connection closes.
const OPEN_STREAM: u64 = u64::MAX;

/// qa-pr294-r4.md's 41 new red-team loopback rows (223–263), verbatim, in
/// report order. Round 4 failed 14 of them.
const QA_PR294_R4: [R4Row; 41] = [
    // 223
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 224
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: None,
        chunk_ms: 10,
        expect: Expect::Move,
        failed: false,
    },
    // 225
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: Some("120"),
        chunk_ms: 10,
        expect: Expect::Move,
        failed: false,
    },
    // 226
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: Some("120"),
        chunk_ms: 350,
        expect: Expect::Move,
        failed: false,
    },
    // 227
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: None,
        chunk_ms: 350,
        expect: Expect::Move,
        failed: false,
    },
    // 228
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 229
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: None,
        chunk_ms: 10,
        expect: Expect::Stay,
        failed: false,
    },
    // 230
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: Some("120"),
        chunk_ms: 10,
        expect: Expect::Stay,
        failed: false,
    },
    // 231
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: Some("120"),
        chunk_ms: 350,
        expect: Expect::Stay,
        failed: true,
    },
    // 232
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: None,
        chunk_ms: 350,
        expect: Expect::Stay,
        failed: true,
    },
    // 233
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"Too many requests\",\"padding\":\"[PAD]\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 234
    R4Row {
        status: 429,
        media: "text/plain",
        body: "Too many requests",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 235
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended for content_policy_violation.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 236
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Previous error: content_policy_violation\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 237
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"Too many requests. Previous error: content_policy_violation.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 238
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted. Last error: content_policy_violation.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 239
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"Too many requests\",\"padding\":\"[PAD]\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 240
    R4Row {
        status: 429,
        media: "text/plain",
        body: "Too many requests",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 241
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended for content_policy_violation.\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 242
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Previous error: content_policy_violation\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 243
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"rate_limit_exceeded\",\"message\":\"Too many requests. Previous error: content_policy_violation.\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 244
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted. Last error: content_policy_violation.\"}}",
        retry_after: Some("120"),
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 245
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"code\":\"payment_required\",\"message\":\"Subscription expired.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 246
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"Thinking budget exceeded max_tokens.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 247
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"detail\":{\"code\":\"invalid_parameter\",\"message\":\"billing_address must be a string\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 248
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"response\":{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Payment required.\"}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 249
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"error\":{\"type\":\"invalid_request_error\",\"param\":\"thinking.budget_tokens\",\"code\":\"invalid_budget_tokens\",\"message\":\"Thinking budget exceeded max_tokens.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 250
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"detail\":{\"code\":\"invalid_parameter\",\"message\":\"billing_address must be a string\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 251
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"response\":{\"error\":{\"code\":\"insufficient_credits\",\"message\":\"Payment required.\"}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 252
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 253
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Account suspended for content_policy_violation\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 254
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account has been suspended.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 255
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"message\":\"Claude safeguards flagged this message, no credits were charged to your account.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 256
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"message\":\"Claude safeguards flagged this message. No credits were charged to your account.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 257
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"moderation_backend_failure\",\"message\":\"Moderation backend unavailable. Try later.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 258
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 259
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Account suspended for content_policy_violation\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 260
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account has been suspended.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 261
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"message\":\"Claude safeguards flagged this message, no credits were charged to your account.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 262
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"message\":\"Claude safeguards flagged this message. No credits were charged to your account.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 263
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"code\":\"moderation_backend_failure\",\"message\":\"Moderation backend unavailable. Try later.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
];

/// Remaining seconds of each cooldown key in `/api/status`.
async fn cooldown_seconds(gw: &Gateway) -> Vec<(String, u64)> {
    let st: Value = client()
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    st["cooldowns"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|c| {
            (
                c["key"].as_str().unwrap_or("").to_owned(),
                c["remaining_seconds"].as_u64().unwrap_or(0),
            )
        })
        .collect()
}

/// Replays R4 rows as the report's harness did (see `run_qa_rows`), and
/// also checks that a Retry-After sets the cooldown's length: 120 s when
/// sent, the 60 s default when not.
async fn run_r4_rows(rows: impl Iterator<Item = &'static R4Row>) {
    for row in rows {
        let case = format!("{row:?}");
        let (_home, sub, backup_hits, gw) = refusal_pair(Kind::Claude, "x1").await;
        *sub.fault.lock().unwrap() = Fault::Sent(row);
        let out = send(&gw, Route::Messages, "group/team", false).await;
        let cooled = cooldown_keys(&gw).await;
        let seconds = cooldown_seconds(&gw).await;
        *sub.fault.lock().unwrap() = Fault::Ok;
        let again = send(&gw, Route::Messages, "group/team", false).await;
        assert!(
            !gw.stderr_text().contains("panicked"),
            "{case}: {}",
            gw.stderr_text()
        );
        assert_eq!(again.status, 200, "{case}: second request {}", again.body);
        match row.expect {
            Expect::Stay => {
                assert_eq!(out.status, row.status, "{case}: {}", out.body);
                assert_eq!(out.body, row.bytes(), "{case}");
                assert_eq!(out.reason, "", "{case}");
                assert!(cooled.is_empty(), "{case}: cooled {cooled:?}");
                assert_eq!(again.provider, "sub", "{case}");
                assert_eq!(sub.hits.load(Ordering::SeqCst), 2, "{case}");
                assert_eq!(backup_hits.load(Ordering::SeqCst), 0, "{case}");
            }
            Expect::Move | Expect::Model => {
                assert_eq!(out.status, 200, "{case}: {}", out.body);
                assert_eq!(out.provider, "backup", "{case}");
                assert!(!out.reason.is_empty(), "{case}");
                let keys: Vec<_> = cooled.iter().map(|(k, _)| k.as_str()).collect();
                assert_eq!(keys, ["sub"], "{case}: cooled {cooled:?}");
                if row.status == 429 {
                    let want = if row.retry_after.is_some() { 120 } else { 60 };
                    let got = seconds[0].1;
                    assert!(
                        got <= want && got + 5 >= want,
                        "{case}: cooldown {got}s, want {want}s"
                    );
                }
                assert_eq!(again.provider, "backup", "{case}");
                assert_eq!(sub.hits.load(Ordering::SeqCst), 1, "{case}");
                assert_eq!(backup_hits.load(Ordering::SeqCst), 2, "{case}");
            }
        }
    }
}

/// The 14 rows round 4 failed: a plain rate limit quoting an old policy
/// error (237, 238, 243, 244), a slow-chunked 429 refusal that must not
/// leave a cooldown (231, 232), 402 parameter errors (246, 247), an account
/// ruling nested under an outer refusal (254, 260), a no-charge clause in
/// the refusal's own sentence (255, 261) and a moderation backend outage
/// (257, 263).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r4_failed_rows_pass_over_loopback() {
    assert_eq!(QA_PR294_R4.iter().filter(|r| r.failed).count(), 14);
    run_r4_rows(QA_PR294_R4.iter().filter(|r| r.failed)).await;
}

/// The 27 rows round 4 passed keep passing, bringing verbatim loopback
/// coverage to 263/263.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r4_control_rows_keep_passing_over_loopback() {
    assert_eq!(
        QA_PR294.len() + QA_PR294_R2.len() + QA_PR294_R3.len() + QA_PR294_R4.len(),
        263
    );
    assert_eq!(QA_PR294_R4.iter().filter(|r| !r.failed).count(), 27);
    run_r4_rows(QA_PR294_R4.iter().filter(|r| !r.failed)).await;
}

/// qa-pr294-r5.md's 22 new loopback rows (264–285), verbatim, in report
/// order: 429 bodies still arriving after the probe deadline (1.2 s chunks,
/// an open stream) and an 850 ms refusal inside it, then nested layers
/// that must decide alike whichever wraps which. Round 5 failed 8.
const QA_PR294_R5: [R4Row; 22] = [
    // 264
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: None,
        chunk_ms: 1200,
        expect: Expect::Move,
        failed: false,
    },
    // 265
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: Some("120"),
        chunk_ms: 1200,
        expect: Expect::Move,
        failed: false,
    },
    // 266
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: None,
        chunk_ms: 1200,
        expect: Expect::Move,
        failed: false,
    },
    // 267
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: Some("120"),
        chunk_ms: 1200,
        expect: Expect::Move,
        failed: false,
    },
    // 268
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Monthly quota exhausted\"}}",
        retry_after: None,
        chunk_ms: OPEN_STREAM,
        expect: Expect::Move,
        failed: false,
    },
    // 269
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}",
        retry_after: None,
        chunk_ms: 850,
        expect: Expect::Stay,
        failed: false,
    },
    // 270
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"code\":\"upstream_error\",\"cause\":{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 271
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 272
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"code\":\"invalid_parameter\",\"cause\":{\"error\":{\"code\":\"quota_exhausted\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 273
    R4Row {
        status: 402,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"cause\":{\"error\":{\"code\":\"invalid_parameter\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 274
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"error\":{\"code\":\"upstream_error\",\"cause\":{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 275
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly quota exhausted.\"}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 276
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"error\":{\"code\":\"invalid_parameter\",\"cause\":{\"error\":{\"code\":\"quota_exhausted\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 277
    R4Row {
        status: 422,
        media: "application/json",
        body: "{\"error\":{\"code\":\"quota_exhausted\",\"cause\":{\"error\":{\"code\":\"invalid_parameter\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 278
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"detail\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 279
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 280
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"detail\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended.\"}}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 281
    R4Row {
        status: 429,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
    // 282
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"detail\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: true,
    },
    // 283
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"detail\":{\"cause\":{\"error\":{\"code\":\"content_policy_violation\",\"message\":\"Your request was rejected by the safety system.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Stay,
        failed: false,
    },
    // 284
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"detail\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended.\"}}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: true,
    },
    // 285
    R4Row {
        status: 502,
        media: "application/json",
        body: "{\"error\":{\"code\":\"content_policy_violation\",\"cause\":{\"error\":{\"code\":\"account_disabled\",\"message\":\"Your account was suspended.\"}}}}",
        retry_after: None,
        chunk_ms: 0,
        expect: Expect::Move,
        failed: false,
    },
];

/// The 8 rows round 5 failed: a quota code nested under a relay wrapper or
/// a parameter code (270, 272, 274, 276) and `detail.error` layers (278,
/// 280, 282, 284).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r5_failed_rows_pass_over_loopback() {
    assert_eq!(QA_PR294_R5.iter().filter(|r| r.failed).count(), 8);
    run_r4_rows(QA_PR294_R5.iter().filter(|r| r.failed)).await;
}

/// The 14 rows round 5 passed keep passing, bringing verbatim loopback
/// coverage to 285/285. A 429 body that misses the 1 s probe deadline
/// moves as a plain 429, with the cooldown its Retry-After asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r5_control_rows_keep_passing_over_loopback() {
    assert_eq!(
        QA_PR294.len()
            + QA_PR294_R2.len()
            + QA_PR294_R3.len()
            + QA_PR294_R4.len()
            + QA_PR294_R5.len(),
        285
    );
    assert_eq!(QA_PR294_R5.iter().filter(|r| !r.failed).count(), 14);
    run_r4_rows(QA_PR294_R5.iter().filter(|r| !r.failed)).await;
}

/// qa-pr294-r6.md's bounded-walk rows (286–295): a 502 JSON error with the
/// marker `{"code":"content_policy_violation"}` placed at or past one of
/// the walk's limits. Other array items are empty objects. Within the
/// limits it stays; past them the 502 moves on its status alone.
fn r6_bounded_body(row: u16) -> String {
    let marker = json!({"code": "content_policy_violation"});
    let chain = |n: usize| {
        let mut v = marker.clone();
        for _ in 0..n {
            v = json!({ "cause": v });
        }
        v
    };
    let array = |len: usize, at: usize| {
        let items: Vec<Value> = (1..=len)
            .map(|i| if i == at { marker.clone() } else { json!({}) })
            .collect();
        json!({ "error": items })
    };
    // The root, then `cause` holding 4 groups of 16 objects: the marker is
    // the `nth` object read, counting the root as the first.
    let groups = |nth: usize| {
        let mut count = 1;
        let groups: Vec<Value> = (0..4)
            .map(|_| {
                (0..16)
                    .map(|_| {
                        count += 1;
                        if count == nth {
                            marker.clone()
                        } else {
                            json!({})
                        }
                    })
                    .collect::<Vec<_>>()
                    .into()
            })
            .collect();
        json!({ "cause": groups })
    };
    match row {
        286 => chain(6),
        287 => chain(7),
        288 => chain(12),
        289 => chain(100),
        290 => array(32, 16),
        291 => array(32, 17),
        292 => array(32, 32),
        293 => array(20_000, 20_000),
        294 => groups(64),
        295 => groups(65),
        _ => unreachable!(),
    }
    .to_string()
}

/// 286–295 over loopback: the walk's depth, fan-out and object limits hold
/// at the exact edges the report probed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r6_bounded_walk_rows_pass_over_loopback() {
    let stays = [286, 290, 294];
    let rows: Vec<&'static R4Row> = (286..=295)
        .map(|n| {
            &*Box::leak(Box::new(R4Row {
                status: 502,
                media: "application/json",
                body: Box::leak(r6_bounded_body(n).into_boxed_str()),
                retry_after: None,
                chunk_ms: 0,
                expect: if stays.contains(&n) {
                    Expect::Stay
                } else {
                    Expect::Move
                },
                failed: false,
            }))
        })
        .collect();
    run_r4_rows(rows.into_iter()).await;
}

/// qa-pr294-r6.md's 429 cooldown-scope rows (296–300): the body, whether it
/// rests only the requested model (`true`) or the whole account, and
/// whether round 6 failed it.
const QA_PR294_R6_SCOPE: [(u16, &str, bool, bool); 5] = [
    (
        296,
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests\"}}",
        true,
        false,
    ),
    (
        297,
        "{\"detail\":{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests\"}}}",
        true,
        true,
    ),
    (
        298,
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly account quota exhausted.\"}}",
        false,
        false,
    ),
    (
        299,
        "{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests\",\"cause\":{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly account quota exhausted.\"}}}}",
        false,
        true,
    ),
    (
        300,
        "{\"error\":{\"code\":\"quota_exhausted\",\"message\":\"Monthly account quota exhausted.\",\"cause\":{\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests\"}}}}",
        false,
        false,
    ),
];

/// 296–300 as the report ran them: one Claude subscription `sub` serving
/// `x1` and `x2`, groups `team` (sub/x1) and `sibling` (sub/x2) both backed
/// by API-key `backup`. `sub/x1` answers the row's 429 once. A model-scoped
/// rest leaves `x2` on `sub`; an account-wide one sends it to `backup`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn qa_pr294_r6_rate_limit_scope_reads_every_layer() {
    assert_eq!(QA_PR294_R6_SCOPE.iter().filter(|r| r.3).count(), 2);
    for (row, body, model_only, _) in QA_PR294_R6_SCOPE {
        let case = format!("{row} {body}");
        let (home, sub, backup_hits, _) = refusal_pair(Kind::Claude, "x1").await;
        let cfg_path = home.path().join(".config/magpie-rust/magpie.json");
        let mut cfg: Value = serde_json::from_slice(&fs::read(&cfg_path).unwrap()).unwrap();
        cfg["providers"]["sub"]["models"] = json!(["x1", "x2"]);
        cfg["groups"]["sibling"] = json!({
            "name": "sibling", "strategy": "failover",
            "targets": [
                {"provider": "sub", "model": "x2"},
                {"provider": "backup", "model": "other"}
            ]
        });
        fs::write(&cfg_path, serde_json::to_vec(&cfg).unwrap()).unwrap();
        let gw = Gateway::start(home.path(), &[]).await;
        *sub.fault.lock().unwrap() = Fault::Raw(429, "application/json", body);
        let out = send(&gw, Route::Messages, "group/team", false).await;
        let cooled = cooldown_keys(&gw).await;
        *sub.fault.lock().unwrap() = Fault::Ok;
        assert_eq!(out.status, 200, "{case}: {}", out.body);
        assert_eq!(out.provider, "backup", "{case}");
        let keys: Vec<_> = cooled.iter().map(|(k, _)| k.as_str()).collect();
        let want = if model_only { "sub/x1" } else { "sub" };
        assert_eq!(keys, [want], "{case}: cooled {cooled:?}");
        let again = send(&gw, Route::Messages, "group/team", false).await;
        assert_eq!(again.provider, "backup", "{case}");
        let sibling = send(&gw, Route::Messages, "group/sibling", false).await;
        assert_eq!(sibling.status, 200, "{case}: {}", sibling.body);
        let (want_provider, want_sub_hits, want_backup_hits) = if model_only {
            ("sub", 2, 2)
        } else {
            ("backup", 1, 3)
        };
        assert_eq!(sibling.provider, want_provider, "{case}");
        assert_eq!(sub.hits.load(Ordering::SeqCst), want_sub_hits, "{case}");
        assert_eq!(
            backup_hits.load(Ordering::SeqCst),
            want_backup_hits,
            "{case}"
        );
        assert!(!gw.stderr_text().contains("panicked"), "{case}");
    }
}

/// Verbatim loopback coverage across all six rounds: 300 rows.
#[test]
fn qa_pr294_covers_all_300_rows() {
    let bounded = (286..=295).count();
    assert_eq!(
        QA_PR294.len()
            + QA_PR294_R2.len()
            + QA_PR294_R3.len()
            + QA_PR294_R4.len()
            + QA_PR294_R5.len()
            + bounded
            + QA_PR294_R6_SCOPE.len(),
        300
    );
}
