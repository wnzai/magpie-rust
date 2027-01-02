use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io,
    sync::{Arc, LazyLock},
};

use axum::body::Bytes;
use futures_util::{Stream, StreamExt, pin_mut};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::decompress::{CHUNK, Segments};
use crate::usage::{Chunk, RawGeminiUsage, RawUsage, RawUsageDetails, Tokens};

// Bound the entire wire event, including field names and CR/LF delimiters.
// This also bounds each line, even when split across arbitrary HTTP chunks.
// Compressed streams have a separate cumulative budget in decompress.
pub(crate) const MAX_EVENT_BYTES: usize = 32 * 1024 * 1024;

// Keep the common small-event path free of semaphore operations. Charge
// larger fragmented events by capacity until their last downstream Bytes
// reference drops. Never wait for permits while holding a partial event.
static LARGE_EVENTS: LazyLock<Arc<tokio::sync::Semaphore>> =
    LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(4 * MAX_EVENT_BYTES)));

#[derive(Default)]
struct PartialEvent {
    bytes: Segments,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl PartialEvent {
    fn append(&mut self, input: &[u8], report: &impl Fn(&'static str)) -> io::Result<()> {
        // The scanner checks the wire limit before every append.
        let size = self.bytes.len() + input.len();
        if size > 1024 * 1024 && self.permit.as_ref().is_none_or(|p| p.num_permits() < size) {
            let capacity = size.next_multiple_of(CHUNK);
            let held = self.permit.as_ref().map_or(0, |p| p.num_permits());
            let extra = LARGE_EVENTS
                .clone()
                .try_acquire_many_owned((capacity - held) as u32)
                .map_err(|_| {
                    let reason = "sse_buffer_budget_exceeded";
                    report(reason);
                    io::Error::other(reason)
                })?;
            match &mut self.permit {
                Some(permit) => permit.merge(extra),
                None => self.permit = Some(extra),
            }
        }
        self.bytes.extend(input);
        Ok(())
    }

    fn take(&mut self) -> Bytes {
        let event = std::mem::take(self);
        match event.permit {
            Some(permit) => event.bytes.reserved(permit),
            None => event.bytes.flatten().into(),
        }
    }
}

/// Zero-DOM JSON deserializer that retains serde_json::Value's strict scalar validation.
/// Unlike serde::de::IgnoredAny, this forces strings and numbers through serde_json's
/// normal decoding paths, rejecting unpaired UTF-16 surrogates and non-finite floats.
struct StrictIgnored;

impl<'de> de::Deserialize<'de> for StrictIgnored {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictIgnored;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Self::Value, E> {
                if value.is_finite() {
                    Ok(StrictIgnored)
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_borrowed_str<E>(self, _: &'de str) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_string<E>(self, _: String) -> Result<Self::Value, E> {
                Ok(StrictIgnored)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(StrictIgnored)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(StrictIgnored)
            }
        }
        deserializer.deserialize_any(V)
    }
}

const MAX_RESPONSES_ITEMS: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Default,
    ChatCompletions,
    Messages,
    Responses,
}

#[derive(Default)]
struct ChatState {
    terminated: bool,
}

#[derive(Default)]
struct MessagesState {
    terminated: bool,
}

struct OpenItem {
    kind: String,
    id: Option<String>,
}

#[derive(Default)]
struct ResponsesState {
    created: bool,
    terminated: bool,
    open_items: HashMap<u64, OpenItem>,
    seen_indices: HashSet<u64>,
}

/// Object key that borrows from the input when it has no escapes.
///
/// serde's `Cow<'de, str>` impl always calls `visit_str` and copies, so using it
/// as a map key allocated one `String` per key in every scanned SSE event.
pub(crate) struct Key<'de>(pub(crate) Cow<'de, str>);

impl<'de> de::Deserialize<'de> for Key<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Key<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a string key")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(Key(Cow::Borrowed(v)))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(Key(Cow::Owned(v.to_owned())))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(Key(Cow::Owned(v)))
            }
        }
        deserializer.deserialize_str(V)
    }
}

impl AsRef<str> for Key<'_> {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

struct JsonObjectCheck(bool);

impl<'de> de::Deserialize<'de> for JsonObjectCheck {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = JsonObjectCheck;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(JsonObjectCheck(true))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(JsonObjectCheck(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(JsonObjectCheck(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

fn valid_json_object(s: &str) -> bool {
    serde_json::from_str::<JsonObjectCheck>(s).is_ok_and(|c| c.0)
}

fn valid_function_call_item(item: &serde_json::Map<String, Value>) -> bool {
    let call_id = item
        .get("call_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    let args = item
        .get("arguments")
        .and_then(Value::as_str)
        .is_some_and(valid_json_object);
    call_id && name && args
}

impl ResponsesState {
    fn observe_scan(
        &mut self,
        event_name: Option<&str>,
        scan: &ResponsesEventScan<'_>,
    ) -> Result<(), &'static str> {
        let kind = scan.kind.as_deref().ok_or("invalid_responses_sse")?;
        if let Some(ev) = event_name.filter(|s| !s.is_empty())
            && ev != kind
        {
            return Err("responses_lifecycle_error");
        }
        if self.terminated {
            return Err("responses_lifecycle_error");
        }
        match kind {
            "error" => {
                self.terminated = true;
                Ok(())
            }
            "response.created" => {
                if self.created {
                    return Err("responses_lifecycle_error");
                }
                if !scan.response_id_nonempty {
                    return Err("invalid_responses_sse");
                }
                self.created = true;
                Ok(())
            }
            "response.in_progress" | "response.queued" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                Ok(())
            }
            "response.output_item.added" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let item = scan.item.as_ref().ok_or("invalid_responses_sse")?;
                let item_type = item
                    .item_type
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or("invalid_responses_sse")?;
                if self.seen_indices.len() >= MAX_RESPONSES_ITEMS || !self.seen_indices.insert(idx)
                {
                    return Err("responses_lifecycle_error");
                }
                self.open_items.insert(
                    idx,
                    OpenItem {
                        kind: item_type.to_owned(),
                        id: item.id.as_deref().map(str::to_owned),
                    },
                );
                Ok(())
            }
            "response.function_call_arguments.delta" | "response.function_call_arguments.done" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let open = self
                    .open_items
                    .get(&idx)
                    .ok_or("responses_lifecycle_error")?;
                if open.kind != "function_call" {
                    return Err("responses_lifecycle_error");
                }
                if let (Some(expected), Some(actual)) =
                    (open.id.as_deref(), scan.item_id.as_deref())
                    && expected != actual
                {
                    return Err("responses_lifecycle_error");
                }
                if kind == "response.function_call_arguments.delta" {
                    if !scan.delta_is_str {
                        return Err("invalid_responses_sse");
                    }
                } else if !scan.arguments_valid_obj {
                    return Err("invalid_responses_sse");
                }
                Ok(())
            }
            "response.content_part.added"
            | "response.content_part.done"
            | "response.output_text.delta"
            | "response.output_text.done"
            | "response.output_text.annotation.added"
            | "response.refusal.delta"
            | "response.refusal.done" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let open = self
                    .open_items
                    .get(&idx)
                    .ok_or("responses_lifecycle_error")?;
                if open.kind != "message" {
                    return Err("responses_lifecycle_error");
                }
                if let (Some(expected), Some(actual)) =
                    (open.id.as_deref(), scan.item_id.as_deref())
                    && expected != actual
                {
                    return Err("responses_lifecycle_error");
                }
                Ok(())
            }
            "response.reasoning_summary_part.added"
            | "response.reasoning_summary_part.done"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_summary_text.done" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let open = self
                    .open_items
                    .get(&idx)
                    .ok_or("responses_lifecycle_error")?;
                if open.kind != "reasoning" {
                    return Err("responses_lifecycle_error");
                }
                if let (Some(expected), Some(actual)) =
                    (open.id.as_deref(), scan.item_id.as_deref())
                    && expected != actual
                {
                    return Err("responses_lifecycle_error");
                }
                Ok(())
            }
            "response.web_search_call.in_progress"
            | "response.web_search_call.searching"
            | "response.web_search_call.completed" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let open = self
                    .open_items
                    .get(&idx)
                    .ok_or("responses_lifecycle_error")?;
                if open.kind != "web_search_call" {
                    return Err("responses_lifecycle_error");
                }
                if let (Some(expected), Some(actual)) =
                    (open.id.as_deref(), scan.item_id.as_deref())
                    && expected != actual
                {
                    return Err("responses_lifecycle_error");
                }
                Ok(())
            }
            "response.output_item.done" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                let idx = scan.output_index.ok_or("invalid_responses_sse")?;
                let item = scan.item.as_ref().ok_or("invalid_responses_sse")?;
                let item_type = item.item_type.as_deref().ok_or("invalid_responses_sse")?;
                let open = self
                    .open_items
                    .remove(&idx)
                    .ok_or("responses_lifecycle_error")?;
                if open.kind != item_type {
                    return Err("responses_lifecycle_error");
                }
                if let (Some(expected), Some(actual)) = (open.id.as_deref(), item.id.as_deref())
                    && expected != actual
                {
                    return Err("responses_lifecycle_error");
                }
                if item_type == "function_call"
                    && !(item.call_id_nonempty && item.name_nonempty && item.arguments_valid_obj)
                {
                    return Err("invalid_responses_sse");
                }
                Ok(())
            }
            "response.failed" | "response.cancelled" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                self.terminated = true;
                Ok(())
            }
            other if other.starts_with("response.") => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                Ok(())
            }
            _ => Err("invalid_responses_sse"),
        }
    }

    fn observe_terminal(
        &mut self,
        event_name: Option<&str>,
        chunk: &Value,
    ) -> Result<(), &'static str> {
        let kind = chunk["type"].as_str().ok_or("invalid_responses_sse")?;
        if let Some(ev) = event_name.filter(|s| !s.is_empty())
            && ev != kind
        {
            return Err("responses_lifecycle_error");
        }
        if self.terminated {
            return Err("responses_lifecycle_error");
        }
        match kind {
            "response.completed" => {
                if !self.created || !self.open_items.is_empty() {
                    return Err("responses_lifecycle_error");
                }
                let resp = chunk["response"]
                    .as_object()
                    .ok_or("invalid_responses_sse")?;
                if let Some(status) = resp.get("status").and_then(Value::as_str)
                    && status != "completed"
                {
                    return Err("responses_lifecycle_error");
                }
                if let Some(output) = resp.get("output").and_then(Value::as_array) {
                    for item in output {
                        if let Some(obj) = item.as_object()
                            && obj.get("type").and_then(Value::as_str) == Some("function_call")
                            && !valid_function_call_item(obj)
                        {
                            return Err("invalid_responses_sse");
                        }
                    }
                }
                self.terminated = true;
                Ok(())
            }
            "response.incomplete" => {
                if !self.created {
                    return Err("responses_lifecycle_error");
                }
                self.terminated = true;
                Ok(())
            }
            _ => Err("responses_lifecycle_error"),
        }
    }
}

// A few providers end SSE with a standalone JSON error, sometimes without
// even a final newline. Never promote ordinary JSON or text from a data field.
pub(crate) fn bare_error(line: &[u8]) -> Option<(Value, axum::http::StatusCode)> {
    let line = line.trim_ascii();
    if !matches!(line.first(), Some(b'{' | b'['))
        || line.len() > crate::routes::MAX_ERROR_PEEK_BYTES
    {
        return None;
    }
    let mut value: Value = serde_json::from_slice(line).ok()?;
    if let Value::Array(items) = &mut value {
        if items.len() != 1 {
            return None;
        }
        value = items.pop()?;
    }
    let status = crate::routes::wrapped_error_status(&value)?;
    Some((value, status))
}

fn error_frame(mut value: Value, separate: bool) -> Bytes {
    // Messages and Responses require a typed terminal event.
    value["type"] = Value::from("error");
    let mut frame = if separate {
        b"\n\nevent: error\ndata: ".to_vec()
    } else {
        b"event: error\ndata: ".to_vec()
    };
    serde_json::to_writer(&mut frame, &value).expect("JSON value");
    frame.extend_from_slice(b"\n\n");
    frame.into()
}

// Forward ordinary lines immediately, even an unfinished first chunk. Only
// hold a possible JSON line and give up at the same bound as the first probe.
fn bare_errors(
    upstream: impl Stream<Item = io::Result<Bytes>> + Send,
) -> impl Stream<Item = io::Result<Bytes>> + Send {
    async_stream::try_stream! {
        pin_mut!(upstream);
        let mut held = Vec::new();
        let mut mid_line = false;
        let mut separate = false;
        let mut cr = false;
        while let Some(chunk) = upstream.next().await {
            let chunk = chunk?;
            let mut start = 0;
            let mut pos = 0;
            for part in chunk.split_inclusive(|b| matches!(b, b'\r' | b'\n')) {
                let from = pos;
                pos += part.len();
                let crlf = cr && part == b"\n";
                cr = part.last() == Some(&b'\r');
                if crlf {
                    continue;
                }
                let end = matches!(part.last(), Some(b'\r' | b'\n'));
                let candidate = !mid_line && (!held.is_empty() || match part.trim_ascii_start().first() {
                    Some(b'{' | b'[') => true,
                    None => !end,
                    _ => false,
                });
                if candidate && held.len() + part.len() <= crate::routes::MAX_ERROR_PEEK_BYTES {
                    if start < from {
                        yield chunk.slice(start..from);
                    }
                    held.extend_from_slice(part);
                    start = pos;
                    if end {
                        if let Some((value, _)) = bare_error(&held) {
                            yield error_frame(value, separate);
                            return;
                        }
                        yield Bytes::from(std::mem::take(&mut held));
                        separate = true;
                    }
                } else {
                    if !held.is_empty() {
                        yield Bytes::from(std::mem::take(&mut held));
                    }
                    separate = mid_line || part.len() > usize::from(end);
                    mid_line = !end;
                }
            }
            if start < chunk.len() {
                yield chunk.slice(start..);
            }
        }
        if let Some((value, _)) = bare_error(&held) {
            yield error_frame(value, separate);
        } else if !held.is_empty() {
            yield Bytes::from(held);
        }
    }
}

#[cfg(test)]
pub fn validated(
    upstream: impl Stream<Item = Result<Bytes, io::Error>> + Send,
    mode: Mode,
    report_error: impl Fn(&'static str) + Send,
) -> impl Stream<Item = Result<Chunk, io::Error>> + Send {
    validated_with_key(None, upstream, mode, report_error)
}

pub fn validated_with_key(
    key: Option<String>,
    upstream: impl Stream<Item = Result<Bytes, io::Error>> + Send,
    mode: Mode,
    report_error: impl Fn(&'static str) + Send,
) -> impl Stream<Item = Result<Chunk, io::Error>> + Send {
    async_stream::try_stream! {
        // Match complete events before parsing so bridges and session capture see
        // the same sanitized bytes, even for bare errors split across reads.
        let sanitize = |event: Bytes| match key.as_deref() {
            Some(key) if std::str::from_utf8(&event).is_ok_and(|text| !text.contains(key)) => event,
            Some(key) => crate::redact_upstream_key(event, key),
            _ => event,
        };
        let upstream = bare_errors(upstream);
        pin_mut!(upstream);
        let mut event = PartialEvent::default();
        let mut tools_seen = HashSet::new();
        let mut chat = ChatState::default();
        let mut messages = MessagesState::default();
        let mut responses = ResponsesState::default();
        let mut pending_cr = false;
        let mut line_is_empty = true;

        loop {
            let next = upstream.next().await;
            let chunk = match next {
                Some(Ok(chunk)) => chunk,
                Some(Err(err)) => {
                    report_error(crate::decompress::error_reason(&err));
                    Err(err)?
                }
                None => {
                    if pending_cr && line_is_empty {
                        let ev = event.take();
                        yield finish_event(
                            sanitize(ev),
                            mode,
                            &mut tools_seen,
                            &mut chat,
                            &mut messages,
                            &mut responses,
                            &report_error,
                        )?;
                    }
                    match mode {
                        Mode::Responses => {
                            if !event.bytes.is_empty() || !responses.terminated {
                                let reason = "incomplete_responses_stream";
                                report_error(reason);
                                Err(io::Error::other(reason))?;
                            }
                        }
                        Mode::Messages => {
                            if !event.bytes.is_empty() || !messages.terminated {
                                let reason = "incomplete_messages_stream";
                                report_error(reason);
                                Err(io::Error::other(reason))?;
                            }
                        }
                        Mode::ChatCompletions => {
                            if !event.bytes.is_empty() || !chat.terminated {
                                let reason = "incomplete_chat_stream";
                                report_error(reason);
                                Err(io::Error::other(reason))?;
                            }
                        }
                        Mode::Default => {
                            if !event.bytes.is_empty() {
                                // Tolerate an undelimited final line only if it already
                                // fits in one segment. Never flatten a large partial
                                // event on EOF just to discover a truncated JSON value.
                                if event.bytes.len() > CHUNK {
                                    let reason = "incomplete_sse_stream";
                                    report_error(reason);
                                    Err(io::Error::other(reason))?;
                                }
                                let tail = event.take();
                                if std::str::from_utf8(&tail).is_err() {
                                    let reason = "invalid_sse_utf8";
                                    report_error(reason);
                                    Err(io::Error::other(reason))?;
                                }
                                if has_truncated_json_data(&tail) {
                                    let reason = "incomplete_sse_stream";
                                    report_error(reason);
                                    Err(io::Error::other(reason))?;
                                }
                                yield Chunk::from(sanitize(tail));
                            }
                        }
                    }
                    break;
                }
            };
            let bytes = chunk.as_ref();
            if bytes.is_empty() {
                continue;
            }
            let mut pos = 0usize;
            let mut slice_start = 0usize;
            // A CR at a chunk boundary is kept pending so CRLF stays in the same event.
            if pending_cr {
                pending_cr = false;
                if bytes[0] == b'\n' {
                    if event.bytes.len() + 1 > MAX_EVENT_BYTES {
                        let reason = "sse_event_too_large";
                        report_error(reason);
                        Err(io::Error::other(reason))?;
                    }
                    event.append(b"\n", &report_error)?;
                    pos = 1;
                    slice_start = 1;
                    if line_is_empty {
                        let ev = event.take();
                        yield finish_event(
                            sanitize(ev),
                            mode,
                            &mut tools_seen,
                            &mut chat,
                            &mut messages,
                            &mut responses,
                            &report_error,
                        )?;
                    }
                    line_is_empty = true;
                } else {
                    if line_is_empty {
                        let ev = event.take();
                        yield finish_event(
                            sanitize(ev),
                            mode,
                            &mut tools_seen,
                            &mut chat,
                            &mut messages,
                            &mut responses,
                            &report_error,
                        )?;
                    }
                    line_is_empty = true;
                }
            }
            while pos < bytes.len() {
                let rest = &bytes[pos..];
                let rel = rest.iter().position(|&b| b == b'\n' || b == b'\r');
                match rel {
                    None => {
                        let cur_len = if event.bytes.is_empty() {
                            pos - slice_start
                        } else {
                            event.bytes.len()
                        };
                        if cur_len + rest.len() > MAX_EVENT_BYTES {
                            let reason = "sse_event_too_large";
                            report_error(reason);
                            Err(io::Error::other(reason))?;
                        }
                        if !event.bytes.is_empty() {
                            event.append(rest, &report_error)?;
                        }
                        line_is_empty = false;
                        pos = bytes.len();
                    }
                    Some(offset) => {
                        let delim = rest[offset];
                        let seg_len = offset + 1;
                        let cur_len = if event.bytes.is_empty() {
                            pos - slice_start
                        } else {
                            event.bytes.len()
                        };
                        if cur_len + seg_len > MAX_EVENT_BYTES {
                            let reason = "sse_event_too_large";
                            report_error(reason);
                            Err(io::Error::other(reason))?;
                        }
                        if !event.bytes.is_empty() {
                            event.append(&rest[..seg_len], &report_error)?;
                        }
                        if offset > 0 {
                            line_is_empty = false;
                        }
                        pos += seg_len;
                        if delim == b'\n' {
                            if line_is_empty {
                                let ev = if event.bytes.is_empty() {
                                    let s = chunk.slice(slice_start..pos);
                                    slice_start = pos;
                                    s
                                } else {
                                    slice_start = pos;
                                    event.take()
                                };
                                yield finish_event(
                                    sanitize(ev),
                                    mode,
                                    &mut tools_seen,
                                    &mut chat,
                                    &mut messages,
                                    &mut responses,
                                    &report_error,
                                )?;
                            }
                            line_is_empty = true;
                        } else if pos < bytes.len() {
                            if bytes[pos] == b'\n' {
                                let cur_len = if event.bytes.is_empty() {
                                    pos - slice_start
                                } else {
                                    event.bytes.len()
                                };
                                if cur_len + 1 > MAX_EVENT_BYTES {
                                    let reason = "sse_event_too_large";
                                    report_error(reason);
                                    Err(io::Error::other(reason))?;
                                }
                                if !event.bytes.is_empty() {
                                    event.append(b"\n", &report_error)?;
                                }
                                pos += 1;
                            }
                            if line_is_empty {
                                let ev = if event.bytes.is_empty() {
                                    let s = chunk.slice(slice_start..pos);
                                    slice_start = pos;
                                    s
                                } else {
                                    slice_start = pos;
                                    event.take()
                                };
                                yield finish_event(
                                    sanitize(ev),
                                    mode,
                                    &mut tools_seen,
                                    &mut chat,
                                    &mut messages,
                                    &mut responses,
                                    &report_error,
                                )?;
                            }
                            line_is_empty = true;
                        } else {
                            pending_cr = true;
                        }
                    }
                }
            }
            if event.bytes.is_empty() && slice_start < bytes.len() {
                event.append(&bytes[slice_start..], &report_error)?;
            }
        }
    }
}

fn has_truncated_json_data(event: &[u8]) -> bool {
    let fields = event.strip_prefix(b"\xef\xbb\xbf").unwrap_or(event);
    let mut data: Option<Cow<'_, [u8]>> = None;
    for line in fields.split(|byte| matches!(byte, b'\r' | b'\n')) {
        if let Some(value) = line.strip_prefix(b"data:") {
            let trimmed = value.strip_prefix(b" ").unwrap_or(value);
            match &mut data {
                None => data = Some(Cow::Borrowed(trimmed)),
                Some(existing) => {
                    let buf = existing.to_mut();
                    buf.push(b'\n');
                    buf.extend_from_slice(trimmed);
                }
            }
        }
    }
    let Some(data) = data.as_deref() else {
        return false;
    };
    let trimmed = data.trim_ascii();
    if trimmed.is_empty() || trimmed == b"[DONE]" {
        return false;
    }
    trimmed.first().is_some_and(|&b| b == b'{' || b == b'[')
        && serde_json::from_slice::<StrictIgnored>(trimmed).is_err()
}

// ---------- Zero-allocation SSE JSON scanners ----------

struct LenientU64(Option<u64>);

impl<'de> de::Deserialize<'de> for LenientU64 {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientU64;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
                Ok(LenientU64(Some(v)))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
                Ok(LenientU64(u64::try_from(v).ok()))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientU64(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientU64(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientU64(None))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientU64(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientU64(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientU64(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(LenientU64(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct NonEmptyStrFlag(bool);

impl<'de> de::Deserialize<'de> for NonEmptyStrFlag {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NonEmptyStrFlag;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(!v.is_empty()))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(NonEmptyStrFlag(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(NonEmptyStrFlag(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

// Value keeps the last occurrence of each key. Only a final null can
// conceal an earlier error. Scan that uncommon case before any re-encoding.
pub(crate) fn has_shadowed_error(raw: &[u8], value: &Value) -> bool {
    if value.get("error") != Some(&Value::Null) {
        return false;
    }
    struct ErrorScan;
    impl<'de> Visitor<'de> for ErrorScan {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a JSON object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            let mut found = false;
            while let Some(key) = map.next_key::<Key<'de>>()? {
                if key.as_ref() == "error" {
                    found |= map.next_value::<NonNullFlag>()?.0;
                } else {
                    map.next_value::<de::IgnoredAny>()?;
                }
            }
            Ok(found)
        }
    }
    de::Deserializer::deserialize_map(&mut serde_json::Deserializer::from_slice(raw), ErrorScan)
        .unwrap_or(true)
}

struct NonNullFlag(bool);

impl<'de> de::Deserialize<'de> for NonNullFlag {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NonNullFlag;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(NonNullFlag(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(NonNullFlag(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(NonNullFlag(true))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NonNullFlag(true))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NonNullFlag(true))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NonNullFlag(true))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(NonNullFlag(true))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(NonNullFlag(true))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(NonNullFlag(true))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientUsageDetails(Option<RawUsageDetails>);

// Failed JSON responses also carry billable counters. A malformed TTL must
// not discard the other counters in the same usage object.
pub(crate) fn deserialize_cache_creation<'de, D: de::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<RawUsageDetails>, D::Error> {
    <LenientUsageDetails as de::Deserialize>::deserialize(deserializer).map(|v| v.0)
}

impl<'de> de::Deserialize<'de> for LenientUsageDetails {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientUsageDetails;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientUsageDetails(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientUsageDetails(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut details = RawUsageDetails::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "cached_tokens" => {
                            details.cached_tokens = map.next_value::<LenientU64>()?.0
                        }
                        "ephemeral_5m_input_tokens" => {
                            details.ephemeral_5m_input_tokens = map.next_value::<LenientU64>()?.0
                        }
                        "ephemeral_1h_input_tokens" => {
                            details.ephemeral_1h_input_tokens = map.next_value::<LenientU64>()?.0
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(LenientUsageDetails(Some(details)))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientRawUsage(Option<RawUsage>);

impl<'de> de::Deserialize<'de> for LenientRawUsage {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientRawUsage;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientRawUsage(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientRawUsage(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut u = RawUsage::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "input_tokens" => u.input_tokens = map.next_value::<LenientU64>()?.0,
                        "prompt_tokens" => u.prompt_tokens = map.next_value::<LenientU64>()?.0,
                        "output_tokens" => u.output_tokens = map.next_value::<LenientU64>()?.0,
                        "completion_tokens" => {
                            u.completion_tokens = map.next_value::<LenientU64>()?.0;
                        }
                        "total_tokens" => u.total_tokens = map.next_value::<LenientU64>()?.0,
                        "cache_creation" => {
                            u.cache_creation = map.next_value::<LenientUsageDetails>()?.0
                        }
                        "cache_creation_input_tokens" => {
                            u.cache_creation_input_tokens = map.next_value::<LenientU64>()?.0;
                        }
                        "cache_read_input_tokens" => {
                            u.cache_read_input_tokens = map.next_value::<LenientU64>()?.0;
                        }
                        "prompt_tokens_details" => {
                            u.prompt_tokens_details = map.next_value::<LenientUsageDetails>()?.0;
                        }
                        "input_tokens_details" => {
                            u.input_tokens_details = map.next_value::<LenientUsageDetails>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(LenientRawUsage(Some(u)))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientNestedUsage(Option<RawUsage>);

impl<'de> de::Deserialize<'de> for LenientNestedUsage {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientNestedUsage;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientNestedUsage(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientNestedUsage(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut usage = None;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    if key.as_ref() == "usage" {
                        usage = map.next_value::<LenientRawUsage>()?.0;
                    } else {
                        let _ = map.next_value::<StrictIgnored>()?;
                    }
                }
                Ok(LenientNestedUsage(usage))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientGeminiUsage(Option<RawGeminiUsage>);

impl<'de> de::Deserialize<'de> for LenientGeminiUsage {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientGeminiUsage;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientGeminiUsage(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientGeminiUsage(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut g = RawGeminiUsage::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "promptTokenCount" => {
                            g.prompt_token_count = map.next_value::<LenientU64>()?.0;
                        }
                        "candidatesTokenCount" => {
                            g.candidates_token_count = map.next_value::<LenientU64>()?.0;
                        }
                        "totalTokenCount" => {
                            g.total_token_count = map.next_value::<LenientU64>()?.0;
                        }
                        "cachedContentTokenCount" => {
                            g.cached_content_token_count = map.next_value::<LenientU64>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(LenientGeminiUsage(Some(g)))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct MessagesStopOrError(bool);

impl<'de> de::Deserialize<'de> for MessagesStopOrError {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MessagesStopOrError;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(matches!(v, "message_stop" | "error")))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(MessagesStopOrError(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(MessagesStopOrError(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(MessagesStopOrError(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct MessagesChunkScan {
    terminated: bool,
    usage: Option<RawUsage>,
    response_usage: Option<RawUsage>,
    message_usage: Option<RawUsage>,
    gemini_usage: Option<RawGeminiUsage>,
}

impl MessagesChunkScan {
    fn tokens(self) -> Tokens {
        if let Some(u) = self.usage.or(self.response_usage).or(self.message_usage) {
            u.into_tokens()
        } else if let Some(g) = self.gemini_usage {
            g.into_tokens()
        } else {
            Tokens::default()
        }
    }
}

impl<'de> de::Deserialize<'de> for MessagesChunkScan {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = MessagesChunkScan;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(MessagesChunkScan::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(MessagesChunkScan::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = MessagesChunkScan::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "type" => {
                            if map.next_value::<MessagesStopOrError>()?.0 {
                                out.terminated = true;
                            }
                        }
                        "usage" => out.usage = map.next_value::<LenientRawUsage>()?.0,
                        "response" => {
                            out.response_usage = map.next_value::<LenientNestedUsage>()?.0;
                        }
                        "message" => {
                            out.message_usage = map.next_value::<LenientNestedUsage>()?.0;
                        }
                        "usageMetadata" => {
                            out.gemini_usage = map.next_value::<LenientGeminiUsage>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum FinishKind {
    #[default]
    None,
    ToolCalls,
    OtherNonEmpty,
}

impl<'de> de::Deserialize<'de> for FinishKind {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = FinishKind;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(if v == "tool_calls" {
                    FinishKind::ToolCalls
                } else if !v.is_empty() {
                    FinishKind::OtherNonEmpty
                } else {
                    FinishKind::None
                })
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(FinishKind::None)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(FinishKind::None)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(FinishKind::None)
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ToolFunctionHasData(bool);

impl<'de> de::Deserialize<'de> for ToolFunctionHasData {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ToolFunctionHasData;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ToolFunctionHasData(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ToolFunctionHasData(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "name" | "arguments" => {
                            if map.next_value::<NonEmptyStrFlag>()?.0 {
                                seen = true;
                            }
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(ToolFunctionHasData(seen))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ToolCallHasData(bool);

impl<'de> de::Deserialize<'de> for ToolCallHasData {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ToolCallHasData;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ToolCallHasData(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ToolCallHasData(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "id" => {
                            if map.next_value::<NonEmptyStrFlag>()?.0 {
                                seen = true;
                            }
                        }
                        "function" => {
                            if map.next_value::<ToolFunctionHasData>()?.0 {
                                seen = true;
                            }
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(ToolCallHasData(seen))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ToolCallsHasData(bool);

impl<'de> de::Deserialize<'de> for ToolCallsHasData {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ToolCallsHasData;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ToolCallsHasData(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(ToolCallsHasData(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut seen = false;
                while let Some(item) = seq.next_element::<ToolCallHasData>()? {
                    seen |= item.0;
                }
                Ok(ToolCallsHasData(seen))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct DeltaHasTools(bool);

impl<'de> de::Deserialize<'de> for DeltaHasTools {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = DeltaHasTools;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(DeltaHasTools(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(DeltaHasTools(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut seen = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    if key.as_ref() == "tool_calls" {
                        if map.next_value::<ToolCallsHasData>()?.0 {
                            seen = true;
                        }
                    } else {
                        let _ = map.next_value::<StrictIgnored>()?;
                    }
                }
                Ok(DeltaHasTools(seen))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Clone, Copy, Default)]
struct ChoiceSummary {
    index: u64,
    saw_tool: bool,
    finish: FinishKind,
}

impl<'de> de::Deserialize<'de> for ChoiceSummary {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChoiceSummary;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ChoiceSummary::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ChoiceSummary::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut c = ChoiceSummary::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "index" => c.index = map.next_value::<LenientU64>()?.0.unwrap_or(0),
                        "delta" => c.saw_tool |= map.next_value::<DeltaHasTools>()?.0,
                        "finish_reason" => c.finish = map.next_value::<FinishKind>()?,
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(c)
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct SmallChoices {
    inline: [ChoiceSummary; 4],
    inline_len: usize,
    overflow: Option<Vec<ChoiceSummary>>,
}

impl SmallChoices {
    fn push(&mut self, item: ChoiceSummary) {
        if self.inline_len < self.inline.len() {
            self.inline[self.inline_len] = item;
            self.inline_len += 1;
        } else {
            self.overflow.get_or_insert_with(Vec::new).push(item);
        }
    }

    fn iter(&self) -> impl Iterator<Item = &ChoiceSummary> {
        self.inline[..self.inline_len]
            .iter()
            .chain(self.overflow.iter().flatten())
    }
}

struct SmallChoicesSeed<'a>(&'a mut SmallChoices);

impl<'de> DeserializeSeed<'de> for SmallChoicesSeed<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        struct V<'a>(&'a mut SmallChoices);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_none<E>(self) -> Result<(), E> {
                Ok(())
            }
            fn visit_bool<E>(self, _: bool) -> Result<(), E> {
                Ok(())
            }
            fn visit_u64<E>(self, _: u64) -> Result<(), E> {
                Ok(())
            }
            fn visit_i64<E>(self, _: i64) -> Result<(), E> {
                Ok(())
            }
            fn visit_f64<E>(self, _: f64) -> Result<(), E> {
                Ok(())
            }
            fn visit_str<E>(self, _: &str) -> Result<(), E> {
                Ok(())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
                while let Some(item) = seq.next_element::<ChoiceSummary>()? {
                    self.0.push(item);
                }
                Ok(())
            }
        }
        deserializer.deserialize_any(V(self.0))
    }
}

#[derive(Default)]
struct ChatChunkScan {
    has_error: bool,
    choices: SmallChoices,
    usage: Option<RawUsage>,
    response_usage: Option<RawUsage>,
    message_usage: Option<RawUsage>,
    gemini_usage: Option<RawGeminiUsage>,
}

impl ChatChunkScan {
    fn tokens(self) -> Tokens {
        if let Some(u) = self.usage.or(self.response_usage).or(self.message_usage) {
            u.into_tokens()
        } else if let Some(g) = self.gemini_usage {
            g.into_tokens()
        } else {
            Tokens::default()
        }
    }
}

impl<'de> de::Deserialize<'de> for ChatChunkScan {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChatChunkScan;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ChatChunkScan::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ChatChunkScan::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = ChatChunkScan::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "error" => {
                            if map.next_value::<NonNullFlag>()?.0 {
                                out.has_error = true;
                            }
                        }
                        "choices" => {
                            map.next_value_seed(SmallChoicesSeed(&mut out.choices))?;
                        }
                        "usage" => out.usage = map.next_value::<LenientRawUsage>()?.0,
                        "response" => {
                            out.response_usage = map.next_value::<LenientNestedUsage>()?.0;
                        }
                        "message" => {
                            out.message_usage = map.next_value::<LenientNestedUsage>()?.0;
                        }
                        "usageMetadata" => {
                            out.gemini_usage = map.next_value::<LenientGeminiUsage>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct LenientCowStr<'de>(Option<Cow<'de, str>>);

impl<'de> de::Deserialize<'de> for LenientCowStr<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientCowStr<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(LenientCowStr(Some(Cow::Borrowed(v))))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(LenientCowStr(Some(Cow::Owned(v.to_owned()))))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(LenientCowStr(Some(Cow::Owned(v))))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientCowStr(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientCowStr(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(LenientCowStr(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct IsStrFlag(bool);

impl<'de> de::Deserialize<'de> for IsStrFlag {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = IsStrFlag;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(IsStrFlag(true))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(IsStrFlag(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(IsStrFlag(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(IsStrFlag(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct ValidJsonObjectStr(bool);

impl<'de> de::Deserialize<'de> for ValidJsonObjectStr {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ValidJsonObjectStr;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(valid_json_object(v)))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ValidJsonObjectStr(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(ValidJsonObjectStr(false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct ResponsesItemScan<'de> {
    item_type: Option<Cow<'de, str>>,
    id: Option<Cow<'de, str>>,
    call_id_nonempty: bool,
    name_nonempty: bool,
    arguments_valid_obj: bool,
}

struct LenientResponsesItem<'de>(Option<ResponsesItemScan<'de>>);

impl<'de> de::Deserialize<'de> for LenientResponsesItem<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientResponsesItem<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientResponsesItem(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientResponsesItem(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut item = ResponsesItemScan::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "type" => item.item_type = map.next_value::<LenientCowStr<'de>>()?.0,
                        "id" => item.id = map.next_value::<LenientCowStr<'de>>()?.0,
                        "call_id" => item.call_id_nonempty = map.next_value::<NonEmptyStrFlag>()?.0,
                        "name" => item.name_nonempty = map.next_value::<NonEmptyStrFlag>()?.0,
                        "arguments" => {
                            item.arguments_valid_obj = map.next_value::<ValidJsonObjectStr>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(LenientResponsesItem(Some(item)))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct LenientResponseHeader {
    id_nonempty: bool,
    usage: Option<RawUsage>,
}

impl<'de> de::Deserialize<'de> for LenientResponseHeader {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = LenientResponseHeader;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(LenientResponseHeader::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(LenientResponseHeader::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut hdr = LenientResponseHeader::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "id" => hdr.id_nonempty = map.next_value::<NonEmptyStrFlag>()?.0,
                        "usage" => hdr.usage = map.next_value::<LenientRawUsage>()?.0,
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(hdr)
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct ResponsesEventScan<'de> {
    kind: Option<Cow<'de, str>>,
    output_index: Option<u64>,
    item_id: Option<Cow<'de, str>>,
    delta_is_str: bool,
    arguments_valid_obj: bool,
    item: Option<ResponsesItemScan<'de>>,
    response_id_nonempty: bool,
    usage: Option<RawUsage>,
    response_usage: Option<RawUsage>,
    message_usage: Option<RawUsage>,
    gemini_usage: Option<RawGeminiUsage>,
}

impl ResponsesEventScan<'_> {
    fn tokens(self) -> Tokens {
        if let Some(u) = self.usage.or(self.response_usage).or(self.message_usage) {
            u.into_tokens()
        } else if let Some(g) = self.gemini_usage {
            g.into_tokens()
        } else {
            Tokens::default()
        }
    }
}

impl<'de> de::Deserialize<'de> for ResponsesEventScan<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ResponsesEventScan<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(ResponsesEventScan::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ResponsesEventScan::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = ResponsesEventScan::default();
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "type" => out.kind = map.next_value::<LenientCowStr<'de>>()?.0,
                        "output_index" => out.output_index = map.next_value::<LenientU64>()?.0,
                        "item_id" => out.item_id = map.next_value::<LenientCowStr<'de>>()?.0,
                        "delta" => out.delta_is_str = map.next_value::<IsStrFlag>()?.0,
                        "arguments" => {
                            out.arguments_valid_obj = map.next_value::<ValidJsonObjectStr>()?.0;
                        }
                        "item" => out.item = map.next_value::<LenientResponsesItem<'de>>()?.0,
                        "usage" => out.usage = map.next_value::<LenientRawUsage>()?.0,
                        "response" => {
                            let hdr = map.next_value::<LenientResponseHeader>()?;
                            out.response_id_nonempty = hdr.id_nonempty;
                            out.response_usage = hdr.usage;
                        }
                        "message" => {
                            out.message_usage = map.next_value::<LenientNestedUsage>()?.0;
                        }
                        "usageMetadata" => {
                            out.gemini_usage = map.next_value::<LenientGeminiUsage>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Returns the payload of a frame containing only one data line. Keeping this
/// common case out of the field iterator also avoids scanning large payloads
/// byte by byte just to locate their final newline.
fn single_data_line(fields: &[u8]) -> Option<&[u8]> {
    let value = fields.strip_prefix(b"data:")?;
    let end = value
        .iter()
        .rposition(|&b| !matches!(b, b'\r' | b'\n'))
        .map_or(0, |i| i + 1);
    let value = &value[..end];
    if value.contains(&b'\r') || value.contains(&b'\n') {
        return None;
    }
    Some(value.strip_prefix(b" ").unwrap_or(value))
}

// Keep comments, event names, IDs and line endings when replacing data.
// Only null-bearing usage events take the JSON rewrite path.
fn numbered_message(event: &[u8], data: &[u8]) -> Option<Chunk> {
    let text = std::str::from_utf8(data).ok()?;
    if !text.contains("null") || !text.contains(r#""usage""#) {
        return None;
    }
    let mut value: Value = serde_json::from_str(text).ok()?;
    let changed = match value["type"].as_str()? {
        "message_start" => crate::usage::number_message_usage(value.get_mut("message")?, false),
        "message_delta" => crate::usage::number_message_usage(&mut value, true),
        _ => false,
    };
    if !changed || has_shadowed_error(data, &value) {
        return None;
    }
    let mut bytes = Vec::with_capacity(event.len());
    let mut written = false;
    let mut rest = event;
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|b| matches!(b, b'\r' | b'\n'))
            .unwrap_or(rest.len());
        let next = (end
            + if rest[end..].starts_with(b"\r\n") {
                2
            } else {
                1
            })
        .min(rest.len());
        if rest.starts_with(b"data:") {
            if !written {
                bytes.extend_from_slice(b"data: ");
                serde_json::to_writer(&mut bytes, &value).ok()?;
                bytes.extend_from_slice(&rest[end..next]);
                written = true;
            }
        } else {
            bytes.extend_from_slice(&rest[..next]);
        }
        rest = &rest[next..];
    }
    Some(Chunk {
        bytes: bytes.into(),
        tokens: Tokens::from_json(&value),
        completed_response: None,
        parsed: None,
    })
}

fn finish_event(
    event: Bytes,
    mode: Mode,
    tools_seen: &mut HashSet<u64>,
    chat: &mut ChatState,
    messages: &mut MessagesState,
    responses: &mut ResponsesState,
    report_error: &impl Fn(&'static str),
) -> io::Result<Chunk> {
    let fields = event.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&event);
    let mut event_name = None;
    let mut data = single_data_line(fields).map(Cow::Borrowed);
    if data.is_none() {
        for line in fields.split(|byte| matches!(byte, b'\r' | b'\n')) {
            if let Some(value) = line.strip_prefix(b"event:") {
                let trimmed = value.strip_prefix(b" ").unwrap_or(value);
                match std::str::from_utf8(trimmed) {
                    Ok(name) => event_name = Some(name),
                    Err(_) => {
                        let reason = if mode == Mode::Responses {
                            "invalid_responses_sse"
                        } else {
                            "invalid_sse_utf8"
                        };
                        report_error(reason);
                        return Err(io::Error::other(reason));
                    }
                }
            } else if let Some(value) = line.strip_prefix(b"data:") {
                let trimmed = value.strip_prefix(b" ").unwrap_or(value);
                match &mut data {
                    None => data = Some(Cow::Borrowed(trimmed)),
                    Some(existing) => {
                        let buf = existing.to_mut();
                        buf.push(b'\n');
                        buf.extend_from_slice(trimmed);
                    }
                }
            }
        }
    }
    let data = data.as_deref().unwrap_or(&[]);
    if !data.is_empty() && std::str::from_utf8(data).is_err() {
        let reason = if mode == Mode::Responses {
            "invalid_responses_sse"
        } else {
            "invalid_sse_utf8"
        };
        report_error(reason);
        return Err(io::Error::other(reason));
    }
    if mode == Mode::Responses {
        if data.is_empty() || (responses.terminated && data == b"[DONE]") {
            return Ok(event.into());
        }
        // Zero-allocation scanner for all non-terminal Responses SSE events (98%+ of chunks).
        // Only materialize `serde_json::Value` for terminal `response.completed` / `response.incomplete`
        // so session capture and final `response.output` validation remain exact.
        let need_dom = matches!(
            event_name,
            Some("response.completed" | "response.incomplete")
        );
        if !need_dom {
            let Ok(scan) = serde_json::from_slice::<ResponsesEventScan<'_>>(data) else {
                let reason = "invalid_responses_sse";
                report_error(reason);
                return Err(io::Error::other(reason));
            };
            if !matches!(
                scan.kind.as_deref(),
                Some("response.completed" | "response.incomplete")
            ) {
                if let Err(reason) = responses.observe_scan(event_name, &scan) {
                    report_error(reason);
                    return Err(io::Error::other(reason));
                }
                let parsed = if scan.kind.as_deref() == Some("error") {
                    serde_json::from_slice(data).ok()
                } else {
                    None
                };
                let tokens = scan.tokens();
                return Ok(Chunk {
                    bytes: event,
                    tokens,
                    completed_response: None,
                    parsed,
                });
            }
        }
        let Ok(chunk) = serde_json::from_slice::<Value>(data) else {
            let reason = "invalid_responses_sse";
            report_error(reason);
            return Err(io::Error::other(reason));
        };
        if let Err(reason) = responses.observe_terminal(event_name, &chunk) {
            report_error(reason);
            return Err(io::Error::other(reason));
        }
        let completed_response = matches!(
            chunk.get("type").and_then(Value::as_str),
            Some("response.completed" | "response.incomplete")
        )
        .then(|| chunk.get("response").cloned())
        .flatten();
        let tokens = Tokens::from_json(&chunk);
        return Ok(Chunk {
            bytes: event,
            tokens,
            completed_response,
            parsed: Some(chunk),
        });
    }
    if mode == Mode::Messages {
        if matches!(event_name, Some("message_stop" | "error")) {
            messages.terminated = true;
        }
        if data.is_empty() {
            return Ok(event.into());
        }
        if let Some(chunk) = numbered_message(fields, data) {
            return Ok(chunk);
        }
        let Ok(scan) = serde_json::from_slice::<MessagesChunkScan>(data) else {
            return Ok(event.into());
        };
        if scan.terminated {
            messages.terminated = true;
        }
        let parsed = if messages.terminated {
            serde_json::from_slice(data).ok()
        } else {
            None
        };
        let tokens = scan.tokens();
        return Ok(Chunk {
            bytes: event,
            tokens,
            completed_response: None,
            parsed,
        });
    }
    if mode == Mode::ChatCompletions {
        if data == b"[DONE]" {
            chat.terminated = true;
            return Ok(event.into());
        }
        if matches!(event_name, Some("error")) {
            chat.terminated = true;
        }
    }
    if data.is_empty() {
        return Ok(event.into());
    }
    let Ok(scan) = serde_json::from_slice::<ChatChunkScan>(data) else {
        return Ok(event.into());
    };
    if mode == Mode::ChatCompletions && scan.has_error {
        chat.terminated = true;
    }
    for choice in scan.choices.iter() {
        if choice.saw_tool {
            tools_seen.insert(choice.index);
        }
        if choice.finish == FinishKind::ToolCalls && !tools_seen.remove(&choice.index) {
            let reason = "empty_tool_calls";
            report_error(reason);
            return Err(io::Error::other(reason));
        }
        if mode == Mode::ChatCompletions && choice.finish != FinishKind::None {
            chat.terminated = true;
        }
    }
    let parsed = if scan.has_error || event_name == Some("error") {
        serde_json::from_slice(data).ok()
    } else {
        None
    };
    let tokens = scan.tokens();
    Ok(Chunk {
        bytes: event,
        tokens,
        completed_response: None,
        parsed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bare_errors_are_terminal_across_protocols_and_chunk_boundaries() {
        for mode in [Mode::Messages, Mode::Responses, Mode::ChatCompletions] {
            for end in ["", "\n", "\r\n", "\r"] {
                let wire = format!(
                    ": hello\r\n\r\n  [{{\"error\":{{\"code\":400,\"status\":\"INVALID_ARGUMENT\"}}}}]{end}"
                );
                let input = wire
                    .as_bytes()
                    .chunks(1)
                    .map(|b| Ok(Bytes::copy_from_slice(b)));
                let events = validated(futures_util::stream::iter(input), mode, |_| {})
                    .collect::<Vec<_>>()
                    .await;
                assert_eq!(events.len(), 2);
                let event = events[1].as_ref().unwrap();
                assert_eq!(event.parsed.as_ref().unwrap()["error"]["code"], 400);
                assert!(event.bytes.starts_with(b"event: error\ndata: "));
            }
        }
    }

    #[tokio::test]
    async fn ordinary_lines_do_not_wait_for_more_data_or_turn_into_errors() {
        use futures_util::FutureExt;
        let first = Bytes::from_static(b"data: {");
        let input =
            futures_util::stream::iter([Ok(first.clone())]).chain(futures_util::stream::pending());
        let stream = bare_errors(input);
        pin_mut!(stream);
        assert_eq!(
            stream.next().now_or_never().unwrap().unwrap().unwrap(),
            first
        );
        for wire in [
            "data: {\"error\":\"standard\"}\n\n".to_owned(),
            "{\"choices\":[],\"error\":\"metadata\"}\n\n".to_owned(),
            "{\"error\":null}\n\n".to_owned(),
            format!(
                "{{\"error\":\"{}\"}}\n",
                "x".repeat(crate::routes::MAX_ERROR_PEEK_BYTES)
            ),
        ] {
            let input = wire
                .as_bytes()
                .chunks(5)
                .map(|b| Ok(Bytes::copy_from_slice(b)));
            let out = bare_errors(futures_util::stream::iter(input))
                .collect::<Vec<_>>()
                .await;
            assert_eq!(
                out.into_iter().flat_map(Result::unwrap).collect::<Vec<_>>(),
                wire.as_bytes()
            );
        }
    }

    #[tokio::test]
    async fn null_delta_preserves_previous_counts_and_sse_fields() {
        let wire = concat!(
            "event: message_start\rdata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":4,\"cache_read_input_tokens\":3}}}\r\r",
            "id: 17\revent: message_delta\rdata: {\"type\":\"message_delta\",\rdata: \"usage\":{\"cache_read_input_tokens\":null,\"output_tokens\":null}}\r\r",
            "event: message_stop\rdata: {\"type\":\"message_stop\"}\r\r"
        );
        let chunks = wire
            .as_bytes()
            .chunks(3)
            .map(|b| Ok(Bytes::copy_from_slice(b)));
        let events = validated(futures_util::stream::iter(chunks), Mode::Messages, |_| {})
            .collect::<Vec<_>>()
            .await;
        let mut t = Tokens::default();
        for c in &events {
            t.update(c.as_ref().unwrap().tokens);
        }
        assert_eq!(
            (t.input(), t.cache_read(), t.output()),
            (Some(7), Some(3), Some(0))
        );
        let bytes = &events[1].as_ref().unwrap().bytes;
        assert!(bytes.starts_with(b"id: 17\revent: message_delta\rdata: "));
        assert!(bytes.ends_with(b"\r\r"));
    }

    #[tokio::test]
    async fn messages_merge_cache_ttls_across_fragmented_crlf() {
        for total in ["", r#""cache_creation_input_tokens":50,"#] {
            let wire = format!(
                "event: message_start\r\ndata: {{\"type\":\"message_start\",\"message\":{{\"usage\":{{{total}\"input_tokens\":10,\"cache_creation\":{{\"ephemeral_5m_input_tokens\":20}}}}}}}}\r\n\r\n\
                event: message_delta\r\ndata: {{\"type\":\"message_delta\",\"usage\":{{\"output_tokens\":7,\"cache_creation\":{{\"ephemeral_1h_input_tokens\":30}}}}}}\r\n\r\n\
                event: message_stop\r\ndata: {{\"type\":\"message_stop\"}}\r\n\r\n"
            );
            let chunks = wire
                .as_bytes()
                .chunks(1)
                .map(|b| Ok(Bytes::copy_from_slice(b)));
            let stream = validated(futures_util::stream::iter(chunks), Mode::Messages, |e| {
                panic!("{e}")
            });
            pin_mut!(stream);
            let mut t = Tokens::default();
            while let Some(c) = stream.next().await {
                t.update(c.unwrap().tokens);
            }
            assert_eq!(
                (t.input(), t.output(), t.cache_write(), t.cache_write_1h()),
                (Some(60), Some(7), Some(50), 30)
            );
        }
    }

    #[test]
    fn zero_alloc_scanner_cache_creation_matches_json() {
        for data in [
            r#"{"usage":{"input_tokens":10,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":30}}}"#,
            r#"{"usage":{"input_tokens":10,"cache_creation_input_tokens":50,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":30}}}"#,
            r#"{"message":{"usage":{"input_tokens":10,"cache_creation_input_tokens":1,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":18446744073709551615}}}}"#,
            r#"{"usage":{"input_tokens":10,"cache_creation":{"ephemeral_5m_input_tokens":-1,"ephemeral_1h_input_tokens":"30","extra":{"ephemeral_1h_input_tokens":40}},"prompt_tokens_details":{"ephemeral_1h_input_tokens":60}}}"#,
            r#"{"usage":{"input_tokens":10,"cache_creation":{"ephemeral_5m_input_tokens":18446744073709551616,"ephemeral_1h_input_tokens":2}}}"#,
        ] {
            let t = serde_json::from_str::<MessagesChunkScan>(data)
                .unwrap()
                .tokens();
            let expected = Tokens::from_json(&serde_json::from_str(data).unwrap());
            assert_eq!(
                (t.input(), t.cache_write(), t.cache_write_1h()),
                (
                    expected.input(),
                    expected.cache_write(),
                    expected.cache_write_1h()
                )
            );
        }
    }

    #[tokio::test]
    async fn default_mode_drops_large_undelimited_tail_on_eof() {
        let chunks = futures_util::stream::iter([
            Ok(Bytes::from_static(b"data: {")),
            Ok(Bytes::from(vec![b' '; CHUNK])),
        ]);
        let events = validated(chunks, Mode::Default, |reason| {
            assert_eq!(reason, "incomplete_sse_stream");
        });
        pin_mut!(events);
        assert!(matches!(events.next().await, Some(Err(_))));
        assert!(events.next().await.is_none());
    }

    #[test]
    fn fragmented_event_charges_only_allocated_chunks() {
        let mut event = PartialEvent::default();
        let report = |reason| panic!("{reason}");
        for _ in 0..16 {
            event.append(&[1; CHUNK], &report).unwrap();
        }
        assert!(event.permit.is_none());
        event.append(&[2], &report).unwrap();
        assert_eq!(event.permit.as_ref().unwrap().num_permits(), 17 * CHUNK);
        event.append(&[3; CHUNK], &report).unwrap();
        assert_eq!(event.permit.as_ref().unwrap().num_permits(), 18 * CHUNK);
        let bytes = event.take();
        assert_eq!(bytes.len(), 17 * CHUNK + 1);
        assert_eq!(bytes[16 * CHUNK], 2);
        assert!(event.bytes.is_empty() && event.permit.is_none());
    }

    #[test]
    fn strict_ignored_rejects_non_value_scalars_without_dom() {
        for json in [
            r#"{"meta":"\ud800"}"#,
            r#"{"meta":"\udc00"}"#,
            r#"{"meta":1e999}"#,
            r#"{"meta":-1e999}"#,
        ] {
            assert!(
                serde_json::from_str::<StrictIgnored>(json).is_err(),
                "accepted {json}"
            );
        }
        for json in [
            r#"{"meta":"😀"}"#,
            r#"{"meta":1e-999}"#,
            r#"{"meta":[{"nested":true}]}"#,
        ] {
            assert!(
                serde_json::from_str::<StrictIgnored>(json).is_ok(),
                "rejected {json}"
            );
        }
    }
    use std::sync::{Arc, Mutex};

    async fn run_responses(chunks: Vec<io::Result<Bytes>>) -> (Vec<Bytes>, Option<&'static str>) {
        let reported = Arc::new(Mutex::new(None));
        let reported_c = Arc::clone(&reported);
        let stream = validated(
            futures_util::stream::iter(chunks),
            Mode::Responses,
            move |reason| {
                *reported_c.lock().unwrap() = Some(reason);
            },
        );
        let mut out = Vec::new();
        let mut saw_err = false;
        pin_mut!(stream);
        while let Some(item) = stream.next().await {
            match item {
                Ok(chunk) => out.push(chunk.bytes),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        let reason = *reported.lock().unwrap();
        assert_eq!(saw_err, reason.is_some());
        (out, reason)
    }

    #[tokio::test]
    async fn responses_sse_accepts_complete_lifecycle_and_rejects_truncation_or_violations() {
        let created = Bytes::from_static(
            b"event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"status\":\"in_progress\"}}\n\n",
        );
        let added = Bytes::from_static(
            b"event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"c1\",\"name\":\"f\",\"arguments\":\"\",\"status\":\"in_progress\"}}\n\n",
        );
        let delta = Bytes::from_static(
            b"event: response.function_call_arguments.delta\ndata: {\"type\":\"response.function_call_arguments.delta\",\"output_index\":0,\"item_id\":\"fc_1\",\"delta\":\"{\\\"a\\\":1}\"}\n\n",
        );
        let done_ok = Bytes::from_static(
            b"event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"c1\",\"name\":\"f\",\"arguments\":\"{\\\"a\\\":1}\",\"status\":\"completed\"}}\n\n",
        );
        let completed = Bytes::from_static(
            b"event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"status\":\"completed\",\"output\":[{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"c1\",\"name\":\"f\",\"arguments\":\"{\\\"a\\\":1}\",\"status\":\"completed\"}]}}\n\n",
        );

        // Complete valid lifecycle passes.
        let (out, err) = run_responses(vec![
            Ok(created.clone()),
            Ok(added.clone()),
            Ok(delta.clone()),
            Ok(done_ok.clone()),
            Ok(completed.clone()),
        ])
        .await;
        assert!(err.is_none());
        assert_eq!(out.len(), 5);

        // Truncated before response.completed fails with incomplete_responses_stream.
        let (_, err) = run_responses(vec![
            Ok(created.clone()),
            Ok(added.clone()),
            Ok(delta.clone()),
        ])
        .await;
        assert_eq!(err, Some("incomplete_responses_stream"));

        // response.completed while output item is still open fails.
        let (_, err) = run_responses(vec![
            Ok(created.clone()),
            Ok(added.clone()),
            Ok(completed.clone()),
        ])
        .await;
        assert_eq!(err, Some("responses_lifecycle_error"));

        // Event before response.created fails.
        let (_, err) = run_responses(vec![Ok(added.clone())]).await;
        assert_eq!(err, Some("responses_lifecycle_error"));

        // Malformed function_call arguments JSON fails.
        let bad_done = Bytes::from_static(
            b"event: response.output_item.done\ndata: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"c1\",\"name\":\"f\",\"arguments\":\"{\",\"status\":\"completed\"}}\n\n",
        );
        let (_, err) =
            run_responses(vec![Ok(created.clone()), Ok(added.clone()), Ok(bad_done)]).await;
        assert_eq!(err, Some("invalid_responses_sse"));

        // Event after response.completed fails.
        let (_, err) = run_responses(vec![
            Ok(created),
            Ok(added),
            Ok(done_ok),
            Ok(completed),
            Ok(delta),
        ])
        .await;
        assert_eq!(err, Some("responses_lifecycle_error"));
    }

    async fn run_messages(chunks: Vec<io::Result<Bytes>>) -> (Vec<Bytes>, Option<&'static str>) {
        let reported = Arc::new(Mutex::new(None));
        let reported_c = Arc::clone(&reported);
        let stream = validated(
            futures_util::stream::iter(chunks),
            Mode::Messages,
            move |reason| {
                *reported_c.lock().unwrap() = Some(reason);
            },
        );
        let mut out = Vec::new();
        let mut saw_err = false;
        pin_mut!(stream);
        while let Some(item) = stream.next().await {
            match item {
                Ok(chunk) => out.push(chunk.bytes),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        let reason = *reported.lock().unwrap();
        assert_eq!(saw_err, reason.is_some());
        (out, reason)
    }

    #[tokio::test]
    async fn messages_sse_accepts_complete_or_error_and_rejects_truncation() {
        let start = Bytes::from_static(
            b"event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n",
        );
        let delta = Bytes::from_static(
            b"event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n",
        );
        let stop =
            Bytes::from_static(b"event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n");
        let err_ev = Bytes::from_static(
            b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
        );

        let (out, err) = run_messages(vec![Ok(start.clone()), Ok(delta.clone()), Ok(stop)]).await;
        assert!(err.is_none());
        assert_eq!(out.len(), 3);

        let (out, err) = run_messages(vec![Ok(start.clone()), Ok(err_ev)]).await;
        assert!(err.is_none());
        assert_eq!(out.len(), 2);

        // Clean EOF after 2 chunks without message_stop fails with incomplete_messages_stream.
        let (out, err) = run_messages(vec![Ok(start.clone()), Ok(delta.clone())]).await;
        assert_eq!(err, Some("incomplete_messages_stream"));
        assert_eq!(out.len(), 2);

        // Mid-event truncation fails with incomplete_messages_stream.
        let partial = Bytes::from_static(b"event: content_block_delta\ndata: {\"type\":\"content");
        let (_, err) = run_messages(vec![Ok(start), Ok(partial)]).await;
        assert_eq!(err, Some("incomplete_messages_stream"));
    }

    async fn run_chat(chunks: Vec<io::Result<Bytes>>) -> (Vec<Bytes>, Option<&'static str>) {
        let reported = Arc::new(Mutex::new(None));
        let reported_c = Arc::clone(&reported);
        let stream = validated(
            futures_util::stream::iter(chunks),
            Mode::ChatCompletions,
            move |reason| {
                *reported_c.lock().unwrap() = Some(reason);
            },
        );
        let mut out = Vec::new();
        let mut saw_err = false;
        pin_mut!(stream);
        while let Some(item) = stream.next().await {
            match item {
                Ok(chunk) => out.push(chunk.bytes),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        let reason = *reported.lock().unwrap();
        assert_eq!(saw_err, reason.is_some());
        (out, reason)
    }

    #[tokio::test]
    async fn chat_sse_accepts_finish_reason_or_done_and_rejects_truncation() {
        let first = Bytes::from_static(
            b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
        );
        let finish = Bytes::from_static(
            b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
        );
        let usage = Bytes::from_static(
            b"data: {\"id\":\"chatcmpl_1\",\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"total_tokens\":12}}\n\n",
        );
        let done = Bytes::from_static(b"data: [DONE]\n\n");

        // Full stream with finish_reason + usage + [DONE] passes.
        let (out, err) = run_chat(vec![
            Ok(first.clone()),
            Ok(finish.clone()),
            Ok(usage.clone()),
            Ok(done.clone()),
        ])
        .await;
        assert!(err.is_none());
        assert_eq!(out.len(), 4);

        // Stream ending with finish_reason (without [DONE]) passes.
        let (out, err) = run_chat(vec![Ok(first.clone()), Ok(finish)]).await;
        assert!(err.is_none());
        assert_eq!(out.len(), 2);

        // Stream ending with [DONE] passes.
        let (out, err) = run_chat(vec![Ok(first.clone()), Ok(done)]).await;
        assert!(err.is_none());
        assert_eq!(out.len(), 2);

        // Clean EOF after first delta chunk without finish_reason or [DONE] fails.
        let (out, err) = run_chat(vec![Ok(first.clone())]).await;
        assert_eq!(err, Some("incomplete_chat_stream"));
        assert_eq!(out.len(), 1);

        // Mid-event truncation fails with incomplete_chat_stream.
        let partial = Bytes::from_static(b"data: {\"id\":\"chatcmpl_1\",\"choices\":[{\"delta\":");
        let (_, err) = run_chat(vec![Ok(first), Ok(partial)]).await;
        assert_eq!(err, Some("incomplete_chat_stream"));
    }

    #[tokio::test]
    async fn slice_scanner_handles_crlf_cr_splits_empty_chunks_and_max_event_bytes() {
        let payload = concat!(
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"},\"finish_reason\":null}]}\r\n\r\n",
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"b\"},\"finish_reason\":\"stop\"}]}\r\r",
            "data: [DONE]\n\n"
        );
        // Single multi-event chunk (zero-copy slice path).
        let (out_single, err) = run_chat(vec![Ok(Bytes::from_static(payload.as_bytes()))]).await;
        assert!(err.is_none());
        assert_eq!(out_single.len(), 3);

        // Split at every 1-byte boundary with interleaved empty chunks.
        let mut one_byte_chunks = Vec::new();
        for b in payload.as_bytes() {
            one_byte_chunks.push(Ok(Bytes::copy_from_slice(&[*b])));
            one_byte_chunks.push(Ok(Bytes::new()));
        }
        let (out_split, err) = run_chat(one_byte_chunks).await;
        assert!(err.is_none());
        assert_eq!(out_split, out_single);

        // Split at every 2-byte boundary (splits inside \r\n and \r\r).
        let two_byte_chunks: Vec<_> = payload
            .as_bytes()
            .chunks(2)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        let (out_two, err) = run_chat(two_byte_chunks).await;
        assert!(err.is_none());
        assert_eq!(out_two, out_single);

        for size in [MAX_EVENT_BYTES - 1, MAX_EVENT_BYTES, MAX_EVENT_BYTES + 1] {
            let mut event = Vec::with_capacity(size);
            event.push(b':');
            event.resize(size - 4, b'x');
            event.extend_from_slice(b"\r\n\r\n");
            let bytes = Bytes::from(event);
            let (out, err) = run_chat(vec![
                Ok(bytes.slice(..size - 3)),
                Ok(bytes.slice(size - 3..size - 1)),
                Ok(bytes.slice(size - 1..)),
                Ok(Bytes::from_static(b"data: [DONE]\n\n")),
            ])
            .await;
            if size <= MAX_EVENT_BYTES {
                assert_eq!(err, None);
                assert!(out[0] == bytes);
            } else {
                assert_eq!(err, Some("sse_event_too_large"));
                assert!(out.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn large_tool_deltas_and_multiline_data_survive_split_crlf() {
        for size in [1_258_292, 4 << 20, 8 << 20] {
            let args = serde_json::json!({"code":"x".repeat(size)}).to_string();
            let delta = serde_json::json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call","function":{"name":"write","arguments":args}}]}}]});
            let event = format!("data: {delta}\r\n\r\n");
            let bytes = Bytes::from(event);
            let mut chunks: Vec<_> = bytes[..bytes.len() - 3]
                .chunks(8191)
                .map(|c| Ok(Bytes::copy_from_slice(c)))
                .collect();
            chunks.push(Ok(Bytes::from_static(b"\n\r")));
            chunks.push(Ok(Bytes::from_static(b"\ndata: [DONE]\n\n")));
            let (out, err) = run_chat(chunks).await;
            assert_eq!(err, None);
            assert!(out[0] == bytes);
        }
        let pad = " ".repeat(700_000);
        let event = Bytes::from(format!(
            "data: {{\"choices\":{pad}\r\ndata: {pad}[]}}\r\n\r\n"
        ));
        let (out, err) = run_chat(vec![
            Ok(event.clone()),
            Ok(Bytes::from_static(b"data: [DONE]\n\n")),
        ])
        .await;
        assert_eq!(err, None);
        assert!(out[0] == event);
    }

    #[tokio::test]
    async fn zero_alloc_scanner_extracts_tokens_rejects_bad_utf8_and_handles_lenient_shapes() {
        // Invalid UTF-8 in data: or event: is rejected across modes.
        let bad_utf8 =
            Bytes::from_static(b"data: {\"choices\":[{\"delta\":{\"content\":\"\xff\xfe\"}}]}\n\n");
        let (_, err) = run_chat(vec![Ok(bad_utf8.clone())]).await;
        assert_eq!(err, Some("invalid_sse_utf8"));

        let (_, err) = run_messages(vec![Ok(bad_utf8)]).await;
        assert_eq!(err, Some("invalid_sse_utf8"));

        // Lenient JSON shapes (nulls, wrong field types, cache tokens, escaped strings) extract tokens accurately.
        let reported = Arc::new(Mutex::new(None));
        let reported_c = Arc::clone(&reported);
        let chunks = vec![
            Ok(Bytes::from_static(
                b"data: {\"choices\":[{\"index\":\"bad\",\"delta\":{\"tool_calls\":[{\"id\":\"\",\"function\":{\"name\":\"fn_1\",\"arguments\":\"{\\\"k\\\":\\\"v\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
            )),
            Ok(Bytes::from_static(
                b"data: {\"choices\":[{\"index\":0,\"delta\":null,\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":25,\"total_tokens\":125,\"prompt_tokens_details\":{\"cached_tokens\":40}}}\n\n",
            )),
            Ok(Bytes::from_static(b"data: [DONE]\n\n")),
        ];
        let stream = validated(
            futures_util::stream::iter(chunks),
            Mode::ChatCompletions,
            move |r| *reported_c.lock().unwrap() = Some(r),
        );
        let mut collected = Vec::new();
        pin_mut!(stream);
        while let Some(item) = stream.next().await {
            collected.push(item.unwrap());
        }
        assert!(reported.lock().unwrap().is_none());
        assert_eq!(collected.len(), 3);
        assert_eq!(collected[1].tokens.input(), Some(100));
        assert_eq!(collected[1].tokens.output(), Some(25));
        assert_eq!(collected[1].tokens.cache_read(), Some(40));
    }
}
