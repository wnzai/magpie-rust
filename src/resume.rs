//! Mid-reply stream resume for same-protocol SSE passthrough (yetone/magpie#11931).
//!
//! When an upstream stream is cut after the client already received part of
//! the reply, the gateway can ask again with what the client has sent back as
//! the assistant's partial answer, and splice only the new part into the
//! client's stream. The first retry goes to the same provider, the second to
//! the next same-protocol member of the routing group. If every retry fails,
//! or the reply can't go on (a tool call already started), the client gets a
//! protocol-specific error event with code `upstream_stream_cut` before the
//! stream ends, instead of a bare connection cut.
//!
//! Resume is opt-in (`--stream-resume`). The terminal error event is always
//! sent for passthrough Chat Completions, Messages and Responses streams.

use crate::{sse, usage::Chunk};
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use reqwest::Url;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    io,
    pin::Pin,
    time::Duration,
};

/// The user turn appended after the partial answer for Chat and Responses
/// upstreams, which don't continue a trailing assistant message natively.
pub const CONTINUE_TEXT: &str = "Your previous reply was cut off by a network error. Continue exactly where it stopped. Do not repeat anything already written and do not add any preamble.";

const STREAM_CUT_CODE: &str = "upstream_stream_cut";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Proto {
    Chat,
    Messages,
    Responses,
}

impl Proto {
    pub fn from_sse(mode: sse::Mode) -> Option<Self> {
        match mode {
            sse::Mode::ChatCompletions => Some(Self::Chat),
            sse::Mode::Messages => Some(Self::Messages),
            sse::Mode::Responses => Some(Self::Responses),
            sse::Mode::Default => None,
        }
    }

    fn sse_mode(self) -> sse::Mode {
        match self {
            Self::Chat => sse::Mode::ChatCompletions,
            Self::Messages => sse::Mode::Messages,
            Self::Responses => sse::Mode::Responses,
        }
    }
}

/// One upstream a cut reply may be continued on.
#[derive(Clone)]
pub struct Target {
    pub label: String,
    pub url: Url,
    pub headers: reqwest::header::HeaderMap,
    pub body: Bytes,
}

/// How a cut reply may be resumed: the targets in the order they are tried.
pub struct Plan {
    pub client: reqwest::Client,
    pub targets: Vec<Target>,
    pub header_timeout: Duration,
    pub idle_timeout: Duration,
}

type ChunkStream = Pin<Box<dyn Stream<Item = io::Result<Chunk>> + Send>>;

/// Wraps a validated passthrough SSE stream. Without a plan it only adds the
/// terminal error event on a cut; with one it also tries to resume.
pub fn stream(
    first: impl Stream<Item = io::Result<Chunk>> + Send + 'static,
    proto: Proto,
    plan: Option<Plan>,
) -> impl Stream<Item = io::Result<Chunk>> + Send + 'static {
    async_stream::stream! {
        let mut view = View::new(proto);
        let mut current: ChunkStream = Box::pin(first);
        let (client, header_timeout, idle_timeout, mut targets) = match plan {
            Some(p) => (Some(p.client), p.header_timeout, p.idle_timeout, VecDeque::from(p.targets)),
            None => (None, Duration::ZERO, Duration::ZERO, VecDeque::new()),
        };
        loop {
            // An upstream error event in the stream ends the reply the same
            // way a broken connection does. When it can be resumed, hold it
            // back and try; if that fails, the client gets it unchanged.
            let mut held_error: Option<Chunk> = None;
            let err = match current.next().await {
                Some(Ok(chunk)) => {
                    if client.is_some()
                        && !targets.is_empty()
                        && view.can_resume()
                        && is_error_event(proto, &chunk.bytes)
                    {
                        held_error = Some(chunk);
                        io::Error::other("upstream_error_event")
                    } else {
                        if let Some(chunk) = view.pass(chunk) {
                            yield Ok(chunk);
                        }
                        continue;
                    }
                }
                None => return,
                Some(Err(err)) => err,
            };
            let reason = err.to_string();
            let mut resumed = false;
            if let Some(client) = client.as_ref().filter(|_| resumable(&reason) && view.can_resume()) {
                while let Some(target) = targets.pop_front() {
                    let Some(body) = view.continuation_body(&target.body) else { break };
                    match open(client, &target, body, proto, header_timeout, idle_timeout).await {
                        Ok(next) => {
                            crate::paths::write_stderr_line(json!({
                                "event": "stream_resume",
                                "provider": target.label,
                                "reason": reason,
                                "delivered_text_chars": view.text.chars().count(),
                            }));
                            for chunk in view.begin_resume() {
                                yield Ok(chunk);
                            }
                            current = next;
                            resumed = true;
                            break;
                        }
                        Err(why) => {
                            crate::paths::write_stderr_line(json!({
                                "event": "stream_resume_failed",
                                "provider": target.label,
                                "reason": why,
                            }));
                        }
                    }
                }
            }
            if resumed {
                continue;
            }
            if let Some(chunk) = held_error {
                yield Ok(chunk);
                return;
            }
            yield Ok(Chunk::from(error_event(proto, &reason, view.tools)));
            yield Err(err);
            return;
        }
    }
}

/// A cut the stream can go on from: transport errors, idle timeouts and
/// truncated streams. Protocol violations and size limits end the reply.
fn resumable(reason: &str) -> bool {
    !matches!(
        reason,
        "sse_event_too_large"
            | "sse_buffer_budget_exceeded"
            | "upstream_decompression_budget_exceeded"
            | "responses_lifecycle_error"
            | "invalid_responses_sse"
            | "empty_tool_calls"
    ) && !reason.contains("tool")
}

/// An SSE event that reports an upstream error inside a 200 stream.
fn is_error_event(proto: Proto, bytes: &[u8]) -> bool {
    let Some(ev) = parse(bytes) else {
        return false;
    };
    match proto {
        Proto::Chat => ev.data.get("error").is_some_and(|e| !e.is_null()),
        Proto::Messages => ev.data["type"] == "error" || ev.name.as_deref() == Some("error"),
        Proto::Responses => matches!(ev.data["type"].as_str(), Some("error" | "response.failed")),
    }
}

fn error_event(proto: Proto, reason: &str, tools: bool) -> Bytes {
    let why = if tools {
        "a tool call had already started, so the reply cannot be resumed"
    } else {
        "the partial reply could not be resumed"
    };
    let message = format!(
        "{STREAM_CUT_CODE}: the upstream stream was cut off after the reply started ({reason}); {why}. Send the request again."
    );
    let data = match proto {
        Proto::Chat => {
            json!({"error": {"message": message, "type": "server_error", "code": STREAM_CUT_CODE}})
        }
        Proto::Messages => {
            json!({"type": "error", "error": {"type": "api_error", "message": message}})
        }
        Proto::Responses => {
            json!({"type": "error", "code": STREAM_CUT_CODE, "message": message, "param": null})
        }
    };
    let text = match proto {
        Proto::Chat => format!("data: {data}\n\n"),
        _ => format!("event: error\ndata: {data}\n\n"),
    };
    Bytes::from(text)
}

async fn open(
    client: &reqwest::Client,
    target: &Target,
    body: Bytes,
    proto: Proto,
    header_timeout: Duration,
    idle_timeout: Duration,
) -> Result<ChunkStream, String> {
    let req = client
        .post(target.url.clone())
        .headers(target.headers.clone())
        .body(body)
        .send();
    let mut resp = match tokio::time::timeout(header_timeout, req).await {
        Ok(Ok(resp)) => resp,
        Ok(Err(e)) if e.is_connect() => return Err("upstream_connect_failed".into()),
        Ok(Err(_)) => return Err("upstream_request_failed".into()),
        Err(_) => return Err("header_timeout".into()),
    };
    if !resp.status().is_success() {
        return Err(format!("http_{}", resp.status().as_u16()));
    }
    let is_sse = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.trim()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
        });
    if !is_sse {
        return Err("not_event_stream".into());
    }
    let decoding =
        crate::decompress::prepare(resp.headers_mut(), false, true).map_err(|e| e.to_owned())?;
    let events = sse::validated_with_key(
        crate::upstream_key(&target.headers),
        decoding.stream(
            resp,
            idle_timeout,
            Some(crate::decompress::MAX_SSE_DECOMPRESSED_BYTES),
        ),
        proto.sse_mode(),
        |_| {},
    );
    Ok(Box::pin(events))
}

/// One SSE event split into its name and JSON data.
struct Event {
    name: Option<String>,
    data: Value,
}

fn parse(bytes: &[u8]) -> Option<Event> {
    let s = std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}');
    let mut name = None;
    let mut data = String::new();
    let mut has_data = false;
    for line in s.split(['\r', '\n']) {
        if let Some(v) = line.strip_prefix("event:") {
            name = Some(v.strip_prefix(' ').unwrap_or(v).to_owned());
        } else if let Some(v) = line.strip_prefix("data:") {
            if has_data {
                data.push('\n');
            }
            data.push_str(v.strip_prefix(' ').unwrap_or(v));
            has_data = true;
        }
    }
    if !has_data {
        return None;
    }
    Some(Event {
        name,
        data: serde_json::from_str(&data).ok()?,
    })
}

fn encode(name: Option<&str>, data: &Value) -> Bytes {
    match name {
        Some(n) => Bytes::from(format!("event: {n}\ndata: {data}\n\n")),
        None => Bytes::from(format!("data: {data}\n\n")),
    }
}

#[derive(Default)]
struct OpenItem {
    item: Value,
    text: String,
    summary: String,
    part_open: bool,
}

/// What the client has seen of the reply, and how a continuation's events
/// map onto it.
struct View {
    proto: Proto,
    /// Text the client has (all answer text, across blocks or items).
    text: String,
    /// A tool call was started: its arguments can't be prefilled.
    tools: bool,
    /// The reply ended normally (no resume needed).
    terminated: bool,
    id: Option<String>,
    // Messages
    open_block: Option<u64>,
    next_block: u64,
    // Responses
    open_items: BTreeMap<u64, OpenItem>,
    done_items: Vec<Value>,
    next_output: u64,
    last_seq: Option<u64>,
    // Continuation
    resuming: bool,
    index_map: HashMap<u64, u64>,
    dropped: HashSet<u64>,
    echo: String,
    seen: String,
}

impl View {
    fn new(proto: Proto) -> Self {
        Self {
            proto,
            text: String::new(),
            tools: false,
            terminated: false,
            id: None,
            open_block: None,
            next_block: 0,
            open_items: BTreeMap::new(),
            done_items: Vec::new(),
            next_output: 0,
            last_seq: None,
            resuming: false,
            index_map: HashMap::new(),
            dropped: HashSet::new(),
            echo: String::new(),
            seen: String::new(),
        }
    }

    fn can_resume(&self) -> bool {
        !self.tools && !self.terminated
    }

    /// Passes one event to the client: as-is for the first stream, mapped
    /// onto the client's view for a continuation.
    fn pass(&mut self, mut chunk: Chunk) -> Option<Chunk> {
        let Some(ev) = parse(&chunk.bytes) else {
            if chunk.bytes.as_ref().windows(6).any(|w| w == b"[DONE]") {
                self.terminated = true;
            }
            return Some(chunk);
        };
        if !self.resuming {
            self.observe(&ev);
            return Some(chunk);
        }
        let mapped = self.map(ev)?;
        self.observe(&mapped);
        if self.proto == Proto::Responses
            && matches!(
                mapped.data["type"].as_str(),
                Some("response.completed" | "response.incomplete")
            )
        {
            chunk.completed_response = mapped.data.get("response").cloned();
        }
        chunk.parsed = None;
        chunk.bytes = encode(mapped.name.as_deref(), &mapped.data);
        Some(chunk)
    }

    fn observe(&mut self, ev: &Event) {
        let d = &ev.data;
        match self.proto {
            Proto::Chat => {
                if let Some(id) = d["id"].as_str() {
                    self.id.get_or_insert_with(|| id.to_owned());
                }
                for choice in d["choices"].as_array().into_iter().flatten() {
                    if let Some(t) = choice["delta"]["content"].as_str() {
                        self.text.push_str(t);
                    }
                    if choice["delta"]
                        .get("tool_calls")
                        .is_some_and(|v| !v.is_null())
                        || choice["delta"]
                            .get("function_call")
                            .is_some_and(|v| !v.is_null())
                    {
                        self.tools = true;
                    }
                }
                if d.get("error").is_some() {
                    self.terminated = true;
                }
            }
            Proto::Messages => match d["type"].as_str().unwrap_or_default() {
                "message_start" => {
                    if let Some(id) = d["message"]["id"].as_str() {
                        self.id.get_or_insert_with(|| id.to_owned());
                    }
                }
                "content_block_start" => {
                    let idx = d["index"].as_u64().unwrap_or(self.next_block);
                    self.open_block = Some(idx);
                    self.next_block = self.next_block.max(idx + 1);
                    if matches!(
                        d["content_block"]["type"].as_str(),
                        Some("tool_use" | "server_tool_use")
                    ) {
                        self.tools = true;
                    }
                }
                "content_block_delta" => match d["delta"]["type"].as_str() {
                    Some("text_delta") => {
                        if let Some(t) = d["delta"]["text"].as_str() {
                            self.text.push_str(t);
                        }
                    }
                    Some("input_json_delta") => self.tools = true,
                    _ => {}
                },
                "content_block_stop" => self.open_block = None,
                "message_stop" | "error" => self.terminated = true,
                _ => {}
            },
            Proto::Responses => {
                if let Some(seq) = d["sequence_number"].as_u64() {
                    self.last_seq = Some(self.last_seq.map_or(seq, |s| s.max(seq)));
                }
                let idx = d["output_index"].as_u64();
                match d["type"].as_str().unwrap_or_default() {
                    "response.created" => {
                        if let Some(id) = d["response"]["id"].as_str() {
                            self.id.get_or_insert_with(|| id.to_owned());
                        }
                    }
                    "response.output_item.added" => {
                        let idx = idx.unwrap_or(self.next_output);
                        self.next_output = self.next_output.max(idx + 1);
                        if matches!(
                            d["item"]["type"].as_str(),
                            Some("function_call" | "custom_tool_call")
                        ) || d["item"]["type"]
                            .as_str()
                            .is_some_and(|t| t.ends_with("_call") && t != "web_search_call")
                        {
                            self.tools = true;
                        }
                        self.open_items.insert(
                            idx,
                            OpenItem {
                                item: d["item"].clone(),
                                ..OpenItem::default()
                            },
                        );
                    }
                    "response.content_part.added" => {
                        if let Some(o) = idx.and_then(|i| self.open_items.get_mut(&i)) {
                            o.part_open = true;
                        }
                    }
                    "response.output_text.delta" => {
                        if let Some(t) = d["delta"].as_str() {
                            self.text.push_str(t);
                            if let Some(o) = idx.and_then(|i| self.open_items.get_mut(&i)) {
                                o.text.push_str(t);
                            }
                        }
                    }
                    "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                        if let (Some(t), Some(o)) = (
                            d["delta"].as_str(),
                            idx.and_then(|i| self.open_items.get_mut(&i)),
                        ) {
                            o.summary.push_str(t);
                        }
                    }
                    "response.output_item.done" => {
                        if let Some(i) = idx {
                            self.open_items.remove(&i);
                        }
                        self.done_items.push(d["item"].clone());
                    }
                    "response.completed"
                    | "response.incomplete"
                    | "response.failed"
                    | "response.cancelled"
                    | "error" => self.terminated = true,
                    _ => {}
                }
            }
        }
    }

    /// Readies the view for a continuation stream and returns the events that
    /// close what the client has open, so the continuation's own blocks or
    /// items follow cleanly.
    fn begin_resume(&mut self) -> Vec<Chunk> {
        self.resuming = true;
        self.index_map.clear();
        self.dropped.clear();
        self.echo = prefill_text(&self.text).to_owned();
        self.seen.clear();
        let mut out = Vec::new();
        match self.proto {
            Proto::Chat => {}
            Proto::Messages => {
                if let Some(idx) = self.open_block.take() {
                    out.push(Chunk::from(encode(
                        Some("content_block_stop"),
                        &json!({"type": "content_block_stop", "index": idx}),
                    )));
                }
            }
            Proto::Responses => {
                for (idx, open) in std::mem::take(&mut self.open_items) {
                    let mut item = open.item;
                    let item_id = item["id"].clone();
                    match item["type"].as_str() {
                        Some("message") => {
                            let part = json!({"type": "output_text", "text": open.text, "annotations": []});
                            if open.part_open {
                                let seq = self.next_seq();
                                out.push(Chunk::from(encode(
                                    Some("response.output_text.done"),
                                    &with_seq(json!({"type": "response.output_text.done", "output_index": idx, "item_id": item_id, "content_index": 0, "text": open.text}), seq),
                                )));
                                let seq = self.next_seq();
                                out.push(Chunk::from(encode(
                                    Some("response.content_part.done"),
                                    &with_seq(json!({"type": "response.content_part.done", "output_index": idx, "item_id": item_id, "content_index": 0, "part": part}), seq),
                                )));
                            }
                            item["content"] = json!([part]);
                        }
                        Some("reasoning") if !open.summary.is_empty() => {
                            item["summary"] =
                                json!([{"type": "summary_text", "text": open.summary}]);
                        }
                        _ => {}
                    }
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("status".into(), json!("completed"));
                    }
                    let seq = self.next_seq();
                    out.push(Chunk::from(encode(
                        Some("response.output_item.done"),
                        &with_seq(
                            json!({"type": "response.output_item.done", "output_index": idx, "item": item}),
                            seq,
                        ),
                    )));
                    self.done_items.push(item);
                }
            }
        }
        out
    }

    fn next_seq(&mut self) -> Option<u64> {
        let next = self.last_seq.map(|s| s + 1)?;
        self.last_seq = Some(next);
        Some(next)
    }

    /// Maps one continuation event onto the client's stream, or drops it.
    fn map(&mut self, mut ev: Event) -> Option<Event> {
        match self.proto {
            Proto::Chat => {
                if let Some(id) = &self.id
                    && ev.data.get("id").is_some()
                {
                    ev.data["id"] = json!(id);
                }
                let mut keep = ev.data.get("usage").is_some_and(|u| !u.is_null())
                    || ev.data.get("error").is_some();
                if let Some(choices) = ev.data["choices"].as_array_mut() {
                    for choice in choices.iter_mut() {
                        if !choice["finish_reason"].is_null() {
                            keep = true;
                        }
                        let Some(delta) = choice.get_mut("delta").and_then(Value::as_object_mut)
                        else {
                            continue;
                        };
                        delta.remove("role");
                        delta.remove("reasoning_content");
                        delta.remove("reasoning");
                        if let Some(t) = delta.get("content").and_then(Value::as_str) {
                            let t = self.unecho(t);
                            if t.is_empty() {
                                delta.remove("content");
                            } else {
                                delta.insert("content".into(), json!(t));
                            }
                        }
                        if delta.values().any(|v| !v.is_null()) {
                            keep = true;
                        }
                    }
                }
                keep.then_some(ev)
            }
            Proto::Messages => {
                let d = &mut ev.data;
                match d["type"].as_str().unwrap_or_default() {
                    "message_start" => None,
                    "content_block_start" => {
                        let idx = d["index"].as_u64()?;
                        if matches!(
                            d["content_block"]["type"].as_str(),
                            Some("thinking" | "redacted_thinking")
                        ) {
                            self.dropped.insert(idx);
                            return None;
                        }
                        let to = self.next_block;
                        self.index_map.insert(idx, to);
                        d["index"] = json!(to);
                        Some(ev)
                    }
                    "content_block_delta" | "content_block_stop" => {
                        let idx = d["index"].as_u64()?;
                        if self.dropped.contains(&idx) {
                            return None;
                        }
                        let to = *self.index_map.get(&idx)?;
                        d["index"] = json!(to);
                        if d["delta"]["type"] == "text_delta" {
                            let t = self.unecho(d["delta"]["text"].as_str().unwrap_or_default());
                            if t.is_empty() {
                                return None;
                            }
                            ev.data["delta"]["text"] = json!(t);
                        }
                        Some(ev)
                    }
                    _ => Some(ev),
                }
            }
            Proto::Responses => {
                let kind = ev.data["type"].as_str().unwrap_or_default().to_owned();
                if matches!(
                    kind.as_str(),
                    "response.created" | "response.in_progress" | "response.queued"
                ) {
                    return None;
                }
                if let Some(idx) = ev.data["output_index"].as_u64() {
                    if kind == "response.output_item.added" {
                        if ev.data["item"]["type"] == "reasoning" {
                            self.dropped.insert(idx);
                            return None;
                        }
                        let to = self.next_output;
                        self.index_map.insert(idx, to);
                    }
                    if self.dropped.contains(&idx) {
                        return None;
                    }
                    let to = *self.index_map.get(&idx)?;
                    ev.data["output_index"] = json!(to);
                    let acc = self
                        .open_items
                        .get(&to)
                        .map(|o| o.text.clone())
                        .unwrap_or_default();
                    match kind.as_str() {
                        "response.output_text.delta" => {
                            let t = self.unecho(ev.data["delta"].as_str().unwrap_or_default());
                            if t.is_empty() {
                                return None;
                            }
                            ev.data["delta"] = json!(t);
                        }
                        "response.output_text.done" => ev.data["text"] = json!(acc),
                        "response.content_part.done"
                            if ev.data["part"]["type"] == "output_text" =>
                        {
                            ev.data["part"]["text"] = json!(acc)
                        }
                        "response.output_item.done" if ev.data["item"]["type"] == "message" => {
                            ev.data["item"]["content"] =
                                json!([{"type": "output_text", "text": acc, "annotations": []}]);
                        }
                        _ => {}
                    }
                }
                if matches!(
                    kind.as_str(),
                    "response.completed"
                        | "response.incomplete"
                        | "response.failed"
                        | "response.cancelled"
                ) && let Some(resp) = ev.data.get_mut("response").and_then(Value::as_object_mut)
                {
                    if let Some(id) = &self.id {
                        resp.insert("id".into(), json!(id));
                    }
                    let mut output = self.done_items.clone();
                    // Items still open at the end are closed as the client saw them.
                    output.extend(self.open_items.values().map(|o| o.item.clone()));
                    resp.insert("output".into(), Value::Array(output));
                }
                if ev.data.get("sequence_number").is_some()
                    && let Some(seq) = self.next_seq()
                {
                    ev.data["sequence_number"] = json!(seq);
                }
                Some(ev)
            }
        }
    }

    /// Drops a continuation's full echo of the text the client already has,
    /// holding what could still be one until it reads either way.
    fn unecho(&mut self, s: &str) -> String {
        if self.echo.is_empty() {
            return s.to_owned();
        }
        let n = self.seen.len() + s.len();
        if n < self.echo.len() && self.echo.get(self.seen.len()..n) == Some(s) {
            self.seen.push_str(s);
            return String::new();
        }
        self.seen.push_str(s);
        let out = match self.seen.strip_prefix(self.echo.as_str()) {
            Some(rest) => rest.to_owned(),
            None => std::mem::take(&mut self.seen),
        };
        self.seen.clear();
        self.echo.clear();
        out
    }

    /// The target's request body with the client's partial answer sent back.
    fn continuation_body(&self, original: &Bytes) -> Option<Bytes> {
        let prefill = prefill_text(&self.text);
        if prefill.is_empty() {
            // Nothing of the answer yet (only reasoning): ask again as-is.
            return Some(original.clone());
        }
        let mut v: Value = serde_json::from_slice(original).ok()?;
        let obj = v.as_object_mut()?;
        match self.proto {
            Proto::Chat => {
                let msgs = obj.get_mut("messages")?.as_array_mut()?;
                msgs.push(json!({"role": "assistant", "content": prefill}));
                msgs.push(json!({"role": "user", "content": CONTINUE_TEXT}));
            }
            Proto::Messages => {
                // Anthropic continues a trailing assistant message natively.
                // Extended thinking would require the turn to start with a
                // signed thinking block, so the continuation asks without it.
                obj.remove("thinking");
                let msgs = obj.get_mut("messages")?.as_array_mut()?;
                msgs.push(
                    json!({"role": "assistant", "content": [{"type": "text", "text": prefill}]}),
                );
            }
            Proto::Responses => {
                let input = obj.remove("input").unwrap_or(Value::Null);
                let mut items = match input {
                    Value::String(s) => vec![json!({"role": "user", "content": s})],
                    Value::Array(a) => a,
                    _ => return None,
                };
                items.push(json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": prefill}]}));
                items.push(json!({"role": "user", "content": CONTINUE_TEXT}));
                obj.insert("input".into(), Value::Array(items));
            }
        }
        Some(Bytes::from(
            serde_json::to_vec(&Value::Object(std::mem::take(obj))).ok()?,
        ))
    }
}

fn with_seq(mut v: Value, seq: Option<u64>) -> Value {
    if let (Some(seq), Some(obj)) = (seq, v.as_object_mut()) {
        obj.insert("sequence_number".into(), json!(seq));
    }
    v
}

/// The partial answer as it is sent back: trailing whitespace trimmed, which
/// Anthropic rejects in a final assistant message.
fn prefill_text(text: &str) -> &str {
    text.trim_end()
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::pin_mut;

    #[test]
    fn buffer_pressure_must_not_restart_the_stream() {
        assert!(!resumable("sse_buffer_budget_exceeded"));
    }

    fn chunks(events: &[Value], name: bool) -> Vec<io::Result<Chunk>> {
        events
            .iter()
            .map(|e| {
                let n = name.then(|| e["type"].as_str().unwrap_or_default().to_owned());
                Ok(Chunk::from(encode(n.as_deref(), e)))
            })
            .collect()
    }

    async fn collect(s: impl Stream<Item = io::Result<Chunk>>) -> (String, bool) {
        pin_mut!(s);
        let mut out = String::new();
        let mut errored = false;
        while let Some(item) = s.next().await {
            match item {
                Ok(c) => out.push_str(std::str::from_utf8(&c.bytes).unwrap()),
                Err(_) => errored = true,
            }
        }
        (out, errored)
    }

    #[tokio::test]
    async fn cut_without_plan_ends_with_explicit_error_event_per_protocol() {
        for (proto, needle) in [
            (Proto::Chat, "data: {\"error\""),
            (Proto::Messages, "event: error"),
            (Proto::Responses, "event: error"),
        ] {
            let mut items = chunks(&[json!({"type": "x"})], false);
            items.push(Err(io::Error::other("upstream_body_error")));
            let (out, errored) =
                collect(stream(futures_util::stream::iter(items), proto, None)).await;
            assert!(errored, "{proto:?}");
            assert!(out.contains(needle), "{proto:?}: {out}");
            assert!(out.contains(STREAM_CUT_CODE), "{proto:?}: {out}");
        }
    }

    #[test]
    fn unecho_drops_a_full_echo_and_keeps_new_text() {
        let mut v = View::new(Proto::Chat);
        v.echo = "Hello wor".into();
        assert_eq!(v.unecho("Hello "), "");
        assert_eq!(v.unecho("wor"), "");
        assert_eq!(v.unecho("ld!"), "ld!");
        assert_eq!(v.unecho(" more"), " more");
        let mut v = View::new(Proto::Chat);
        v.echo = "Hello wor".into();
        assert_eq!(v.unecho("ld!"), "ld!");
    }

    #[test]
    fn continuation_bodies_carry_the_partial_answer() {
        let mut v = View::new(Proto::Chat);
        v.text = "Hello wor ".into();
        let b = v
            .continuation_body(&Bytes::from_static(
                br#"{"model":"m","stream":true,"messages":[{"role":"user","content":"hi"}]}"#,
            ))
            .unwrap();
        let b: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(
            b["messages"][1],
            json!({"role": "assistant", "content": "Hello wor"})
        );
        assert_eq!(b["messages"][2]["content"], CONTINUE_TEXT);

        let mut v = View::new(Proto::Messages);
        v.text = "Hello wor".into();
        let b = v
            .continuation_body(&Bytes::from_static(br#"{"model":"m","stream":true,"thinking":{"type":"enabled","budget_tokens":1024},"messages":[{"role":"user","content":"hi"}]}"#))
            .unwrap();
        let b: Value = serde_json::from_slice(&b).unwrap();
        assert!(b.get("thinking").is_none());
        assert_eq!(b["messages"][1]["role"], "assistant");
        assert_eq!(b["messages"].as_array().unwrap().len(), 2);

        let mut v = View::new(Proto::Responses);
        v.text = "Hello wor".into();
        let b = v
            .continuation_body(&Bytes::from_static(
                br#"{"model":"m","stream":true,"input":"hi"}"#,
            ))
            .unwrap();
        let b: Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(b["input"][0], json!({"role": "user", "content": "hi"}));
        assert_eq!(b["input"][1]["content"][0]["text"], "Hello wor");
        assert_eq!(b["input"][2]["content"], CONTINUE_TEXT);
    }
}
