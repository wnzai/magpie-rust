//! Explicit Messages <-> Chat and Messages <-> Responses adapters. Unknown semantics fail closed.
pub mod responses_chat;

use crate::{sessions::HistoryReader, usage::Chunk, *};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::Value as V;
use std::{borrow::Cow, fmt::Write as _, io};

/// Zero-DOM JSON deserializer with serde_json::Value-compatible scalar validation.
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

/// Writes a JSON string literal directly into the SSE buffer.
#[inline(never)]
fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    crate::privacy::push_json_escaped(out, s);
    out.push('"');
}

#[inline]
fn emit_anthropic_block_stop(out: &mut String, index: usize) {
    let _ = write!(
        out,
        "event: content_block_stop\ndata: {{\"type\":\"content_block_stop\",\"index\":{index}}}\n\n"
    );
}

#[inline]
fn emit_anthropic_text_start(out: &mut String, index: usize) {
    let _ = write!(
        out,
        "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":{index},\"content_block\":{{\"type\":\"text\",\"text\":\"\"}}}}\n\n"
    );
}

#[inline]
fn emit_anthropic_thinking_start(out: &mut String, index: usize) {
    let _ = write!(
        out,
        "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":{index},\"content_block\":{{\"type\":\"thinking\",\"thinking\":\"\"}}}}\n\n"
    );
}

#[inline]
fn emit_anthropic_text_delta(out: &mut String, index: usize, text: &str) {
    out.reserve(text.len() + 112);
    let _ = write!(
        out,
        "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":{index},\"delta\":{{\"type\":\"text_delta\",\"text\":"
    );
    push_json_str(out, text);
    out.push_str("}}\n\n");
}

#[inline]
fn emit_anthropic_thinking_delta(out: &mut String, index: usize, thinking: &str) {
    out.reserve(thinking.len() + 120);
    let _ = write!(
        out,
        "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":{index},\"delta\":{{\"type\":\"thinking_delta\",\"thinking\":"
    );
    push_json_str(out, thinking);
    out.push_str("}}\n\n");
}

#[inline]
fn emit_anthropic_input_json_delta(out: &mut String, index: usize, fragment: &str) {
    out.reserve(fragment.len() + 128);
    let _ = write!(
        out,
        "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":{index},\"delta\":{{\"type\":\"input_json_delta\",\"partial_json\":"
    );
    push_json_str(out, fragment);
    out.push_str("}}\n\n");
}

/// Zero-DOM deserializer for hot-path OpenAI Chat SSE text/thinking delta chunks.
struct NonNullPresence(bool);

impl<'de> de::Deserialize<'de> for NonNullPresence {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = NonNullPresence;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(NonNullPresence(false))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(NonNullPresence(false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(NonNullPresence(true))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(NonNullPresence(true))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(NonNullPresence(true))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(NonNullPresence(true))
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(NonNullPresence(true))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(NonNullPresence(true))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(NonNullPresence(true))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptCowStr<'de>(Option<Cow<'de, str>>);

impl<'de> de::Deserialize<'de> for OptCowStr<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptCowStr<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Borrowed(v))))
            }
            fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Owned(v.to_owned()))))
            }
            fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptCowStr(Some(Cow::Owned(v))))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptCowStr(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(OptCowStr(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(OptCowStr(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct ChatDeltaFast<'de> {
    content: Option<Cow<'de, str>>,
    reasoning_content: Option<Cow<'de, str>>,
    reasoning: Option<Cow<'de, str>>,
    has_tool_calls: bool,
}

impl<'de> de::Deserialize<'de> for ChatDeltaFast<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChatDeltaFast<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("delta object")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(ChatDeltaFast::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut d = ChatDeltaFast::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "content" => d.content = map.next_value::<OptCowStr<'de>>()?.0,
                        "reasoning_content" => {
                            d.reasoning_content = map.next_value::<OptCowStr<'de>>()?.0;
                        }
                        "reasoning" => d.reasoning = map.next_value::<OptCowStr<'de>>()?.0,
                        "tool_calls" => d.has_tool_calls |= map.next_value::<NonNullPresence>()?.0,
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(d)
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[derive(Default)]
struct ChatChoiceFast<'de> {
    delta: ChatDeltaFast<'de>,
    has_finish_reason: bool,
}

impl<'de> de::Deserialize<'de> for ChatChoiceFast<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChatChoiceFast<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("choice object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut c = ChatChoiceFast::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "delta" => c.delta = map.next_value::<ChatDeltaFast<'de>>()?,
                        "finish_reason" => {
                            c.has_finish_reason |= map.next_value::<NonNullPresence>()?.0;
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(c)
            }
        }
        deserializer.deserialize_map(V)
    }
}

#[derive(Default)]
struct SmallChatChoices<'de> {
    present: bool,
    count: usize,
    first: Option<ChatChoiceFast<'de>>,
}

impl<'de> de::Deserialize<'de> for SmallChatChoices<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = SmallChatChoices<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("choices array")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = SmallChatChoices {
                    present: true,
                    count: 0,
                    first: None,
                };
                if let Some(first) = seq.next_element::<ChatChoiceFast<'de>>()? {
                    out.count = 1;
                    out.first = Some(first);
                    while seq.next_element::<StrictIgnored>()?.is_some() {
                        out.count += 1;
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_seq(V)
    }
}

#[derive(Default)]
struct ChatFastEvent<'de> {
    has_error: bool,
    has_usage: bool,
    choices: SmallChatChoices<'de>,
}

impl<'de> de::Deserialize<'de> for ChatFastEvent<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChatFastEvent<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("chat completion chunk object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = ChatFastEvent::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "error" => out.has_error |= map.next_value::<NonNullPresence>()?.0,
                        "usage" => out.has_usage |= map.next_value::<NonNullPresence>()?.0,
                        "choices" => out.choices = map.next_value::<SmallChatChoices<'de>>()?,
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(V)
    }
}

#[derive(Default)]
struct ResponsesFastEvent<'de> {
    has_error: bool,
    kind: Option<Cow<'de, str>>,
    output_index: Option<u64>,
    delta: Option<Cow<'de, str>>,
}

impl<'de> de::Deserialize<'de> for ResponsesFastEvent<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ResponsesFastEvent<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("responses SSE event")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = ResponsesFastEvent::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "error" => out.has_error |= map.next_value::<NonNullPresence>()?.0,
                        "type" => out.kind = map.next_value::<OptCowStr<'de>>()?.0,
                        "output_index" => out.output_index = map.next_value::<Option<u64>>()?,
                        "delta" => out.delta = map.next_value::<OptCowStr<'de>>()?.0,
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(V)
    }
}

#[derive(Default)]
struct AnthropicInnerDeltaFast<'de> {
    kind: Option<Cow<'de, str>>,
    text: Option<Cow<'de, str>>,
    thinking: Option<Cow<'de, str>>,
    signature: Option<Cow<'de, str>>,
    partial_json: Option<Cow<'de, str>>,
}

impl<'de> de::Deserialize<'de> for AnthropicInnerDeltaFast<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = AnthropicInnerDeltaFast<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("anthropic delta object")
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(AnthropicInnerDeltaFast::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = AnthropicInnerDeltaFast::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "type" => out.kind = map.next_value::<OptCowStr<'de>>()?.0,
                        "text" => out.text = map.next_value::<OptCowStr<'de>>()?.0,
                        "thinking" => out.thinking = map.next_value::<OptCowStr<'de>>()?.0,
                        "signature" => out.signature = map.next_value::<OptCowStr<'de>>()?.0,
                        "partial_json" => out.partial_json = map.next_value::<OptCowStr<'de>>()?.0,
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

#[derive(Default)]
struct AnthropicFastEvent<'de> {
    has_error: bool,
    kind: Option<Cow<'de, str>>,
    index: Option<u64>,
    delta: Option<AnthropicInnerDeltaFast<'de>>,
}

impl<'de> de::Deserialize<'de> for AnthropicFastEvent<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = AnthropicFastEvent<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("anthropic SSE event")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut out = AnthropicFastEvent::default();
                while let Some(key) = map.next_key::<crate::sse::Key<'de>>()? {
                    match key.as_ref() {
                        "error" => out.has_error |= map.next_value::<NonNullPresence>()?.0,
                        "type" => out.kind = map.next_value::<OptCowStr<'de>>()?.0,
                        "index" => out.index = map.next_value::<Option<u64>>()?,
                        "delta" => {
                            out.delta = Some(map.next_value::<AnthropicInnerDeltaFast<'de>>()?)
                        }
                        _ => {
                            let _ = map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(V)
    }
}

pub(crate) fn extract_sse_data(raw: &[u8]) -> Option<Cow<'_, str>> {
    let s = std::str::from_utf8(raw)
        .ok()?
        .trim_start_matches('\u{feff}');
    let mut data: Option<Cow<'_, str>> = None;
    for line in s.split(['\r', '\n']) {
        if let Some(value) = line.strip_prefix("data:") {
            let trimmed = value.strip_prefix(' ').unwrap_or(value);
            match &mut data {
                None => data = Some(Cow::Borrowed(trimmed)),
                Some(existing) => {
                    let buf = existing.to_mut();
                    buf.push('\n');
                    buf.push_str(trimmed);
                }
            }
        }
    }
    Some(data.unwrap_or(Cow::Borrowed("")))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    MessagesToChat,
    MessagesToResponses,
    ChatToMessages,
    ResponsesToMessages,
    ResponsesToChat,
    GeminiToMessages,
    GeminiToChat,
}

/// Only echo known diagnostic phrases. Free-form provider text can contain
/// credentials, user prompts, or account identifiers, even inside error.message.
pub fn safe_summary(bytes: &[u8]) -> String {
    let Ok(body) = serde_json::from_slice::<V>(bytes) else {
        return String::new();
    };
    let Some(message) = body
        .pointer("/error/message")
        .or_else(|| body.get("message"))
        .and_then(V::as_str)
    else {
        return String::new();
    };
    let lower = message.to_ascii_lowercase();
    let phrases = [
        "access denied",
        "invalid api key",
        "invalid x-api-key",
        "authentication failed",
        "rate limit exceeded",
        "too many requests",
        "insufficient quota",
        "insufficient credits",
        "model not found",
        "model is not supported",
        "invalid model",
        "context length exceeded",
        "prompt is too long",
        "invalid request",
        "overloaded",
        "service unavailable",
        "internal server error",
        "permission denied",
    ];
    phrases
        .into_iter()
        .filter(|p| lower.contains(p))
        .collect::<Vec<_>>()
        .join(", ")
        .chars()
        .take(200)
        .collect()
}

pub fn invalid_field(mode: Mode, v: &V) -> &'static str {
    let fields: &[&str] = match mode {
        Mode::MessagesToChat | Mode::ResponsesToChat | Mode::GeminiToChat => {
            &["id", "model", "choices"]
        }
        Mode::MessagesToResponses => &["id", "model", "output"],
        _ => &["id", "model", "type", "role", "content", "stop_reason"],
    };
    for &field in fields {
        let valid = match field {
            "output" => v[field].is_array(),
            "choices" | "content" => v[field].as_array().is_some_and(|a| !a.is_empty()),
            _ => v[field].as_str().is_some_and(|s| !s.is_empty()),
        };
        if !valid {
            return field;
        }
    }
    match mode {
        Mode::MessagesToChat | Mode::ResponsesToChat | Mode::GeminiToChat => {
            "choices[0].message, finish_reason or usage"
        }
        Mode::MessagesToResponses => "output or usage",
        _ => "content, stop_reason or usage",
    }
}

pub fn diagnostic(
    mode: Mode,
    status: StatusCode,
    code: &str,
    detail: &str,
    members: usize,
) -> Response {
    if matches!(mode, Mode::GeminiToChat | Mode::GeminiToMessages) {
        return crate::gemini::error_response(status);
    }
    let group = if members > 0 {
        format!("All {members} attempted group members failed. Last failure: ")
    } else {
        String::new()
    };
    let mut error = json!({"message":format!("Magpie-Rust: {group}{detail}"),"code":code});
    let body = if matches!(mode, Mode::MessagesToChat | Mode::MessagesToResponses) {
        error["type"] = json!(messages_kind(status));
        json!({"type":"error","error":error})
    } else {
        error["type"] = json!(openai_kind(status));
        json!({"error":error})
    };
    (status, Json(body)).into_response()
}

pub fn mismatch(mode: Mode, stream: bool, members: usize) -> Response {
    let detail = if stream {
        "Expected an event stream (text/event-stream), but the upstream returned a non-streaming response. Check the provider's streaming support or set stream=false."
    } else {
        "Expected JSON, but the upstream returned an event stream (text/event-stream). Check the provider settings or set stream=true."
    };
    diagnostic(
        mode,
        StatusCode::BAD_GATEWAY,
        "upstream_content_type_mismatch",
        detail,
        members,
    )
}

pub(crate) fn messages_kind(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        _ => "api_error",
    }
}
pub(crate) fn openai_kind(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        _ => "server_error",
    }
}
pub fn error(status: StatusCode) -> Response {
    mode_error(Mode::MessagesToChat, status)
}
pub fn chat_error(status: StatusCode) -> Response {
    mode_error(Mode::ChatToMessages, status)
}
pub fn responses_error(status: StatusCode) -> Response {
    mode_error(Mode::ResponsesToMessages, status)
}

/// Returns a bounded, control-character-free diagnostic for a successful
/// streaming response that did not use Server-Sent Events.
pub fn responses_stream_content_type_error(content_type: &str) -> Response {
    let sanitized = sanitize_content_type(content_type);
    let shown = if sanitized.trim().is_empty() {
        "(missing)".to_owned()
    } else {
        sanitized
    };
    (
        StatusCode::BAD_GATEWAY,
        Json(json!({"error": {"message": format!(
            "Magpie-Rust: upstream returned {shown} instead of text/event-stream for a streaming Responses request",
        ), "type": "server_error", "code": "invalid_upstream_content_type"}})),
    )
        .into_response()
}

fn sanitize_content_type(content_type: &str) -> String {
    content_type
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect()
}

pub fn responses_reject(reason: &'static str, detail: &'static str) -> Response {
    responses_reject_message(reason, detail)
}

pub fn responses_reject_message(reason: &'static str, detail: &str) -> Response {
    let mut response = (
        StatusCode::BAD_REQUEST,
        [("x-should-retry", "false")],
        Json(json!({
            "error": {
                "message": format!("Magpie-Rust: Responses bridge rejected request: {detail}"),
                "type": "invalid_request_error",
                "code": reason,
            }
        })),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(reason));
    response
}

pub fn mode_error(mode: Mode, status: StatusCode) -> Response {
    request_failure(mode, status, 0)
}

pub fn request_failure(mode: Mode, status: StatusCode, members: usize) -> Response {
    let (code, detail) = match status {
        StatusCode::GATEWAY_TIMEOUT => (
            "upstream_timeout",
            "upstream did not send response headers before the gateway timeout (504 Gateway Timeout). Request was not replayed to avoid duplicate billing; retry or raise --upstream-timeout-secs.",
        ),
        StatusCode::UNAUTHORIZED => (
            "authentication_error",
            "authentication failed. Check the provider API key.",
        ),
        StatusCode::BAD_GATEWAY => (
            "upstream_connection_failed",
            "could not connect to the upstream. Check the provider address and network, then retry.",
        ),
        _ => (
            "invalid_request_error",
            "could not translate the request. Check the model, messages and supported parameters.",
        ),
    };
    diagnostic(mode, status, code, detail, members)
}
pub type BridgeReject = (&'static str, &'static str);

const STRICT_TOOL_INSTRUCTION: &str = "[Tool Schema Constraint] Follow all provided tool input_schema definitions strictly, including required fields, property types, and additionalProperties constraints.";

fn fields(v: &V, allowed: &str) -> Option<()> {
    v.as_object()?
        .keys()
        .all(|k| allowed.split_whitespace().any(|a| a == k))
        .then_some(())
}

// Claude Code can interleave a system turn with tool history and repeat
// the request's effort on that turn. Both OpenAI APIs take effort once per
// request. Only a redundant hint can be represented without changing it.
fn messages_role<'a>(message: &'a V, output_config: Option<&V>) -> Result<&'a str, BridgeReject> {
    if fields(message, "role content cache_control output_config").is_none() {
        return Err((
            "unsupported_messages_field",
            "message contains unsupported fields",
        ));
    }
    let role = message["role"]
        .as_str()
        .ok_or(("invalid_messages_request", "message requires a role"))?;
    if let Some(local) = message.get("output_config")
        && (role != "system"
            || fields(local, "effort").is_none()
            || !matches!(
                local["effort"].as_str(),
                Some("low" | "medium" | "high" | "xhigh" | "max")
            )
            || output_config.and_then(|root| root.get("effort")) != Some(&local["effort"]))
    {
        return Err((
            "unsupported_messages_field",
            "per-message output_config must mirror the request effort on a system message",
        ));
    }
    if role == "system"
        && !message["content"].is_string()
        && !message["content"].as_array().is_some_and(|blocks| {
            !blocks.is_empty()
                && blocks.iter().all(|block| {
                    block["type"] == "text"
                        && fields(block, "type text cache_control").is_some()
                        && block["text"].is_string()
                })
        })
    {
        return Err((
            "unsupported_messages_content",
            "inline system messages require a string or text blocks",
        ));
    }
    if !matches!(role, "assistant" | "user" | "system") {
        return Err(("invalid_messages_request", "unsupported message role"));
    }
    Ok(role)
}

// Anthropic marks ordinary client-side tools with caller.type=direct.
// Only this exact marker is redundant. A server-side caller has other semantics.
fn supported_tool_use_block(block: &V) -> bool {
    fields(block, "type id name input cache_control caller").is_some()
        && block
            .get("caller")
            .is_none_or(|caller| fields(caller, "type").is_some() && caller["type"] == "direct")
}

// Anthropic's per-tool streaming hint affects argument chunk boundaries,
// not the schema. OpenAI controls its own chunking. Never forward the hint.
fn supported_messages_tool_fields(tool: &V) -> bool {
    fields(tool,"name description input_schema cache_control type strict defer_loading eager_input_streaming").is_some()
        && tool.get("eager_input_streaming").is_none_or(V::is_boolean)
}

fn parse_data_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("data:")?;
    let (media_type, data) = rest.split_once(";base64,")?;
    if media_type.is_empty() || data.is_empty() {
        return None;
    }
    Some((media_type, data))
}

fn is_http_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn anthropic_image_to_url(b: &V) -> Result<String, BridgeReject> {
    if fields(b, "type source cache_control").is_none() {
        return Err((
            "unsupported_messages_content",
            "image block contains unsupported fields",
        ));
    }
    let src = b.get("source").and_then(V::as_object).ok_or((
        "invalid_messages_request",
        "image block is missing source object",
    ))?;
    match src.get("type").and_then(V::as_str) {
        Some("base64") => {
            if fields(&b["source"], "type media_type data").is_none() {
                return Err((
                    "unsupported_messages_content",
                    "base64 image source contains unsupported fields",
                ));
            }
            let media_type = src
                .get("media_type")
                .and_then(V::as_str)
                .filter(|s| s.starts_with("image/"))
                .ok_or((
                    "unsupported_messages_content",
                    "image base64 source requires an image/* media_type",
                ))?;
            let data = src
                .get("data")
                .and_then(V::as_str)
                .filter(|s| !s.is_empty())
                .ok_or((
                    "invalid_messages_request",
                    "image base64 source requires non-empty data",
                ))?;
            Ok(format!("data:{media_type};base64,{data}"))
        }
        Some("url") => {
            if fields(&b["source"], "type url").is_none() {
                return Err((
                    "unsupported_messages_content",
                    "url image source contains unsupported fields",
                ));
            }
            let url = src
                .get("url")
                .and_then(V::as_str)
                .filter(|u| is_http_url(u) || u.starts_with("data:image/"))
                .ok_or((
                    "unsupported_messages_content",
                    "image url source requires http(s) or data:image URL",
                ))?;
            Ok(url.to_owned())
        }
        _ => Err((
            "unsupported_messages_content",
            "unsupported Anthropic image source type",
        )),
    }
}

enum AnthropicDoc {
    Base64Pdf { filename: String, data_url: String },
    UrlPdf { filename: String, url: String },
    PlainText(String),
}

fn anthropic_document_to_file(b: &V) -> Result<AnthropicDoc, BridgeReject> {
    if fields(b, "type source cache_control citations context title").is_none() {
        return Err((
            "unsupported_messages_content",
            "document block contains unsupported fields",
        ));
    }
    let filename = b
        .get("title")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| {
            if s.to_ascii_lowercase().ends_with(".pdf") {
                s.to_owned()
            } else {
                format!("{s}.pdf")
            }
        })
        .unwrap_or_else(|| "document.pdf".to_owned());
    let src = b.get("source").and_then(V::as_object).ok_or((
        "invalid_messages_request",
        "document block is missing source object",
    ))?;
    match src.get("type").and_then(V::as_str) {
        Some("base64") => {
            if fields(&b["source"], "type media_type data").is_none() {
                return Err((
                    "unsupported_messages_content",
                    "base64 document source contains unsupported fields",
                ));
            }
            let media_type = src.get("media_type").and_then(V::as_str).ok_or((
                "invalid_messages_request",
                "document base64 source requires media_type",
            ))?;
            if media_type != "application/pdf" {
                return Err((
                    "unsupported_messages_content",
                    "only application/pdf base64 documents can be translated",
                ));
            }
            let data = src
                .get("data")
                .and_then(V::as_str)
                .filter(|s| !s.is_empty())
                .ok_or((
                    "invalid_messages_request",
                    "document base64 source requires non-empty data",
                ))?;
            Ok(AnthropicDoc::Base64Pdf {
                filename,
                data_url: format!("data:application/pdf;base64,{data}"),
            })
        }
        Some("url") => {
            if fields(&b["source"], "type url").is_none() {
                return Err((
                    "unsupported_messages_content",
                    "url document source contains unsupported fields",
                ));
            }
            let url = src
                .get("url")
                .and_then(V::as_str)
                .filter(|u| is_http_url(u))
                .ok_or((
                    "unsupported_messages_content",
                    "document url source requires http(s) URL",
                ))?;
            Ok(AnthropicDoc::UrlPdf {
                filename,
                url: url.to_owned(),
            })
        }
        Some("text") => {
            if fields(&b["source"], "type media_type data").is_none() {
                return Err((
                    "unsupported_messages_content",
                    "text document source contains unsupported fields",
                ));
            }
            let data = src.get("data").and_then(V::as_str).ok_or((
                "invalid_messages_request",
                "text document source requires data string",
            ))?;
            Ok(AnthropicDoc::PlainText(data.to_owned()))
        }
        _ => Err((
            "unsupported_messages_content",
            "unsupported Anthropic document source type",
        )),
    }
}

fn openai_image_url_to_anthropic(url: &str, code: &'static str) -> Result<V, BridgeReject> {
    if let Some((media_type, data)) = parse_data_url(url) {
        if !media_type.starts_with("image/") {
            return Err((code, "image data URL must have an image/* media type"));
        }
        return Ok(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": media_type,
                "data": data,
            }
        }));
    }
    if is_http_url(url) {
        return Ok(json!({
            "type": "image",
            "source": {
                "type": "url",
                "url": url,
            }
        }));
    }
    Err((
        code,
        "image_url must be an http(s) URL or base64 data:image/* URL",
    ))
}

fn openai_file_to_anthropic(file: &V, code: &'static str) -> Result<V, BridgeReject> {
    let obj = file
        .as_object()
        .ok_or((code, "file block must contain an object"))?;
    let title = obj
        .get("filename")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty());
    if let Some(file_data) = obj
        .get("file_data")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
    {
        let data = if let Some((media_type, b64)) = parse_data_url(file_data) {
            if media_type != "application/pdf" {
                return Err((code, "only application/pdf file_data can be translated"));
            }
            b64
        } else if !file_data.starts_with("data:")
            && title.is_some_and(|name| name.to_ascii_lowercase().ends_with(".pdf"))
        {
            file_data
        } else {
            return Err((
                code,
                "file_data must be a data:application/pdf;base64,... URL or bare base64 with a .pdf filename",
            ));
        };
        let mut doc = json!({
            "type": "document",
            "source": {
                "type": "base64",
                "media_type": "application/pdf",
                "data": data,
            }
        });
        if let Some(t) = title {
            doc["title"] = json!(t);
        }
        return Ok(doc);
    }
    if let Some(file_url) = obj
        .get("file_url")
        .and_then(V::as_str)
        .filter(|u| is_http_url(u))
    {
        let mut doc = json!({
            "type": "document",
            "source": {
                "type": "url",
                "url": file_url,
            }
        });
        if let Some(t) = title {
            doc["title"] = json!(t);
        }
        return Ok(doc);
    }
    Err((
        code,
        "file block without inline PDF file_data or http(s) file_url (e.g. file_id) cannot be translated to Anthropic Messages",
    ))
}

fn structured_output_instruction(
    fmt: &V,
    is_chat_shape: bool,
    err_code: &'static str,
    invalid_code: &'static str,
) -> Result<Option<String>, BridgeReject> {
    let kind = fmt
        .get("type")
        .and_then(V::as_str)
        .ok_or((invalid_code, "format is missing string type"))?;
    match kind {
        "text" => {
            if fields(fmt, "type").is_none() {
                return Err((err_code, "text format contains unsupported fields"));
            }
            Ok(None)
        }
        "json_object" => {
            if fields(fmt, "type").is_none() {
                return Err((err_code, "json_object format contains unsupported fields"));
            }
            Ok(Some(
                "[Structured Output Constraint] You MUST respond with a single valid JSON object. Do not wrap the response in markdown code fences or include extra prose.".to_owned(),
            ))
        }
        "json_schema" => {
            let spec = if is_chat_shape {
                if fields(fmt, "type json_schema").is_none() {
                    return Err((err_code, "response_format contains unsupported fields"));
                }
                let js = fmt.get("json_schema").ok_or((
                    invalid_code,
                    "response_format json_schema is missing json_schema object",
                ))?;
                if fields(js, "name schema description strict").is_none() {
                    return Err((
                        err_code,
                        "response_format.json_schema contains unsupported fields",
                    ));
                }
                js
            } else {
                if fields(fmt, "type name schema description strict").is_none() {
                    return Err((
                        err_code,
                        "text.format json_schema contains unsupported fields",
                    ));
                }
                fmt
            };
            let name = spec
                .get("name")
                .and_then(V::as_str)
                .filter(|s| !s.is_empty())
                .ok_or((invalid_code, "json_schema format requires non-empty name"))?;
            let schema = spec
                .get("schema")
                .filter(|s| s.is_object())
                .ok_or((invalid_code, "json_schema format requires schema object"))?;
            if let Some(strict) = spec.get("strict").filter(|x| !x.is_null())
                && strict.as_bool().is_none()
            {
                return Err((invalid_code, "json_schema strict must be a boolean"));
            }
            let desc_part = match spec.get("description").filter(|x| !x.is_null()) {
                Some(d) => {
                    let s = d
                        .as_str()
                        .ok_or((invalid_code, "json_schema description must be a string"))?;
                    if s.is_empty() {
                        String::new()
                    } else {
                        format!(" ({s})")
                    }
                }
                None => String::new(),
            };
            Ok(Some(format!(
                "[Structured Output Constraint] You MUST respond with a single valid JSON value conforming strictly to the JSON Schema named \"{name}\"{desc_part}. Do not wrap the response in markdown code fences or include extra prose.\nJSON Schema:\n{schema}"
            )))
        }
        _ => Err((
            err_code,
            "unsupported structured output format for Anthropic Messages",
        )),
    }
}

fn is_openai_web_search_type(kind: &str) -> bool {
    matches!(
        kind,
        "web_search"
            | "web_search_preview"
            | "web_search_preview_2025_03_11"
            | "web_search_2025_08_26"
    )
}

fn openai_web_search_to_anthropic(t: &V, err_code: &'static str) -> Result<V, BridgeReject> {
    if fields(
        t,
        "type search_context_size user_location filters external_web_access",
    )
    .is_none()
    {
        return Err((
            err_code,
            "web_search tool contains unsupported fields for Anthropic Messages",
        ));
    }
    let mut out = json!({
        "type": "web_search_20250305",
        "name": "web_search",
    });
    if let Some(loc) = t.get("user_location").filter(|x| !x.is_null()) {
        let loc_obj = loc
            .as_object()
            .ok_or((err_code, "web_search user_location must be an object"))?;
        // Chat Completions wraps fields under `approximate`; Responses puts them flat.
        let flat = if let Some(inner) = loc_obj.get("approximate").and_then(V::as_object) {
            let mut m = inner.clone();
            m.insert("type".into(), json!("approximate"));
            V::Object(m)
        } else {
            loc.clone()
        };
        out["user_location"] = flat;
    }
    if let Some(filters) = t.get("filters").filter(|x| !x.is_null())
        && let Some(domains) = filters.get("allowed_domains").and_then(V::as_array)
        && !domains.is_empty()
    {
        out["allowed_domains"] = V::Array(domains.clone());
    }
    Ok(out)
}

fn anthropic_web_search_to_chat_options(t: &V) -> Result<V, BridgeReject> {
    if fields(
        t,
        "type name max_uses allowed_domains blocked_domains user_location cache_control",
    )
    .is_none()
    {
        return Err((
            "unsupported_messages_tool",
            "web_search_20250305 contains unsupported fields",
        ));
    }
    let mut opts = serde_json::Map::new();
    if let Some(loc) = t.get("user_location").filter(|x| !x.is_null()) {
        let loc_obj = loc.as_object().ok_or((
            "invalid_messages_request",
            "web_search user_location must be an object",
        ))?;
        let mut approx = serde_json::Map::new();
        for key in ["city", "region", "country", "timezone"] {
            if let Some(val) = loc_obj.get(key).filter(|x| !x.is_null()) {
                approx.insert(key.into(), val.clone());
            }
        }
        if !approx.is_empty() {
            opts.insert(
                "user_location".into(),
                json!({"type": "approximate", "approximate": approx}),
            );
        }
    }
    Ok(V::Object(opts))
}

fn anthropic_web_search_to_responses_tool(t: &V) -> Result<V, BridgeReject> {
    if fields(
        t,
        "type name max_uses allowed_domains blocked_domains user_location cache_control",
    )
    .is_none()
    {
        return Err((
            "unsupported_messages_tool",
            "web_search_20250305 contains unsupported fields",
        ));
    }
    let mut tool = json!({"type": "web_search_preview"});
    if let Some(loc) = t.get("user_location").filter(|x| !x.is_null()) {
        tool["user_location"] = loc.clone();
    }
    if let Some(domains) = t.get("allowed_domains").and_then(V::as_array)
        && !domains.is_empty()
    {
        tool["filters"] = json!({"allowed_domains": domains});
    }
    Ok(tool)
}

/// Claude Code starts its system prompt with a billing line of its own,
/// `x-anthropic-billing-header: cc_version=…; cc_entrypoint=…; cch=…;`, whose
/// `cch` changes on every request. Anthropic reads it; any other vendor's
/// model reads it as the prompt's first words, so a prefix cache keyed on
/// those words misses from the first byte on every turn, tool-result
/// continuations included (yetone/magpie#1600, #12130).
const BILLING_PREFIX: &str = "x-anthropic-billing-header:";

fn is_billing_field_name(key: &str) -> bool {
    matches!(key, "cc_version" | "cc_entrypoint" | "cc_workload" | "cch")
}

fn is_billing_line(line: &str) -> bool {
    if line.contains(['\n', '\r']) {
        return false;
    }
    let Some(rest) = line.strip_prefix(BILLING_PREFIX) else {
        return false;
    };
    let rest = rest.trim();
    let body = rest.strip_suffix(';').unwrap_or(rest).trim();
    if body.is_empty() {
        return false;
    }
    let mut has_billing_field = false;
    for part in body.split(';') {
        let part = part.trim();
        let Some((key, val)) = part.split_once('=') else {
            return false;
        };
        if !is_billing_field_name(key) || val.chars().any(char::is_whitespace) {
            return false;
        }
        if matches!(key, "cc_version" | "cch") && !val.is_empty() {
            has_billing_field = true;
        }
    }
    has_billing_field
}

/// If `text`'s first physical line is a Claude Code billing header, returns
/// the remainder after that first line (without its leading line breaks);
/// otherwise `None`.
fn strip_first_billing_line(text: &str) -> Option<&str> {
    if !text.starts_with(BILLING_PREFIX) {
        return None;
    }
    let (first_line, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first_line = first_line.strip_suffix('\r').unwrap_or(first_line);
    if is_billing_line(first_line) {
        Some(rest.trim_start_matches(['\r', '\n']))
    } else {
        None
    }
}

/// An Anthropic `system` value without Claude Code's leading billing line:
/// checks only the first physical line of `system` (a string or `blocks[0]`)
/// and strips it at most once. If stripping leaves `blocks[0]` empty, that
/// block is omitted; otherwise the remaining text of `blocks[0]` is kept as
/// is, and `blocks[1..]` are never inspected or modified. Returns `None`
/// when nothing changes, so the caller keeps the value it has.
pub(crate) fn system_without_billing_line(system: &V) -> Option<V> {
    match system {
        V::String(text) => strip_first_billing_line(text).map(|rest| V::String(rest.to_owned())),
        V::Array(blocks) => {
            let first = blocks.first()?;
            let text = (first.get("type").and_then(V::as_str) == Some("text"))
                .then(|| first.get("text").and_then(V::as_str))
                .flatten()?;
            let rest = strip_first_billing_line(text)?;
            let mut out = Vec::with_capacity(blocks.len());
            if !rest.is_empty() {
                let mut kept = first.clone();
                kept["text"] = V::String(rest.to_owned());
                out.push(kept);
            }
            out.extend_from_slice(&blocks[1..]);
            Some(V::Array(out))
        }
        _ => None,
    }
}

fn extract_anthropic_text_blocks(v: &V, sep: &str) -> Result<String, BridgeReject> {
    if v.is_null() {
        return Ok(String::new());
    }
    if let Some(s) = v.as_str() {
        return Ok(s.to_owned());
    }
    let blocks = v.as_array().ok_or((
        "invalid_messages_request",
        "content must be a string or array of content blocks",
    ))?;
    let mut parts = Vec::with_capacity(blocks.len());
    for b in blocks {
        let kind = b.get("type").and_then(V::as_str).ok_or((
            "invalid_messages_request",
            "content block is missing string type",
        ))?;
        if kind != "text" {
            return Err((
                "unsupported_messages_content",
                "non-text content blocks cannot be translated to Chat Completions",
            ));
        }
        if fields(b, "type text cache_control citations").is_none() {
            return Err((
                "unsupported_messages_content",
                "text block contains unsupported fields",
            ));
        }
        let text = b.get("text").and_then(V::as_str).ok_or((
            "invalid_messages_request",
            "text content block is missing text field",
        ))?;
        parts.push(text);
    }
    Ok(parts.join(sep))
}

fn anthropic_output_effort(output_config: Option<&V>) -> Result<Option<&V>, BridgeReject> {
    let Some(config) = output_config.filter(|x| !x.is_null()) else {
        return Ok(None);
    };
    let obj = config.as_object().ok_or((
        "invalid_messages_request",
        "output_config must be a JSON object",
    ))?;
    Ok(obj.get("effort").filter(|x| !x.is_null()))
}

fn anthropic_thinking_to_effort<'a>(
    thinking: Option<&V>,
    output_effort: Option<&'a str>,
) -> Result<Option<&'a str>, BridgeReject> {
    match thinking.filter(|x| !x.is_null()) {
        None => Ok(output_effort),
        Some(t) => {
            let obj = t
                .as_object()
                .ok_or(("invalid_messages_request", "thinking must be a JSON object"))?;
            match obj.get("type").and_then(V::as_str) {
                Some("disabled") => Ok(None),
                Some("adaptive") => Ok(Some(output_effort.unwrap_or("medium"))),
                Some("enabled") => {
                    if let Some(eff) = output_effort {
                        return Ok(Some(eff));
                    }
                    let budget = obj.get("budget_tokens").and_then(V::as_u64);
                    let mapped = match budget {
                        Some(n) if n <= 2048 => "low",
                        Some(n) if n <= 8192 => "medium",
                        Some(_) => "high",
                        None => "medium",
                    };
                    Ok(Some(mapped))
                }
                _ => Err((
                    "unsupported_messages_field",
                    "unsupported thinking configuration",
                )),
            }
        }
    }
}

fn messages_to_responses_effort<'a>(
    request: &'a serde_json::Map<String, V>,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<Option<&'a str>, BridgeReject> {
    let explicit = anthropic_output_effort(request.get("output_config"))?
        .map(|effort| {
            let value = effort.as_str().filter(|s| !s.trim().is_empty()).ok_or((
                "invalid_messages_request",
                "output_config.effort must be a non-empty string",
            ))?;
            matches!(
                value,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            )
            .then_some(value)
            .ok_or((
                "unsupported_messages_effort",
                "OpenAI Responses does not define this reasoning effort level",
            ))
        })
        .transpose()?;
    let effort = anthropic_thinking_to_effort(request.get("thinking"), explicit)?;
    let Some(effort) = effort else {
        return if explicit.is_some() {
            Err((
                "unsupported_messages_effort",
                "OpenAI Responses cannot translate an explicit effort with thinking disabled",
            ))
        } else {
            Ok(None)
        };
    };
    match target_caps.and_then(|caps| caps.supports_effort(effort)) {
        Some(true) => Ok(Some(effort)),
        Some(false) => Err((
            "unsupported_messages_effort",
            "The target Responses model's catalog does not advertise this reasoning effort",
        )),
        // Keep the existing Responses bridge contract for models whose
        // catalog has no reasoning information.
        None if matches!(
            effort,
            "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
        ) =>
        {
            Ok(Some(effort))
        }
        None => Err((
            "unverified_messages_effort",
            "Save a Responses model catalog that explicitly advertises this reasoning effort, or choose another target",
        )),
    }
}

fn messages_to_chat_effort<'a>(
    thinking: Option<&V>,
    output_config: Option<&'a V>,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<Option<&'a str>, BridgeReject> {
    let explicit = anthropic_output_effort(output_config)?
        .map(|effort| {
            let value = effort.as_str().filter(|s| !s.trim().is_empty()).ok_or((
                "invalid_messages_request",
                "output_config.effort must be a non-empty string",
            ))?;
            matches!(
                value,
                "none" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max"
            )
            .then_some(value)
            .ok_or((
                "unsupported_messages_effort",
                "OpenAI Chat does not define this reasoning effort level",
            ))
        })
        .transpose()?;
    let effort = anthropic_thinking_to_effort(thinking, explicit)?;
    let Some(effort) = effort else {
        return if explicit.is_some() {
            Err((
                "unsupported_messages_effort",
                "OpenAI Chat cannot translate an explicit effort with thinking disabled",
            ))
        } else {
            Ok(None)
        };
    };
    match target_caps.and_then(|caps| caps.supports_effort(effort)) {
        Some(true) | None => Ok(Some(effort)),
        Some(false) => Err((
            "unsupported_messages_effort",
            "The target Chat model's catalog does not advertise this reasoning effort",
        )),
    }
}

/// Reason code of an effort the target model cannot take; lib.rs names the
/// model in the message it sends.
pub(crate) const UNSUPPORTED_EFFORT: &str = "unsupported_reasoning_effort";

/// Fits an OpenAI reasoning level to the Anthropic Messages model `model`
/// is read as (`crate::model_caps::claude_thinking`), whatever provider
/// prefix or dated suffix it carries:
///
/// * a Claude from 4.6 on thinks adaptively and is asked the level itself in
///   `output_config.effort`, sharing the caller's output limit, so every
///   level it has goes through unchanged (`minimal`, which Anthropic lacks,
///   is its lowest, `low`); a level it lacks is refused by name;
/// * an older Claude, or a model the table does not know, takes a thinking
///   budget, one per level, always within an explicit output limit.
///
/// Explicit catalog declarations (`reasoning: false` or an explicit level
/// list) are respected before heuristic family defaults so configured
/// capability limits are never bypassed.
fn apply_anthropic_effort(
    out: &mut serde_json::Map<String, V>,
    model: &str,
    effort: &str,
    target_caps: Option<&crate::model_caps::ModelCaps>,
    max_tokens: &mut u64,
    explicit_max_tokens: bool,
) -> Result<(), BridgeReject> {
    use crate::model_caps::{ClaudeThinking, claude_thinking};
    if effort == "none" {
        return Ok(());
    }
    match claude_thinking(model) {
        Some(ClaudeThinking::Adaptive(levels)) => {
            let level = if effort == "minimal" { "low" } else { effort };
            if target_caps.and_then(|caps| caps.supports_effort(level)) == Some(false) {
                return Err((
                    UNSUPPORTED_EFFORT,
                    "the target model's catalog does not list this reasoning effort (or says the model does not reason); choose a level its catalog lists",
                ));
            }
            if !levels.contains(&level) {
                return Err((UNSUPPORTED_EFFORT, adaptive_refusal(effort)));
            }
            out.insert("thinking".into(), json!({"type": "adaptive"}));
            out.insert("output_config".into(), json!({"effort": level}));
            Ok(())
        }
        Some(ClaudeThinking::Budget) | None => {
            if target_caps.and_then(|caps| caps.supports_effort(effort)) == Some(false) {
                return Err((
                    UNSUPPORTED_EFFORT,
                    "the target model's catalog does not list this reasoning effort (or says the model does not reason); choose a level its catalog lists",
                ));
            }
            if let Some(thinking) =
                effort_to_anthropic_thinking(effort, max_tokens, explicit_max_tokens)?
            {
                out.insert("thinking".into(), thinking);
            }
            Ok(())
        }
    }
}

fn adaptive_refusal(effort: &str) -> &'static str {
    match effort {
        "xhigh" => {
            "Claude 4.6 models have no xhigh effort (it arrived with Claude 4.7); select high or max"
        }
        "ultra" => {
            "Claude has no equivalent for Codex ultra; select max for the highest Anthropic effort, or choose a model that supports ultra"
        }
        _ => "Claude does not define this reasoning effort; select low, medium, high, xhigh or max",
    }
}

/// Thinking budget per level for a model that takes budgets. Each level has
/// its own budget so `high`, `xhigh` and `max` stay distinct.
fn effort_to_anthropic_thinking(
    effort: &str,
    max_tokens: &mut u64,
    explicit_max_tokens: bool,
) -> Result<Option<V>, BridgeReject> {
    let budget = match effort {
        "none" => return Ok(None),
        "minimal" | "low" => 1024u64,
        "medium" => 4096u64,
        "high" => 8192u64,
        "xhigh" => 16384u64,
        "max" => 32768u64,
        "ultra" => {
            return Err((
                UNSUPPORTED_EFFORT,
                "Anthropic Messages has no equivalent for Codex ultra; select max, or choose a model that supports ultra",
            ));
        }
        _ => {
            return Err((
                UNSUPPORTED_EFFORT,
                "Anthropic Messages does not define this reasoning effort; select minimal, low, medium, high, xhigh or max",
            ));
        }
    };
    if !explicit_max_tokens && *max_tokens <= budget {
        *max_tokens = budget + 4096;
    }
    // Anthropic requires room for the minimum 1,024-token thinking budget
    // inside max_tokens. An explicit output limit is never raised: a budget
    // that does not fit is shrunk to fit it, and a limit of 1,024 tokens or
    // less leaves no room for thinking at all, so none is asked.
    if *max_tokens > budget {
        Ok(Some(json!({"type": "enabled", "budget_tokens": budget})))
    } else if *max_tokens > 1024 {
        Ok(Some(
            json!({"type": "enabled", "budget_tokens": *max_tokens - 1}),
        ))
    } else {
        Ok(None)
    }
}

pub fn request(bytes: &Bytes) -> Result<(Bytes, bool), BridgeReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_messages_request",
            "request is malformed or missing required fields",
        )
    })?;
    request_from_value(v)
}

pub fn request_from_value(v: V) -> Result<(Bytes, bool), BridgeReject> {
    request_from_value_with_caps(v, None)
}

pub fn request_from_value_with_caps(
    mut v: V,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<(Bytes, bool), BridgeReject> {
    let invalid = || {
        (
            "invalid_messages_request",
            "request is malformed or missing required fields",
        )
    };
    if fields(
        &v,
        "model messages system max_tokens temperature top_p top_k stream tools tool_choice stop_sequences thinking output_config metadata context_management cache_control service_tier speed",
    )
    .is_none()
    {
        return Err((
            "unsupported_messages_field",
            "request contains fields that cannot be translated to Chat Completions",
        ));
    }
    if v["model"].as_str().filter(|s| !s.is_empty()).is_none() {
        return Err(invalid());
    }
    if v["max_tokens"].as_u64().is_none_or(|n| n == 0) {
        return Err(invalid());
    }
    let mut messages = vec![];
    let obj = v.as_object_mut().ok_or_else(invalid)?;
    // Drop Anthropic-only metadata/caching/context controls that degrade safely.
    for dropped in [
        "cache_control",
        "metadata",
        "context_management",
        "top_k",
        "service_tier",
        "speed",
    ] {
        obj.remove(dropped);
    }
    let thinking = obj.remove("thinking");
    let output_config = obj.remove("output_config");
    let effort = messages_to_chat_effort(thinking.as_ref(), output_config.as_ref(), target_caps)?;
    if let Some(effort) = effort {
        obj.insert("reasoning_effort".into(), json!(effort));
    }
    if let Some(fmt) = output_config
        .as_ref()
        .and_then(|c| c.get("format"))
        .filter(|x| !x.is_null())
    {
        if fmt.get("type").and_then(V::as_str) == Some("json_schema") {
            let schema = fmt
                .get("schema")
                .filter(|s| s.is_object())
                .ok_or_else(invalid)?;
            obj.insert(
                "response_format".into(),
                json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": "output",
                        "schema": schema,
                        "strict": false,
                    }
                }),
            );
        } else {
            return Err((
                "unsupported_messages_field",
                "unsupported output_config.format for Chat Completions",
            ));
        }
    }
    let stream = obj
        .get("stream")
        .map_or(Some(false), V::as_bool)
        .ok_or_else(invalid)?;
    if stream {
        obj.insert("stream_options".into(), json!({"include_usage":true}));
    }
    if let Some(mut s) = obj.remove("system") {
        if let Some(cut) = system_without_billing_line(&s) {
            s = cut;
        }
        let sys_text = extract_anthropic_text_blocks(&s, "\n\n").map_err(|(code, detail)| {
            if code == "invalid_messages_request" {
                (
                    "unsupported_messages_system",
                    "system must be a string or array of text blocks",
                )
            } else {
                (code, detail)
            }
        })?;
        if !sys_text.is_empty() {
            messages.push(json!({"role":"system","content":sys_text}));
        }
    }
    if let Some(s) = obj.remove("stop_sequences") {
        obj.insert("stop".into(), s);
    }
    if let Some(tc) = obj.remove("tool_choice").filter(|x| !x.is_null()) {
        let tc_obj = tc.as_object().ok_or_else(invalid)?;
        let disable_parallel = tc_obj
            .get("disable_parallel_tool_use")
            .and_then(V::as_bool)
            .unwrap_or(false);
        let mapped = match tc_obj.get("type").and_then(V::as_str) {
            Some("auto") => json!("auto"),
            Some("any") => json!("required"),
            Some("none") => json!("none"),
            Some("tool") => {
                let name = tc_obj
                    .get("name")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                json!({"type":"function","function":{"name":name}})
            }
            _ => {
                return Err((
                    "unsupported_messages_tool",
                    "unsupported tool_choice mode for Chat Completions",
                ));
            }
        };
        obj.insert("tool_choice".into(), mapped);
        if disable_parallel {
            obj.insert("parallel_tool_calls".into(), json!(false));
        }
    }
    if let Some(tools) = obj.remove("tools") {
        let arr = tools.as_array().ok_or_else(invalid)?;
        let mut mapped_tools = Vec::with_capacity(arr.len());
        let mut web_search_options: Option<V> = None;
        for t in arr {
            if t.get("type").and_then(V::as_str) == Some("web_search_20250305") {
                web_search_options = Some(anthropic_web_search_to_chat_options(t)?);
                continue;
            }
            if !supported_messages_tool_fields(t) {
                return Err((
                    "unsupported_messages_tool",
                    "tool contains unsupported fields for Chat Completions",
                ));
            }
            if let Some(kind) = t.get("type").and_then(V::as_str)
                && kind != "custom"
            {
                return Err((
                    "unsupported_messages_tool",
                    "only custom function tools and web_search_20250305 can be translated to Chat Completions",
                ));
            }
            let name = t.get("name").and_then(V::as_str).ok_or_else(invalid)?;
            let schema = t.get("input_schema").and_then(V::as_object).ok_or((
                "unsupported_messages_tool",
                "tool is missing input_schema object",
            ))?;
            let mut f = json!({"name":name,"parameters":schema});
            if let Some(d) = t.get("description").filter(|x| !x.is_null()) {
                f["description"] = json!(d.as_str().ok_or_else(invalid)?);
            }
            if let Some(strict) = t.get("strict").filter(|x| !x.is_null()) {
                f["strict"] = json!(strict.as_bool().ok_or_else(invalid)?);
            }
            mapped_tools.push(json!({"type":"function","function":f}));
        }
        if !mapped_tools.is_empty() {
            obj.insert("tools".into(), V::Array(mapped_tools));
        }
        if let Some(ws) = web_search_options {
            obj.insert("web_search_options".into(), ws);
        }
    }
    let input = obj.remove("messages").ok_or_else(invalid)?;
    let input_arr = input.as_array().ok_or_else(invalid)?;
    if input_arr.is_empty() {
        return Err(invalid());
    }
    for m in input_arr {
        let role = messages_role(m, output_config.as_ref())?;
        if let Some(s) = m["content"].as_str() {
            messages.push(json!({"role": role, "content": s}));
            continue;
        }
        let mut text = vec![];
        let mut media_parts = vec![];
        let mut calls = vec![];
        let mut tool_msgs = vec![];
        let blocks = m["content"].as_array().ok_or_else(invalid)?;
        if blocks.is_empty() {
            return Err(invalid());
        }
        for b in blocks {
            match b["type"].as_str().ok_or_else(invalid)? {
                "text" => {
                    if fields(b, "type text cache_control citations").is_none() {
                        return Err((
                            "unsupported_messages_content",
                            "text block contains unsupported fields",
                        ));
                    }
                    let t = b["text"].as_str().ok_or_else(invalid)?;
                    text.push(t.to_owned());
                    media_parts.push(json!({"type": "text", "text": t}));
                }
                "image" if role == "user" => {
                    let url = anthropic_image_to_url(b)?;
                    media_parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
                }
                "document" if role == "user" => match anthropic_document_to_file(b)? {
                    AnthropicDoc::Base64Pdf { filename, data_url } => {
                        media_parts.push(json!({
                            "type": "file",
                            "file": {"filename": filename, "file_data": data_url}
                        }));
                    }
                    AnthropicDoc::PlainText(s) => {
                        text.push(s.clone());
                        media_parts.push(json!({"type": "text", "text": s}));
                    }
                    AnthropicDoc::UrlPdf { .. } => {
                        return Err((
                            "unsupported_messages_content",
                            "URL PDF documents require base64 file_data for OpenAI Chat Completions",
                        ));
                    }
                },
                "thinking" | "redacted_thinking" | "server_tool_use" | "web_search_tool_result"
                    if role == "assistant" =>
                {
                    // Safely degrade prior Anthropic thinking/server-search blocks when bridging to OpenAI Chat.
                }
                "tool_use" if role == "assistant" => {
                    if !supported_tool_use_block(b) {
                        return Err((
                            "unsupported_messages_content",
                            "tool_use block contains unsupported fields",
                        ));
                    }
                    b["input"].as_object().ok_or_else(invalid)?;
                    calls.push(json!({"id":b["id"].as_str().ok_or_else(invalid)?,"type":"function","function":{"name":b["name"].as_str().ok_or_else(invalid)?,"arguments":b["input"].to_string()}}));
                }
                "tool_result" if role == "user" => {
                    if fields(b, "type tool_use_id content is_error cache_control").is_none() {
                        return Err((
                            "unsupported_messages_content",
                            "tool_result block contains unsupported fields",
                        ));
                    }
                    let tool_use_id = b["tool_use_id"].as_str().ok_or_else(invalid)?;
                    let mut tr_text = Vec::new();
                    let mut tr_media = Vec::new();
                    match b.get("content") {
                        None | Some(V::Null) => {}
                        Some(V::String(s)) => tr_text.push(s.clone()),
                        Some(V::Array(arr)) => {
                            for tb in arr {
                                match tb.get("type").and_then(V::as_str).ok_or_else(invalid)? {
                                    "text" => {
                                        if fields(tb, "type text cache_control citations").is_none()
                                        {
                                            return Err((
                                                "unsupported_messages_content",
                                                "tool_result text block contains unsupported fields",
                                            ));
                                        }
                                        tr_text.push(
                                            tb["text"].as_str().ok_or_else(invalid)?.to_owned(),
                                        );
                                    }
                                    "image" => {
                                        let url = anthropic_image_to_url(tb)?;
                                        tr_media.push(json!({
                                            "type": "image_url",
                                            "image_url": {"url": url}
                                        }));
                                    }
                                    "document" => match anthropic_document_to_file(tb)? {
                                        AnthropicDoc::Base64Pdf { filename, data_url } => {
                                            tr_media.push(json!({
                                                "type": "file",
                                                "file": {"filename": filename, "file_data": data_url}
                                            }));
                                        }
                                        AnthropicDoc::PlainText(s) => tr_text.push(s),
                                        AnthropicDoc::UrlPdf { .. } => {
                                            return Err((
                                                "unsupported_messages_content",
                                                "URL PDF documents require base64 file_data for OpenAI Chat Completions",
                                            ));
                                        }
                                    },
                                    _ => {
                                        return Err((
                                            "unsupported_messages_content",
                                            "tool_result contains unsupported content block for Chat Completions",
                                        ));
                                    }
                                }
                            }
                        }
                        Some(_) => return Err(invalid()),
                    }
                    let content_text = if tr_text.is_empty() && !tr_media.is_empty() {
                        "[media attached in following user message]".to_owned()
                    } else {
                        tr_text.join("\n")
                    };
                    tool_msgs.push(
                        json!({"role":"tool","tool_call_id":tool_use_id,"content":content_text}),
                    );
                    if !tr_media.is_empty() {
                        media_parts.extend(tr_media);
                    }
                }
                _ => {
                    return Err((
                        "unsupported_messages_content",
                        "content block type cannot be translated to Chat Completions",
                    ));
                }
            }
        }
        messages.extend(tool_msgs);
        let has_media = media_parts
            .iter()
            .any(|p| p.get("type").and_then(V::as_str) != Some("text"));
        if has_media {
            messages.push(json!({"role": role, "content": media_parts}));
        } else if !text.is_empty() || !calls.is_empty() {
            let mut out = json!({"role":role,"content":text.concat()});
            if !calls.is_empty() {
                out["tool_calls"] = json!(calls);
            }
            messages.push(out);
        }
    }
    if messages.is_empty() {
        return Err(invalid());
    }
    obj.insert("messages".into(), json!(messages));
    Ok((v.to_string().into(), stream))
}
fn reason(v: &V, tools: bool) -> Option<&'static str> {
    match v.as_str()? {
        "stop" if !tools => Some("end_turn"),
        "length" => Some("max_tokens"),
        "tool_calls" if tools => Some("tool_use"),
        // A provider's safety filter ended the turn: Messages calls it a refusal.
        "content_filter" => Some("refusal"),
        _ => None,
    }
}
fn usage(v: &V) -> Option<V> {
    Some(
        json!({"input_tokens":v["prompt_tokens"].as_u64()?,"output_tokens":v["completion_tokens"].as_u64()?}),
    )
}
fn arguments(s: &str) -> Option<V> {
    let v: V = serde_json::from_str(s).ok()?;
    v.is_object().then_some(v)
}
fn extract_chat_reasoning(obj: &V) -> Option<&str> {
    obj.get("reasoning_content")
        .or_else(|| obj.get("reasoning"))
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
}
fn answer(v: V) -> Option<V> {
    if !v["error"].is_null() || v["choices"].as_array()?.len() != 1 {
        return None;
    }
    let c = &v["choices"][0];
    let m = &c["message"];
    let calls = m["tool_calls"].as_array();
    let mut blocks = Vec::with_capacity(
        usize::from(m["content"].is_string())
            + usize::from(extract_chat_reasoning(m).is_some())
            + calls.map_or(0, Vec::len),
    );
    if let Some(r) = extract_chat_reasoning(m) {
        blocks.push(json!({"type":"thinking","thinking":r}));
    }
    if let Some(s) = m["content"].as_str() {
        blocks.push(json!({"type":"text","text":s}));
    }
    let mut tools = false;
    if let Some(calls) = calls {
        for t in calls {
            tools = true;
            blocks.push(json!({"type":"tool_use","id":t["id"].as_str()?,"name":t["function"]["name"].as_str()?,"input":arguments(t["function"]["arguments"].as_str()?)?}));
        }
    }
    let stop_reason = reason(&c["finish_reason"], tools)?;
    if blocks.is_empty() && stop_reason != "refusal" {
        return None;
    }
    let mut msg = json!({"id":v["id"].as_str()?,"model":v["model"].as_str()?,"role":"assistant","type":"message","stop_reason":stop_reason,"stop_sequence":null});
    msg["content"] = V::Array(blocks);
    if !v["usage"].is_null() {
        msg["usage"] = usage(&v["usage"])?;
    }
    Some(msg)
}
/// Translates a pre-validated upstream JSON response value according to the active bridge mode.
pub fn translate_json_value(
    mode: Mode,
    value: V,
    previous_response_id: Option<&str>,
) -> Option<Bytes> {
    match mode {
        Mode::MessagesToChat => Some(answer(value)?.to_string().into()),
        Mode::MessagesToResponses => {
            Some(messages_from_responses_answer(value)?.to_string().into())
        }
        Mode::ChatToMessages => Some(chat_answer(value)?.to_string().into()),
        Mode::ResponsesToMessages => Some(responses_answer(value)?.to_string().into()),
        Mode::ResponsesToChat => {
            responses_chat::chat_to_responses_json(&value, previous_response_id)
        }
        Mode::GeminiToMessages => crate::gemini::from_anthropic_value(&value),
        Mode::GeminiToChat => crate::gemini::from_openai_chat_value(&value),
    }
}

#[derive(Default)]
struct Tool {
    id: String,
    name: String,
    args: String,
    // Chat may interleave tools. Messages requires sequential content blocks.
    boundaries: Vec<usize>,
}
impl Tool {
    fn start(&self, out: &mut String, index: usize) {
        out.reserve(self.id.len() + self.name.len() + 128);
        let _ = write!(
            out,
            "event: content_block_start\ndata: {{\"type\":\"content_block_start\",\"index\":{index},\"content_block\":{{\"type\":\"tool_use\",\"id\":"
        );
        push_json_str(out, &self.id);
        out.push_str(",\"name\":");
        push_json_str(out, &self.name);
        out.push_str(",\"input\":{}}}\n\n");
    }
    fn delta(out: &mut String, index: usize, fragment: &str) {
        emit_anthropic_input_json_delta(out, index, fragment);
    }
}

#[derive(Default)]
struct Events {
    started: bool,
    thinking: bool,
    thinking_closed: bool,
    text: bool,
    text_closed: bool,
    tools: std::collections::BTreeMap<usize, Tool>,
    tool_bytes: usize,
    fragments: usize,
    stop: Option<&'static str>,
    counts: Option<V>,
    done: bool,
}
fn emit(out: &mut String, v: V) {
    let _ = write!(
        out,
        "event: {}\ndata: {v}\n\n",
        v["type"].as_str().unwrap_or_default()
    );
}
impl Events {
    fn text_block_index(&self) -> usize {
        usize::from(self.thinking)
    }
    fn tool_block_offset(&self) -> usize {
        usize::from(self.thinking) + usize::from(self.text)
    }
    fn close_thinking(&mut self, out: &mut String) {
        if self.thinking && !self.thinking_closed {
            emit_anthropic_block_stop(out, 0);
            self.thinking_closed = true;
        }
    }
    fn close_text(&mut self, out: &mut String) {
        if self.text && !self.text_closed {
            emit_anthropic_block_stop(out, self.text_block_index());
            self.text_closed = true;
        }
    }
    fn push_chunk(&mut self, chunk: &mut Chunk) -> Option<String> {
        if let Some(v) = chunk.parsed.take() {
            return self.push_value(v);
        }
        self.push(&chunk.bytes)
    }
    fn push(&mut self, raw: &[u8]) -> Option<String> {
        let data = extract_sse_data(raw)?;
        if data.is_empty() {
            return Some(String::new());
        }
        if data.trim() == "[DONE]" {
            return self.finish();
        }
        if self.started
            && self.stop.is_none()
            && let Ok(fast) = serde_json::from_str::<ChatFastEvent<'_>>(&data)
            && !fast.has_error
            && !fast.has_usage
            && fast.choices.present
        {
            if fast.choices.count == 0 {
                return Some(String::new());
            }
            if fast.choices.count == 1
                && let Some(choice) = fast.choices.first
                && !choice.has_finish_reason
                && !choice.delta.has_tool_calls
            {
                let mut out = String::new();
                let reasoning = choice
                    .delta
                    .reasoning_content
                    .as_deref()
                    .or(choice.delta.reasoning.as_deref())
                    .filter(|s| !s.is_empty());
                if let Some(r) = reasoning {
                    if self.text || !self.tools.is_empty() {
                        return None;
                    }
                    if !self.thinking {
                        emit_anthropic_thinking_start(&mut out, 0);
                        self.thinking = true;
                    }
                    emit_anthropic_thinking_delta(&mut out, 0, r);
                }
                if let Some(t) = choice.delta.content.as_deref().filter(|s| !s.is_empty()) {
                    if !self.tools.is_empty() {
                        return None;
                    }
                    self.close_thinking(&mut out);
                    let idx = self.text_block_index();
                    if !self.text {
                        emit_anthropic_text_start(&mut out, idx);
                        self.text = true;
                    }
                    emit_anthropic_text_delta(&mut out, idx, t);
                }
                return Some(out);
            }
        }
        let v: V = serde_json::from_str(&data).ok()?;
        self.push_value(v)
    }
    /// Ends the Messages stream at `[DONE]` or EOF, once the Chat stream said why
    /// it stopped.
    fn finish(&mut self) -> Option<String> {
        let mut out = String::new();
        let mut d =
            json!({"type":"message_delta","delta":{"stop_reason":self.stop?,"stop_sequence":null}});
        // Anthropic SDKs update the initial usage object unconditionally.
        // A missing upstream count is zero on the wire only. Accounting
        // consumes the original upstream stream before translation.
        d["usage"] = self
            .counts
            .take()
            .unwrap_or_else(|| json!({"output_tokens":0}));
        emit(&mut out, d);
        emit(&mut out, json!({"type":"message_stop"}));
        self.done = true;
        Some(out)
    }
    fn push_value(&mut self, v: V) -> Option<String> {
        let mut out = String::new();
        if !v["error"].is_null() {
            return None;
        }
        if !v["usage"].is_null() {
            self.counts = Some(usage(&v["usage"])?);
        }
        let choices = v["choices"].as_array()?;
        if choices.is_empty() {
            return Some(out);
        }
        if choices.len() != 1 || self.stop.is_some() {
            return None;
        }
        if !self.started {
            emit(
                &mut out,
                json!({"type":"message_start","message":{"id":v["id"].as_str()?,"model":v["model"].as_str()?,"type":"message","role":"assistant","usage":{"input_tokens":0,"output_tokens":0},"content":[],"stop_reason":null,"stop_sequence":null}}),
            );
            self.started = true;
        }
        let c = &choices[0];
        let d = &c["delta"];
        if let Some(r) = extract_chat_reasoning(d) {
            if self.text || !self.tools.is_empty() {
                return None;
            }
            if !self.thinking {
                emit(
                    &mut out,
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
                );
                self.thinking = true;
            }
            emit(
                &mut out,
                json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":r}}),
            );
        }
        if let Some(t) = d["content"].as_str().filter(|s| !s.is_empty()) {
            if !self.tools.is_empty() {
                return None;
            }
            self.close_thinking(&mut out);
            let idx = self.text_block_index();
            if !self.text {
                emit(
                    &mut out,
                    json!({"type":"content_block_start","index":idx,"content_block":{"type":"text","text":""}}),
                );
                self.text = true;
            }
            emit(
                &mut out,
                json!({"type":"content_block_delta","index":idx,"delta":{"type":"text_delta","text":t}}),
            );
        }
        if !d["tool_calls"].is_null() {
            for call in d["tool_calls"].as_array()? {
                let index = usize::try_from(call["index"].as_u64()?).ok()?;
                if index >= 128 {
                    return None;
                }
                let f = &call["function"];
                if self.tools.is_empty() {
                    self.close_thinking(&mut out);
                    self.close_text(&mut out);
                }
                let tool_offset = self.tool_block_offset();
                let tool = self.tools.entry(index).or_default();
                // Some providers split both metadata fields across independent
                // deltas. A nonempty argument fragment closes that tool's header.
                for (value, dest) in [(&call["id"], &mut tool.id), (&f["name"], &mut tool.name)] {
                    if value.is_null() {
                        continue;
                    }
                    let part = value.as_str()?;
                    if !part.is_empty() && !tool.args.is_empty() {
                        return None;
                    }
                    self.tool_bytes += part.len();
                    if self.tool_bytes > 1048576 {
                        return None;
                    }
                    dest.push_str(part);
                }
                if !f["arguments"].is_null() {
                    let part = f["arguments"].as_str()?;
                    if part.is_empty() {
                        continue;
                    }
                    if tool.id.is_empty() || tool.name.is_empty() {
                        return None;
                    }
                    if index == 0 && tool.args.is_empty() {
                        tool.start(&mut out, tool_offset);
                    }
                    self.tool_bytes += part.len();
                    self.fragments += 1;
                    if self.tool_bytes > 1048576 || self.fragments > 16384 {
                        return None;
                    }
                    tool.args.push_str(part);
                    if index == 0 {
                        Tool::delta(&mut out, tool_offset, part);
                    } else {
                        tool.boundaries.push(tool.args.len());
                    }
                }
            }
        }
        if !c["finish_reason"].is_null() {
            let tools = !self.tools.is_empty();
            let stop = reason(&c["finish_reason"], tools)?;
            // A filtered turn may end before any content; every other stop
            // needs something to have been said.
            if !tools && !self.text && !self.thinking && stop != "refusal" {
                return None;
            }
            self.stop = Some(stop);
            self.close_thinking(&mut out);
            self.close_text(&mut out);
            let tool_offset = self.tool_block_offset();
            let mut ids = std::collections::HashSet::new();
            for i in 0..self.tools.len() {
                let tool = self.tools.get(&i)?;
                if !ids.insert(&tool.id) {
                    return None;
                }
                arguments(&tool.args)?;
                let index = i + tool_offset;
                if i != 0 {
                    tool.start(&mut out, index);
                    let mut start = 0;
                    for &end in &tool.boundaries {
                        Tool::delta(&mut out, index, &tool.args[start..end]);
                        start = end;
                    }
                }
                emit(&mut out, json!({"type":"content_block_stop","index":index}));
            }
        }
        Some(out)
    }
}
pub fn stream(
    input: impl Stream<Item = io::Result<Chunk>> + Send,
) -> impl Stream<Item = io::Result<Chunk>> + Send {
    async_stream::stream! {
        pin_mut!(input);
        let mut state = Events::default();
        let mut upstream_err: Option<io::Error> = None;
        loop {
            // A clean EOF can replace [DONE], but never an invalid frame or I/O error.
            // Use the same finalizer so trailing usage and tool checks are preserved.
            let (mut chunk, out) = match input.next().await {
                Some(Ok(mut chunk)) => {
                    let Some(out) = state.push_chunk(&mut chunk) else { break };
                    (chunk, out)
                }
                Some(Err(err)) => {
                    upstream_err = Some(err);
                    break;
                }
                None => {
                    let Some(out) = state.finish() else { break };
                    (Chunk::from(Bytes::new()), out)
                }
            };
            chunk.bytes = out.into();
            yield Ok(chunk);
            if state.done { return }
        }
        yield Ok(Chunk::from(Bytes::from_static(b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"code\":\"upstream_stream_malformed\",\"message\":\"Magpie-Rust: upstream event stream ended early or contained invalid SSE. Check the provider and retry.\"}}\n\n")));
        yield Err(upstream_err.unwrap_or_else(|| io::Error::other("incomplete chat stream")));
    }
}

/// Translates an Anthropic Messages request to an OpenAI Responses API request.
/// Supports text, images (base64/URL -> `input_image`), PDF documents (`input_file`),
/// custom function tools, `web_search_20250305` -> `web_search_preview`, and `thinking` -> `reasoning`.
#[cfg(test)]
pub fn messages_to_responses_request(bytes: &Bytes) -> Result<(Bytes, bool), BridgeReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_messages_request",
            "request is malformed or missing required fields",
        )
    })?;
    messages_to_responses_request_from_value(&v, None)
}

pub fn messages_to_responses_request_from_value(
    v: &V,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<(Bytes, bool), BridgeReject> {
    let invalid = || {
        (
            "invalid_messages_request",
            "request is malformed or missing required fields",
        )
    };
    if fields(
        v,
        "model messages system max_tokens temperature top_p top_k stream tools tool_choice stop_sequences thinking output_config metadata context_management cache_control service_tier speed",
    )
    .is_none()
    {
        return Err((
            "unsupported_messages_field",
            "request contains fields that cannot be translated to OpenAI Responses",
        ));
    }
    let obj = v.as_object().ok_or_else(invalid)?;
    let model = obj
        .get("model")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let max_tokens = obj
        .get("max_tokens")
        .and_then(V::as_u64)
        .filter(|n| *n > 0)
        .ok_or_else(invalid)?;
    let stream = obj
        .get("stream")
        .map_or(Some(false), V::as_bool)
        .ok_or_else(invalid)?;

    let mut out = serde_json::Map::new();
    out.insert("model".into(), json!(model));
    out.insert("max_output_tokens".into(), json!(max_tokens));
    out.insert("store".into(), json!(false));
    if stream {
        out.insert("stream".into(), json!(true));
    }
    for key in ["temperature", "top_p"] {
        if let Some(val) = obj.get(key).filter(|x| !x.is_null()) {
            val.as_f64().ok_or_else(invalid)?;
            out.insert(key.into(), val.clone());
        }
    }
    if let Some(effort) = messages_to_responses_effort(obj, target_caps)? {
        out.insert(
            "reasoning".into(),
            json!({"effort": effort, "summary": "auto"}),
        );
    }
    if let Some(fmt) = obj
        .get("output_config")
        .and_then(|c| c.get("format"))
        .filter(|x| !x.is_null())
    {
        if fmt.get("type").and_then(V::as_str) == Some("json_schema") {
            let schema = fmt
                .get("schema")
                .filter(|s| s.is_object())
                .ok_or_else(invalid)?;
            out.insert(
                "text".into(),
                json!({
                    "format": {
                        "type": "json_schema",
                        "name": "output",
                        "schema": schema,
                        "strict": false,
                    }
                }),
            );
        } else {
            return Err((
                "unsupported_messages_field",
                "unsupported output_config.format for OpenAI Responses",
            ));
        }
    }
    if let Some(sys) = obj.get("system").filter(|x| !x.is_null()) {
        let cut = system_without_billing_line(sys);
        let sys = cut.as_ref().unwrap_or(sys);
        let sys_text = extract_anthropic_text_blocks(sys, "\n\n").map_err(|(code, detail)| {
            if code == "invalid_messages_request" {
                (
                    "unsupported_messages_system",
                    "system must be a string or array of text blocks",
                )
            } else {
                (code, detail)
            }
        })?;
        if !sys_text.is_empty() {
            out.insert("instructions".into(), json!(sys_text));
        }
    }
    if let Some(tools) = obj.get("tools").filter(|x| !x.is_null()) {
        let arr = tools.as_array().ok_or_else(invalid)?;
        let mut mapped = Vec::with_capacity(arr.len());
        for t in arr {
            if t.get("type").and_then(V::as_str) == Some("web_search_20250305") {
                mapped.push(anthropic_web_search_to_responses_tool(t)?);
                continue;
            }
            if !supported_messages_tool_fields(t) {
                return Err((
                    "unsupported_messages_tool",
                    "tool contains unsupported fields for OpenAI Responses",
                ));
            }
            if let Some(kind) = t.get("type").and_then(V::as_str)
                && kind != "custom"
            {
                return Err((
                    "unsupported_messages_tool",
                    "only custom function tools and web_search_20250305 can be translated to OpenAI Responses",
                ));
            }
            let name = t.get("name").and_then(V::as_str).ok_or_else(invalid)?;
            let schema = t.get("input_schema").and_then(V::as_object).ok_or((
                "unsupported_messages_tool",
                "tool is missing input_schema object",
            ))?;
            let mut rt = json!({"type": "function", "name": name, "parameters": schema});
            if let Some(d) = t.get("description").filter(|x| !x.is_null()) {
                rt["description"] = json!(d.as_str().ok_or_else(invalid)?);
            }
            if let Some(strict) = t.get("strict").filter(|x| !x.is_null()) {
                rt["strict"] = json!(strict.as_bool().ok_or_else(invalid)?);
            }
            mapped.push(rt);
        }
        if !mapped.is_empty() {
            out.insert("tools".into(), V::Array(mapped));
        }
    }
    if let Some(tc) = obj.get("tool_choice").filter(|x| !x.is_null()) {
        let tc_obj = tc.as_object().ok_or_else(invalid)?;
        let disable_parallel = tc_obj
            .get("disable_parallel_tool_use")
            .and_then(V::as_bool)
            .unwrap_or(false);
        let mapped = match tc_obj.get("type").and_then(V::as_str) {
            Some("auto") => json!("auto"),
            Some("any") => json!("required"),
            Some("none") => json!("none"),
            Some("tool") => {
                let name = tc_obj
                    .get("name")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                if name == "web_search" {
                    json!({"type": "web_search_preview"})
                } else {
                    json!({"type": "function", "name": name})
                }
            }
            _ => {
                return Err((
                    "unsupported_messages_tool",
                    "unsupported tool_choice mode for OpenAI Responses",
                ));
            }
        };
        out.insert("tool_choice".into(), mapped);
        if disable_parallel {
            out.insert("parallel_tool_calls".into(), json!(false));
        }
    }

    let input_msgs = obj
        .get("messages")
        .and_then(V::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    let mut items = Vec::new();
    for m in input_msgs {
        let role = messages_role(m, obj.get("output_config"))?;
        if let Some(s) = m["content"].as_str() {
            let part_type = if role == "assistant" {
                "output_text"
            } else {
                "input_text"
            };
            items.push(json!({
                "type": "message",
                "role": role,
                "content": [{"type": part_type, "text": s}]
            }));
            continue;
        }
        let blocks = m["content"]
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(invalid)?;
        let mut msg_parts = Vec::new();
        let mut extra_items = Vec::new();
        for b in blocks {
            match b["type"].as_str().ok_or_else(invalid)? {
                "text" => {
                    if fields(b, "type text cache_control citations").is_none() {
                        return Err((
                            "unsupported_messages_content",
                            "text block contains unsupported fields",
                        ));
                    }
                    let t = b["text"].as_str().ok_or_else(invalid)?;
                    let part_type = if role == "assistant" {
                        "output_text"
                    } else {
                        "input_text"
                    };
                    msg_parts.push(json!({"type": part_type, "text": t}));
                }
                "image" if role == "user" => {
                    let url = anthropic_image_to_url(b)?;
                    msg_parts.push(json!({"type": "input_image", "image_url": url}));
                }
                "document" if role == "user" => match anthropic_document_to_file(b)? {
                    AnthropicDoc::Base64Pdf { filename, data_url } => {
                        msg_parts.push(json!({
                            "type": "input_file",
                            "filename": filename,
                            "file_data": data_url,
                        }));
                    }
                    AnthropicDoc::UrlPdf { filename, url } => {
                        msg_parts.push(json!({
                            "type": "input_file",
                            "filename": filename,
                            "file_url": url,
                        }));
                    }
                    AnthropicDoc::PlainText(s) => {
                        msg_parts.push(json!({"type": "input_text", "text": s}));
                    }
                },
                "thinking" | "redacted_thinking" | "server_tool_use" | "web_search_tool_result"
                    if role == "assistant" => {}
                "tool_use" if role == "assistant" => {
                    if !supported_tool_use_block(b) {
                        return Err((
                            "unsupported_messages_content",
                            "tool_use block contains unsupported fields",
                        ));
                    }
                    b["input"].as_object().ok_or_else(invalid)?;
                    extra_items.push(json!({
                        "type": "function_call",
                        "call_id": b["id"].as_str().ok_or_else(invalid)?,
                        "name": b["name"].as_str().ok_or_else(invalid)?,
                        "arguments": b["input"].to_string(),
                        "status": "completed",
                    }));
                }
                "tool_result" if role == "user" => {
                    if fields(b, "type tool_use_id content is_error cache_control").is_none() {
                        return Err((
                            "unsupported_messages_content",
                            "tool_result block contains unsupported fields",
                        ));
                    }
                    let call_id = b["tool_use_id"].as_str().ok_or_else(invalid)?;
                    let output_val = match b.get("content") {
                        None | Some(V::Null) => json!(""),
                        Some(V::String(s)) => json!(s),
                        Some(V::Array(arr)) => {
                            let mut parts = Vec::with_capacity(arr.len());
                            let mut all_text = true;
                            let mut texts = Vec::new();
                            for tb in arr {
                                match tb.get("type").and_then(V::as_str).ok_or_else(invalid)? {
                                    "text" => {
                                        if fields(tb, "type text cache_control citations").is_none()
                                        {
                                            return Err((
                                                "unsupported_messages_content",
                                                "tool_result text block contains unsupported fields",
                                            ));
                                        }
                                        let t = tb["text"].as_str().ok_or_else(invalid)?;
                                        texts.push(t.to_owned());
                                        parts.push(json!({"type": "input_text", "text": t}));
                                    }
                                    "image" => {
                                        all_text = false;
                                        let url = anthropic_image_to_url(tb)?;
                                        parts
                                            .push(json!({"type": "input_image", "image_url": url}));
                                    }
                                    "document" => match anthropic_document_to_file(tb)? {
                                        AnthropicDoc::Base64Pdf { filename, data_url } => {
                                            all_text = false;
                                            parts.push(json!({
                                                "type": "input_file",
                                                "filename": filename,
                                                "file_data": data_url,
                                            }));
                                        }
                                        AnthropicDoc::UrlPdf { filename, url } => {
                                            all_text = false;
                                            parts.push(json!({
                                                "type": "input_file",
                                                "filename": filename,
                                                "file_url": url,
                                            }));
                                        }
                                        AnthropicDoc::PlainText(s) => {
                                            texts.push(s.clone());
                                            parts.push(json!({"type": "input_text", "text": s}));
                                        }
                                    },
                                    _ => {
                                        return Err((
                                            "unsupported_messages_content",
                                            "tool_result contains unsupported content block for OpenAI Responses",
                                        ));
                                    }
                                }
                            }
                            if all_text {
                                json!(texts.join("\n"))
                            } else {
                                V::Array(parts)
                            }
                        }
                        Some(_) => return Err(invalid()),
                    };
                    extra_items.push(json!({
                        "type": "function_call_output",
                        "call_id": call_id,
                        "output": output_val,
                    }));
                }
                _ => {
                    return Err((
                        "unsupported_messages_content",
                        "content block type cannot be translated to OpenAI Responses",
                    ));
                }
            }
        }
        // Results precede the next prompt. Assistant calls follow its text.
        if role == "user" {
            items.append(&mut extra_items);
        }
        if !msg_parts.is_empty() {
            items.push(json!({"type": "message", "role": role, "content": msg_parts}));
        }
        items.extend(extra_items);
    }
    if items.is_empty() {
        return Err(invalid());
    }
    out.insert("input".into(), V::Array(items));
    Ok((V::Object(out).to_string().into(), stream))
}

fn responses_to_anthropic_stop(resp: &V, has_tools: bool) -> Option<&'static str> {
    match resp["status"].as_str()? {
        "completed" => Some(if has_tools { "tool_use" } else { "end_turn" }),
        "incomplete" => match resp["incomplete_details"]["reason"].as_str() {
            Some("max_output_tokens") => Some("max_tokens"),
            Some("content_filter") => Some("refusal"),
            _ => Some("end_turn"),
        },
        _ => None,
    }
}

fn responses_usage_to_anthropic(u: &V) -> Option<V> {
    Some(json!({
        "input_tokens": u["input_tokens"].as_u64()?,
        "output_tokens": u["output_tokens"].as_u64()?,
    }))
}

// The generation budget can run out before the first visible token. Require
// an explicit empty output: missing items or an untranslatable response must
// never be mistaken for a successful, empty turn.
fn empty_output_at_token_limit(resp: &V) -> bool {
    resp["status"] == "incomplete"
        && resp["incomplete_details"]["reason"] == "max_output_tokens"
        && resp["output"].as_array().is_some_and(Vec::is_empty)
        && resp["error"].is_null()
}

fn messages_from_responses_answer(v: V) -> Option<V> {
    if v.get("error").is_some_and(|e| !e.is_null()) {
        return None;
    }
    let id = v["id"].as_str().filter(|s| !s.is_empty())?;
    let model = v["model"].as_str().filter(|s| !s.is_empty())?;
    let output = v["output"].as_array()?;
    let mut blocks = Vec::with_capacity(output.len());
    let mut has_tools = false;
    for item in output {
        match item["type"].as_str()? {
            "reasoning" => {
                let summary_text = item
                    .get("summary")
                    .and_then(V::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|p| p.get("text").and_then(V::as_str))
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                if !summary_text.is_empty() {
                    let mut tb = json!({"type": "thinking", "thinking": summary_text});
                    if let Some(sig) = item
                        .get("encrypted_content")
                        .and_then(V::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        tb["signature"] = json!(sig);
                    }
                    blocks.push(tb);
                } else if let Some(data) = item
                    .get("encrypted_content")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                {
                    blocks.push(json!({"type": "redacted_thinking", "data": data}));
                }
            }
            "message" => {
                for part in item["content"].as_array()? {
                    if matches!(part["type"].as_str(), Some("output_text" | "text"))
                        && let Some(t) = part["text"].as_str()
                    {
                        blocks.push(json!({"type": "text", "text": t}));
                    }
                }
            }
            "function_call" => {
                let call_id = item["call_id"].as_str().filter(|s| !s.is_empty())?;
                let name = item["name"].as_str().filter(|s| !s.is_empty())?;
                let input = arguments(item["arguments"].as_str()?)?;
                has_tools = true;
                blocks
                    .push(json!({"type": "tool_use", "id": call_id, "name": name, "input": input}));
            }
            "web_search_call" => {}
            _ => return None,
        }
    }
    if blocks.is_empty() && !empty_output_at_token_limit(&v) {
        return None;
    }
    let mut msg = json!({
        "id": id,
        "model": model,
        "role": "assistant",
        "type": "message",
        "stop_reason": responses_to_anthropic_stop(&v, has_tools)?,
        "stop_sequence": null,
    });
    msg["content"] = V::Array(blocks);
    if let Some(u) = v.get("usage").filter(|x| !x.is_null()) {
        msg["usage"] = responses_usage_to_anthropic(u)?;
    }
    Some(msg)
}

pub fn messages_from_responses_json_bytes(bytes: &[u8]) -> Option<Bytes> {
    Some(
        messages_from_responses_answer(serde_json::from_slice(bytes).ok()?)?
            .to_string()
            .into(),
    )
}

enum OpenFromResponsesItem {
    Reasoning { block_index: usize, saw_text: bool },
    Message { block_index: usize, saw_text: bool },
    FunctionCall { block_index: usize, args: String },
    Ignored,
}

#[derive(Default)]
struct MessagesFromResponsesEvents {
    started: bool,
    next_block: usize,
    open: std::collections::HashMap<u64, OpenFromResponsesItem>,
    tool_bytes: usize,
    fragments: usize,
    has_tools: bool,
    has_output: bool,
    done: bool,
}

impl MessagesFromResponsesEvents {
    fn push_chunk(&mut self, chunk: &mut Chunk) -> Option<String> {
        if let Some(v) = chunk.parsed.take() {
            return self.push_value(v);
        }
        self.push(&chunk.bytes)
    }

    fn push(&mut self, raw: &[u8]) -> Option<String> {
        let data = extract_sse_data(raw)?;
        if data.is_empty() {
            return Some(String::new());
        }
        if self.started
            && let Ok(fast) = serde_json::from_str::<ResponsesFastEvent<'_>>(&data)
            && !fast.has_error
            && let Some(kind) = fast.kind.as_deref()
        {
            match kind {
                "response.output_text.delta" => {
                    let out_idx = fast.output_index?;
                    let delta = fast.delta.as_deref()?;
                    let Some(OpenFromResponsesItem::Message {
                        block_index,
                        saw_text,
                    }) = self.open.get_mut(&out_idx)
                    else {
                        return None;
                    };
                    let mut out = String::new();
                    if !delta.is_empty() {
                        *saw_text = true;
                        emit_anthropic_text_delta(&mut out, *block_index, delta);
                    }
                    return Some(out);
                }
                "response.reasoning_summary_text.delta" => {
                    let out_idx = fast.output_index?;
                    let delta = fast.delta.as_deref()?;
                    let Some(OpenFromResponsesItem::Reasoning {
                        block_index,
                        saw_text,
                    }) = self.open.get_mut(&out_idx)
                    else {
                        return None;
                    };
                    let mut out = String::new();
                    if !delta.is_empty() {
                        *saw_text = true;
                        emit_anthropic_thinking_delta(&mut out, *block_index, delta);
                    }
                    return Some(out);
                }
                "response.function_call_arguments.delta" => {
                    let out_idx = fast.output_index?;
                    let delta = fast.delta.as_deref()?;
                    if !delta.is_empty() {
                        self.tool_bytes += delta.len();
                        self.fragments += 1;
                        if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                            return None;
                        }
                    }
                    let Some(OpenFromResponsesItem::FunctionCall { block_index, args }) =
                        self.open.get_mut(&out_idx)
                    else {
                        return None;
                    };
                    let mut out = String::new();
                    if !delta.is_empty() {
                        args.push_str(delta);
                        emit_anthropic_input_json_delta(&mut out, *block_index, delta);
                    }
                    return Some(out);
                }
                "response.in_progress"
                | "response.queued"
                | "response.content_part.added"
                | "response.content_part.done"
                | "response.output_text.done"
                | "response.reasoning_summary_part.added"
                | "response.reasoning_summary_part.done"
                | "response.reasoning_summary_text.done"
                | "response.function_call_arguments.done" => {
                    return Some(String::new());
                }
                _ => {}
            }
        }
        let v: V = serde_json::from_str(&data).ok()?;
        self.push_value(v)
    }

    fn push_value(&mut self, v: V) -> Option<String> {
        if !v["error"].is_null() {
            return None;
        }
        let mut out = String::new();
        let kind = v["type"].as_str()?;
        match kind {
            "error" | "response.failed" | "response.cancelled" => None,
            "response.created" => {
                if self.started {
                    return None;
                }
                let resp = &v["response"];
                let id = resp["id"].as_str().filter(|s| !s.is_empty())?;
                let model = resp["model"].as_str().unwrap_or("openai");
                let mut msg = json!({
                    "id": id,
                    "model": model,
                    "type": "message",
                    "role": "assistant",
                    "content": [],
                    "stop_reason": null,
                    "stop_sequence": null,
                });
                if let Some(u) = resp.get("usage").filter(|x| !x.is_null())
                    && let Some(mapped) = responses_usage_to_anthropic(u)
                {
                    msg["usage"] = mapped;
                }
                if msg.get("usage").is_none() {
                    msg["usage"] = json!({"input_tokens":0,"output_tokens":0});
                }
                emit(&mut out, json!({"type": "message_start", "message": msg}));
                self.started = true;
                Some(out)
            }
            "response.in_progress" | "response.queued" => self.started.then_some(out),
            "response.output_item.added" => {
                if !self.started {
                    return None;
                }
                let out_idx = v["output_index"].as_u64()?;
                let item = &v["item"];
                match item["type"].as_str()? {
                    "reasoning" => {
                        let block_index = self.next_block;
                        self.next_block += 1;
                        emit(
                            &mut out,
                            json!({
                                "type": "content_block_start",
                                "index": block_index,
                                "content_block": {"type": "thinking", "thinking": ""},
                            }),
                        );
                        self.has_output = true;
                        self.open.insert(
                            out_idx,
                            OpenFromResponsesItem::Reasoning {
                                block_index,
                                saw_text: false,
                            },
                        );
                        Some(out)
                    }
                    "message" => {
                        let block_index = self.next_block;
                        self.next_block += 1;
                        emit(
                            &mut out,
                            json!({
                                "type": "content_block_start",
                                "index": block_index,
                                "content_block": {"type": "text", "text": ""},
                            }),
                        );
                        self.has_output = true;
                        self.open.insert(
                            out_idx,
                            OpenFromResponsesItem::Message {
                                block_index,
                                saw_text: false,
                            },
                        );
                        Some(out)
                    }
                    "function_call" => {
                        let call_id = item["call_id"].as_str().filter(|s| !s.is_empty())?;
                        let name = item["name"].as_str().filter(|s| !s.is_empty())?;
                        self.tool_bytes += call_id.len() + name.len();
                        if self.tool_bytes > 1_048_576 {
                            return None;
                        }
                        let block_index = self.next_block;
                        self.next_block += 1;
                        emit(
                            &mut out,
                            json!({
                                "type": "content_block_start",
                                "index": block_index,
                                "content_block": {
                                    "type": "tool_use",
                                    "id": call_id,
                                    "name": name,
                                    "input": {},
                                },
                            }),
                        );
                        self.has_tools = true;
                        self.has_output = true;
                        self.open.insert(
                            out_idx,
                            OpenFromResponsesItem::FunctionCall {
                                block_index,
                                args: String::new(),
                            },
                        );
                        Some(out)
                    }
                    "web_search_call" => {
                        self.open.insert(out_idx, OpenFromResponsesItem::Ignored);
                        Some(out)
                    }
                    _ => None,
                }
            }
            "response.reasoning_summary_text.delta" => {
                let out_idx = v["output_index"].as_u64()?;
                let delta = v["delta"].as_str()?;
                let Some(OpenFromResponsesItem::Reasoning {
                    block_index,
                    saw_text,
                }) = self.open.get_mut(&out_idx)
                else {
                    return None;
                };
                if !delta.is_empty() {
                    *saw_text = true;
                    emit(
                        &mut out,
                        json!({
                            "type": "content_block_delta",
                            "index": *block_index,
                            "delta": {"type": "thinking_delta", "thinking": delta},
                        }),
                    );
                }
                Some(out)
            }
            "response.output_text.delta" => {
                let out_idx = v["output_index"].as_u64()?;
                let delta = v["delta"].as_str()?;
                let Some(OpenFromResponsesItem::Message {
                    block_index,
                    saw_text,
                }) = self.open.get_mut(&out_idx)
                else {
                    return None;
                };
                if !delta.is_empty() {
                    *saw_text = true;
                    emit(
                        &mut out,
                        json!({
                            "type": "content_block_delta",
                            "index": *block_index,
                            "delta": {"type": "text_delta", "text": delta},
                        }),
                    );
                }
                Some(out)
            }
            "response.function_call_arguments.delta" => {
                let out_idx = v["output_index"].as_u64()?;
                let delta = v["delta"].as_str()?;
                if !delta.is_empty() {
                    self.tool_bytes += delta.len();
                    self.fragments += 1;
                    if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                        return None;
                    }
                }
                let Some(OpenFromResponsesItem::FunctionCall { block_index, args }) =
                    self.open.get_mut(&out_idx)
                else {
                    return None;
                };
                if !delta.is_empty() {
                    args.push_str(delta);
                    emit(
                        &mut out,
                        json!({
                            "type": "content_block_delta",
                            "index": *block_index,
                            "delta": {"type": "input_json_delta", "partial_json": delta},
                        }),
                    );
                }
                Some(out)
            }
            "response.output_item.done" => {
                let out_idx = v["output_index"].as_u64()?;
                let item = &v["item"];
                let open = self.open.remove(&out_idx)?;
                match open {
                    OpenFromResponsesItem::Reasoning {
                        block_index,
                        saw_text,
                    } => {
                        if !saw_text && let Some(arr) = item.get("summary").and_then(V::as_array) {
                            let joined = arr
                                .iter()
                                .filter_map(|p| p.get("text").and_then(V::as_str))
                                .collect::<Vec<_>>()
                                .join("\n");
                            if !joined.is_empty() {
                                emit(
                                    &mut out,
                                    json!({
                                        "type": "content_block_delta",
                                        "index": block_index,
                                        "delta": {"type": "thinking_delta", "thinking": joined},
                                    }),
                                );
                            }
                        }
                        if let Some(sig) = item
                            .get("encrypted_content")
                            .and_then(V::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            emit(
                                &mut out,
                                json!({
                                    "type": "content_block_delta",
                                    "index": block_index,
                                    "delta": {"type": "signature_delta", "signature": sig},
                                }),
                            );
                        }
                        emit(
                            &mut out,
                            json!({"type": "content_block_stop", "index": block_index}),
                        );
                        Some(out)
                    }
                    OpenFromResponsesItem::Message {
                        block_index,
                        saw_text,
                    } => {
                        if !saw_text && let Some(parts) = item.get("content").and_then(V::as_array)
                        {
                            let joined = parts
                                .iter()
                                .filter_map(|p| p.get("text").and_then(V::as_str))
                                .collect::<Vec<_>>()
                                .concat();
                            if !joined.is_empty() {
                                emit(
                                    &mut out,
                                    json!({
                                        "type": "content_block_delta",
                                        "index": block_index,
                                        "delta": {"type": "text_delta", "text": joined},
                                    }),
                                );
                            }
                        }
                        emit(
                            &mut out,
                            json!({"type": "content_block_stop", "index": block_index}),
                        );
                        Some(out)
                    }
                    OpenFromResponsesItem::FunctionCall { block_index, args } => {
                        let final_args = if args.is_empty() {
                            let from_item = item["arguments"].as_str()?;
                            if !from_item.is_empty() {
                                emit(
                                    &mut out,
                                    json!({
                                        "type": "content_block_delta",
                                        "index": block_index,
                                        "delta": {"type": "input_json_delta", "partial_json": from_item},
                                    }),
                                );
                            }
                            from_item.to_owned()
                        } else {
                            args
                        };
                        arguments(&final_args)?;
                        emit(
                            &mut out,
                            json!({"type": "content_block_stop", "index": block_index}),
                        );
                        Some(out)
                    }
                    OpenFromResponsesItem::Ignored => Some(out),
                }
            }
            "response.completed" | "response.incomplete" => {
                let resp = &v["response"];
                let empty_limit =
                    kind == "response.incomplete" && empty_output_at_token_limit(resp);
                if !self.started
                    || !self.open.is_empty()
                    || !resp["error"].is_null()
                    || !(self.has_output || empty_limit)
                {
                    return None;
                }
                let stop_reason = responses_to_anthropic_stop(resp, self.has_tools)?;
                let mut delta = json!({
                    "type": "message_delta",
                    "usage": {"output_tokens":0},
                    "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                });
                if let Some(u) = resp.get("usage").filter(|x| !x.is_null())
                    && let Some(mapped) = responses_usage_to_anthropic(u)
                {
                    delta["usage"] = mapped;
                }
                emit(&mut out, delta);
                emit(&mut out, json!({"type": "message_stop"}));
                self.done = true;
                Some(out)
            }
            other if other.starts_with("response.") => self.started.then_some(out),
            _ => None,
        }
    }
}

pub fn messages_from_responses_stream(
    input: impl Stream<Item = io::Result<Chunk>> + Send,
) -> impl Stream<Item = io::Result<Chunk>> + Send {
    async_stream::stream! {
        pin_mut!(input);
        let mut state = MessagesFromResponsesEvents::default();
        let mut upstream_err: Option<io::Error> = None;
        while let Some(item) = input.next().await {
            let mut chunk = match item {
                Ok(chunk) => chunk,
                Err(err) => {
                    upstream_err = Some(err);
                    break;
                }
            };
            let Some(out) = state.push_chunk(&mut chunk) else { break };
            chunk.bytes = out.into();
            yield Ok(chunk);
            if state.done { return }
        }
        yield Ok(Chunk::from(Bytes::from_static(b"event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"api_error\",\"code\":\"upstream_stream_malformed\",\"message\":\"Magpie-Rust: upstream event stream ended early or contained invalid SSE. Check the provider and retry.\"}}\n\n")));
        yield Err(upstream_err.unwrap_or_else(|| io::Error::other("incomplete responses stream")));
    }
}

fn extract_chat_user_blocks(v: &V) -> Result<Vec<V>, BridgeReject> {
    let invalid = || {
        (
            "invalid_chat_request",
            "message content must be a string or non-empty array of content parts",
        )
    };
    if let Some(s) = v.as_str() {
        return Ok(vec![json!({"type": "text", "text": s})]);
    }
    let blocks = v.as_array().filter(|a| !a.is_empty()).ok_or_else(invalid)?;
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        let kind = b.get("type").and_then(V::as_str).ok_or_else(invalid)?;
        match kind {
            "text" => {
                if fields(b, "type text").is_none() {
                    return Err((
                        "unsupported_chat_content",
                        "text content part contains unsupported fields",
                    ));
                }
                let t = b.get("text").and_then(V::as_str).ok_or_else(invalid)?;
                out.push(json!({"type": "text", "text": t}));
            }
            "image_url" => {
                if fields(b, "type image_url").is_none() {
                    return Err((
                        "unsupported_chat_content",
                        "image_url part contains unsupported fields",
                    ));
                }
                let url = match b.get("image_url") {
                    Some(V::String(s)) => s.as_str(),
                    Some(obj) if obj.is_object() => {
                        if fields(obj, "url detail").is_none() {
                            return Err((
                                "unsupported_chat_content",
                                "image_url object contains unsupported fields",
                            ));
                        }
                        obj.get("url").and_then(V::as_str).ok_or_else(invalid)?
                    }
                    _ => return Err(invalid()),
                };
                out.push(openai_image_url_to_anthropic(
                    url,
                    "unsupported_chat_content",
                )?);
            }
            "file" => {
                if fields(b, "type file").is_none() {
                    return Err((
                        "unsupported_chat_content",
                        "file part contains unsupported fields",
                    ));
                }
                let file_obj = b.get("file").ok_or_else(invalid)?;
                if fields(file_obj, "filename file_data file_url file_id").is_none() {
                    return Err((
                        "unsupported_chat_content",
                        "file object contains unsupported fields",
                    ));
                }
                out.push(openai_file_to_anthropic(
                    file_obj,
                    "unsupported_chat_content",
                )?);
            }
            _ => {
                return Err((
                    "unsupported_chat_content",
                    "content part type cannot be translated to Anthropic Messages",
                ));
            }
        }
    }
    Ok(out)
}

fn extract_text_content(v: &V) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.to_owned());
    }
    let blocks = v.as_array()?;
    if blocks.is_empty() {
        return None;
    }
    let mut out = String::new();
    for b in blocks {
        fields(b, "type text")?;
        if b["type"].as_str()? != "text" {
            return None;
        }
        out.push_str(b["text"].as_str()?);
    }
    Some(out)
}

fn push_anthropic_blocks(messages: &mut Vec<V>, role: &str, mut blocks: Vec<V>) {
    if let Some(last) = messages.last_mut()
        && last["role"].as_str() == Some(role)
        && let Some(arr) = last["content"].as_array_mut()
    {
        arr.append(&mut blocks);
        return;
    }
    messages.push(json!({"role": role, "content": blocks}));
}

/// Marks a Messages body built from another API for Anthropic's prompt
/// cache, which caches a prefix only up to a block carrying `cache_control`:
/// a Chat or Responses client (Codex) never sends one, so without marks
/// every tool-result continuation is read in full (yetone/magpie#12130).
///
/// Two marks at most, leaving room in Anthropic's four for a subscription's
/// own: the last tool (tools render first, so the tool list is cached apart
/// from the conversation) and the last block of the conversation so far,
/// which caches tools, system and history together, so the next turn, which
/// only appends to it, reads them from the cache. `system` keeps the string
/// shape it always had.
/// Thinking blocks cannot be marked and are passed over. The marks sit at
/// the same place on every turn for the same prefix, so the bytes before
/// the last message are identical from one turn to the next.
fn mark_prompt_cache(out: &mut serde_json::Map<String, V>) {
    fn mark() -> V {
        json!({"type": "ephemeral"})
    }
    if let Some(tool) = out
        .get_mut("tools")
        .and_then(V::as_array_mut)
        .and_then(|tools| tools.last_mut())
        .and_then(V::as_object_mut)
    {
        tool.insert("cache_control".into(), mark());
    }
    let Some(messages) = out.get_mut("messages").and_then(V::as_array_mut) else {
        return;
    };
    for msg in messages.iter_mut().rev() {
        if let Some(text) = msg.get("content").and_then(V::as_str) {
            if !text.trim().is_empty() {
                let text = text.to_owned();
                msg["content"] = json!([{"type": "text", "text": text, "cache_control": mark()}]);
                break;
            }
            continue;
        }
        if let Some(block) = msg
            .get_mut("content")
            .and_then(V::as_array_mut)
            .and_then(|blocks| {
                blocks.iter_mut().rev().find(|b| {
                    !matches!(
                        b.get("type").and_then(V::as_str),
                        Some("thinking" | "redacted_thinking")
                    ) && !(b.get("type").and_then(V::as_str) == Some("text")
                        && b.get("text")
                            .and_then(V::as_str)
                            .is_some_and(|s| s.trim().is_empty()))
                })
            })
            .and_then(V::as_object_mut)
        {
            block.insert("cache_control".into(), mark());
            break;
        }
    }
}

/// Translates an OpenAI Chat Completions request to an Anthropic Messages request.
/// Returns `(translated_bytes, streaming, include_usage)`.
pub fn chat_request(bytes: &Bytes) -> Result<(Bytes, bool, bool), BridgeReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_chat_request",
            "request is malformed or missing required fields",
        )
    })?;
    chat_request_from_value(&v)
}

pub fn chat_request_from_value(v: &V) -> Result<(Bytes, bool, bool), BridgeReject> {
    chat_request_from_value_with_caps(v, None)
}

/// [`chat_request_from_value`] for a target whose catalog entry is known.
pub fn chat_request_from_value_with_caps(
    v: &V,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<(Bytes, bool, bool), BridgeReject> {
    let invalid = || {
        (
            "invalid_chat_request",
            "request is malformed or missing required fields",
        )
    };
    if fields(
        v,
        "model messages max_tokens max_completion_tokens temperature top_p stream stream_options stop tools tool_choice parallel_tool_calls n reasoning_effort user metadata store prompt_cache_key response_format web_search_options",
    )
    .is_none()
    {
        return Err((
            "unsupported_chat_field",
            "request contains fields that cannot be translated to Anthropic Messages",
        ));
    }
    if let Some(store) = v.get("store").filter(|x| !x.is_null())
        && store.as_bool().ok_or_else(invalid)?
    {
        return Err((
            "unsupported_chat_field",
            "store=true cannot be translated to Anthropic Messages",
        ));
    }
    let model = v["model"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if let Some(n) = v.get("n").filter(|n| !n.is_null())
        && n.as_u64().ok_or_else(invalid)? != 1
    {
        return Err((
            "unsupported_chat_field",
            "n > 1 cannot be translated to Anthropic Messages",
        ));
    }
    let max_t = match v.get("max_tokens").filter(|x| !x.is_null()) {
        Some(x) => Some(x.as_u64().ok_or_else(invalid)?),
        None => None,
    };
    let max_ct = match v.get("max_completion_tokens").filter(|x| !x.is_null()) {
        Some(x) => Some(x.as_u64().ok_or_else(invalid)?),
        None => None,
    };
    let explicit_max_tokens = max_t.is_some() || max_ct.is_some();
    let mut max_tokens = match (max_t, max_ct) {
        (Some(a), Some(b)) if a == b && a > 0 => a,
        (Some(_), Some(_)) => return Err(invalid()),
        (Some(a), None) | (None, Some(a)) if a > 0 => a,
        (Some(_), None) | (None, Some(_)) => return Err(invalid()),
        (None, None) => 4096,
    };
    let mut out = serde_json::Map::new();
    if let Some(eff) = v.get("reasoning_effort").filter(|x| !x.is_null()) {
        apply_anthropic_effort(
            &mut out,
            model,
            eff.as_str().ok_or_else(invalid)?,
            target_caps,
            &mut max_tokens,
            explicit_max_tokens,
        )?;
    }
    let stream = match v.get("stream").filter(|x| !x.is_null()) {
        Some(x) => x.as_bool().ok_or_else(invalid)?,
        None => false,
    };
    let mut include_usage = true;
    if let Some(so) = v.get("stream_options").filter(|x| !x.is_null()) {
        if !stream {
            return Err(invalid());
        }
        if fields(so, "include_usage").is_none() {
            return Err((
                "unsupported_chat_field",
                "stream_options contains unsupported fields",
            ));
        }
        if let Some(iu) = so.get("include_usage").filter(|x| !x.is_null()) {
            include_usage = iu.as_bool().ok_or_else(invalid)?;
        }
    }

    let format_instruction = match v.get("response_format").filter(|x| !x.is_null()) {
        Some(fmt) => structured_output_instruction(
            fmt,
            true,
            "unsupported_chat_field",
            "invalid_chat_request",
        )?,
        None => None,
    };

    out.insert("model".into(), json!(model));
    out.insert("max_tokens".into(), json!(max_tokens));
    if stream {
        out.insert("stream".into(), json!(true));
    }
    for key in ["temperature", "top_p"] {
        if let Some(val) = v.get(key).filter(|x| !x.is_null()) {
            val.as_f64().ok_or_else(invalid)?;
            out.insert(key.into(), val.clone());
        }
    }
    if let Some(stop) = v.get("stop").filter(|x| !x.is_null()) {
        let seqs = if let Some(s) = stop.as_str() {
            vec![json!(s)]
        } else {
            let arr = stop.as_array().ok_or_else(invalid)?;
            let mut seqs = Vec::with_capacity(arr.len());
            for item in arr {
                seqs.push(json!(item.as_str().ok_or_else(invalid)?));
            }
            seqs
        };
        if !seqs.is_empty() {
            out.insert("stop_sequences".into(), V::Array(seqs));
        }
    }

    let mut mapped_tools = Vec::new();
    let mut had_strict_tool = false;
    let mut has_web_search = false;
    if let Some(tools) = v.get("tools").filter(|x| !x.is_null()) {
        for t in tools.as_array().ok_or_else(invalid)? {
            let kind = t.get("type").and_then(V::as_str).ok_or_else(invalid)?;
            if is_openai_web_search_type(kind) {
                mapped_tools.push(openai_web_search_to_anthropic(t, "unsupported_chat_tool")?);
                has_web_search = true;
                continue;
            }
            if fields(t, "type function").is_none() || kind != "function" {
                return Err((
                    "unsupported_chat_tool",
                    "only function tools and web_search can be translated to Anthropic Messages",
                ));
            }
            let f = &t["function"];
            if fields(f, "name description parameters strict").is_none() {
                return Err((
                    "unsupported_chat_tool",
                    "function tool contains unsupported fields",
                ));
            }
            if let Some(strict) = f.get("strict").filter(|x| !x.is_null()) {
                match strict.as_bool() {
                    Some(true) => had_strict_tool = true,
                    Some(false) => {}
                    None => return Err(invalid()),
                }
            }
            let name = f["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            let schema = match f.get("parameters").filter(|x| !x.is_null()) {
                Some(p) => {
                    p.as_object().ok_or_else(invalid)?;
                    p.clone()
                }
                None => json!({"type":"object","properties":{}}),
            };
            let mut tool = json!({"name": name, "input_schema": schema});
            if let Some(d) = f.get("description").filter(|x| !x.is_null()) {
                tool["description"] = json!(d.as_str().ok_or_else(invalid)?);
            }
            mapped_tools.push(tool);
        }
    }
    if let Some(ws) = v.get("web_search_options").filter(|x| !x.is_null()) {
        if fields(ws, "search_context_size user_location").is_none() {
            return Err((
                "unsupported_chat_tool",
                "web_search_options contains unsupported fields",
            ));
        }
        if !has_web_search {
            let mut ws_tool = ws.clone();
            if let Some(obj) = ws_tool.as_object_mut() {
                obj.insert("type".into(), json!("web_search"));
            }
            mapped_tools.push(openai_web_search_to_anthropic(
                &ws_tool,
                "unsupported_chat_tool",
            )?);
        }
    }
    if !mapped_tools.is_empty() {
        out.insert("tools".into(), V::Array(mapped_tools));
    }

    let mut tool_choice = match v.get("tool_choice").filter(|x| !x.is_null()) {
        Some(tc) => {
            let mapped = if let Some(s) = tc.as_str() {
                match s {
                    "auto" => json!({"type":"auto"}),
                    "required" => json!({"type":"any"}),
                    "none" => json!({"type":"none"}),
                    _ => return Err(("unsupported_chat_tool", "unsupported tool_choice mode")),
                }
            } else {
                let tc_type = tc.get("type").and_then(V::as_str).ok_or_else(invalid)?;
                if is_openai_web_search_type(tc_type) {
                    json!({"type": "tool", "name": "web_search"})
                } else {
                    if fields(tc, "type function").is_none() || tc_type != "function" {
                        return Err((
                            "unsupported_chat_tool",
                            "only function or web_search tool_choice can be translated",
                        ));
                    }
                    let f = &tc["function"];
                    if fields(f, "name").is_none() {
                        return Err(invalid());
                    }
                    let name = f["name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(invalid)?;
                    json!({"type":"tool","name":name})
                }
            };
            Some(mapped)
        }
        None => None,
    };
    if let Some(ptc) = v.get("parallel_tool_calls").filter(|x| !x.is_null()) {
        let parallel = ptc.as_bool().ok_or_else(invalid)?;
        if !parallel {
            let tc = tool_choice.get_or_insert_with(|| json!({"type":"auto"}));
            if tc["type"].as_str() == Some("none") {
                return Err(invalid());
            }
            tc["disable_parallel_tool_use"] = json!(true);
        }
    }
    if let Some(tc) = tool_choice {
        out.insert("tool_choice".into(), tc);
    }

    let input = v["messages"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    let mut system_parts = Vec::new();
    let mut messages = Vec::new();
    for m in input {
        let role = m["role"].as_str().ok_or_else(invalid)?;
        match role {
            "system" | "developer" => {
                if !messages.is_empty() {
                    return Err((
                        "unsupported_chat_field",
                        "mid-conversation system or developer messages cannot be translated without reordering",
                    ));
                }
                if fields(m, "role content cache_control").is_none() {
                    return Err((
                        "unsupported_chat_field",
                        "system message contains unsupported fields",
                    ));
                }
                let text = extract_text_content(&m["content"]).ok_or((
                    "unsupported_chat_content",
                    "system message must contain text content",
                ))?;
                if !text.is_empty() {
                    system_parts.push(text);
                }
            }
            "user" => {
                if fields(m, "role content cache_control").is_none() {
                    return Err((
                        "unsupported_chat_field",
                        "user message contains unsupported fields",
                    ));
                }
                let blocks = extract_chat_user_blocks(&m["content"])?;
                push_anthropic_blocks(&mut messages, "user", blocks);
            }
            "assistant" => {
                if fields(m, "role content tool_calls cache_control").is_none() {
                    return Err((
                        "unsupported_chat_field",
                        "assistant message contains unsupported fields",
                    ));
                }
                let mut blocks = Vec::new();
                if let Some(c) = m.get("content").filter(|x| !x.is_null()) {
                    let text = extract_text_content(c).ok_or((
                        "unsupported_chat_content",
                        "assistant message content must be text",
                    ))?;
                    if !text.is_empty() {
                        blocks.push(json!({"type":"text","text":text}));
                    }
                }
                if let Some(calls) = m.get("tool_calls").filter(|x| !x.is_null()) {
                    for call in calls.as_array().ok_or_else(invalid)? {
                        if fields(call, "id type function").is_none()
                            || call["type"].as_str() != Some("function")
                        {
                            return Err((
                                "unsupported_chat_tool",
                                "unsupported assistant tool_call",
                            ));
                        }
                        let id = call["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(invalid)?;
                        let f = &call["function"];
                        if fields(f, "name arguments").is_none() {
                            return Err(invalid());
                        }
                        let name = f["name"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .ok_or_else(invalid)?;
                        let parsed = arguments(f["arguments"].as_str().ok_or_else(invalid)?)
                            .ok_or_else(invalid)?;
                        blocks.push(json!({"type":"tool_use","id":id,"name":name,"input":parsed}));
                    }
                }
                if blocks.is_empty() {
                    return Err(invalid());
                }
                push_anthropic_blocks(&mut messages, "assistant", blocks);
            }
            "tool" => {
                if fields(m, "role tool_call_id content name cache_control").is_none() {
                    return Err((
                        "unsupported_chat_field",
                        "tool message contains unsupported fields",
                    ));
                }
                let id = m["tool_call_id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                let text = extract_text_content(&m["content"]).ok_or((
                    "unsupported_chat_content",
                    "tool message content must be text",
                ))?;
                push_anthropic_blocks(
                    &mut messages,
                    "user",
                    vec![json!({"type":"tool_result","tool_use_id":id,"content":text})],
                );
            }
            _ => return Err(("unsupported_chat_field", "unsupported message role")),
        }
    }
    if messages.is_empty() {
        return Err(invalid());
    }
    if had_strict_tool {
        system_parts.push(STRICT_TOOL_INSTRUCTION.to_owned());
    }
    if let Some(instr) = format_instruction {
        system_parts.push(instr);
    }
    if !system_parts.is_empty() {
        out.insert("system".into(), json!(system_parts.join("\n\n")));
    }
    out.insert("messages".into(), V::Array(messages));
    mark_prompt_cache(&mut out);
    Ok((V::Object(out).to_string().into(), stream, include_usage))
}

fn chat_finish_reason(v: &V, tools: bool) -> Option<&'static str> {
    match v.as_str()? {
        "end_turn" | "stop_sequence" if !tools => Some("stop"),
        "max_tokens" => Some("length"),
        "tool_use" if tools => Some("tool_calls"),
        "refusal" if !tools => Some("content_filter"),
        _ => None,
    }
}

fn chat_usage_json(input: u64, output: u64) -> V {
    json!({
        "prompt_tokens": input,
        "completion_tokens": output,
        "total_tokens": input.saturating_add(output),
    })
}

fn chat_answer(v: V) -> Option<V> {
    if !v["error"].is_null()
        || v["type"].as_str() != Some("message")
        || v["role"].as_str() != Some("assistant")
    {
        return None;
    }
    let id = v["id"].as_str()?;
    let model = v["model"].as_str()?;
    let blocks = v["content"].as_array()?;
    if blocks.is_empty() {
        return None;
    }
    let mut text = String::new();
    let mut thinking = String::new();
    let mut has_text = false;
    let mut tool_calls = Vec::new();
    let mut tool_ids = std::collections::HashSet::new();
    for b in blocks {
        match b["type"].as_str()? {
            "text" => {
                text.push_str(b["text"].as_str()?);
                has_text = true;
            }
            "tool_use" => {
                let tid = b["id"].as_str()?;
                let name = b["name"].as_str()?;
                if tid.is_empty() || name.is_empty() || !tool_ids.insert(tid) {
                    return None;
                }
                b["input"].as_object()?;
                tool_calls.push(json!({
                    "id": tid,
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": b["input"].to_string(),
                    }
                }));
            }
            "thinking" => {
                if let Some(t) = b.get("thinking").and_then(V::as_str) {
                    if !thinking.is_empty() && !t.is_empty() {
                        thinking.push('\n');
                    }
                    thinking.push_str(t);
                }
            }
            "redacted_thinking" | "server_tool_use" | "web_search_tool_result" => {}
            _ => return None,
        }
    }
    let has_tools = !tool_calls.is_empty();
    if !has_text && !has_tools && thinking.is_empty() {
        return None;
    }
    let finish_reason = chat_finish_reason(&v["stop_reason"], has_tools)?;
    let mut msg = json!({
        "role": "assistant",
        "content": if has_text { json!(text) } else { V::Null },
    });
    if !thinking.is_empty() {
        msg["reasoning_content"] = json!(thinking);
    }
    if has_tools {
        msg["tool_calls"] = V::Array(tool_calls);
    }
    let mut out = json!({
        "id": id,
        "object": "chat.completion",
        "created": 0,
        "model": model,
        "choices": [{
            "index": 0,
            "message": msg,
            "finish_reason": finish_reason,
        }],
    });
    if let Some(u) = v.get("usage").filter(|x| !x.is_null()) {
        let input = u["input_tokens"].as_u64()?;
        let output = u["output_tokens"].as_u64()?;
        out["usage"] = chat_usage_json(input, output);
    }
    Some(out)
}

enum ActiveBlock {
    Thinking {
        block_index: usize,
    },
    Ignored {
        block_index: usize,
    },
    Text {
        block_index: usize,
    },
    Tool {
        block_index: usize,
        tool_index: usize,
        args: String,
        initial_input: V,
        saw_delta: bool,
    },
}

struct ChatEvents {
    started: bool,
    id: String,
    model: String,
    chunk_prefix: String,
    next_block: usize,
    active: Option<ActiveBlock>,
    has_text: bool,
    has_thinking: bool,
    tool_count: usize,
    tool_ids: std::collections::HashSet<String>,
    tool_bytes: usize,
    fragments: usize,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    stop: Option<&'static str>,
    include_usage: bool,
    done: bool,
}

impl ChatEvents {
    fn new(include_usage: bool) -> Self {
        Self {
            started: false,
            id: String::new(),
            model: String::new(),
            chunk_prefix: String::new(),
            next_block: 0,
            active: None,
            has_text: false,
            has_thinking: false,
            tool_count: 0,
            tool_ids: std::collections::HashSet::new(),
            tool_bytes: 0,
            fragments: 0,
            input_tokens: None,
            output_tokens: None,
            stop: None,
            include_usage,
            done: false,
        }
    }

    fn init_chunk_prefix(&mut self) {
        self.chunk_prefix.clear();
        self.chunk_prefix
            .reserve(self.id.len() + self.model.len() + 96);
        self.chunk_prefix.push_str("data: {\"id\":");
        push_json_str(&mut self.chunk_prefix, &self.id);
        self.chunk_prefix
            .push_str(",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":");
        push_json_str(&mut self.chunk_prefix, &self.model);
        self.chunk_prefix
            .push_str(",\"choices\":[{\"index\":0,\"delta\":");
    }

    #[inline]
    fn emit_str_delta(&self, out: &mut String, field: &str, value: &str) {
        out.reserve(self.chunk_prefix.len() + field.len() + value.len() + 40);
        out.push_str(&self.chunk_prefix);
        out.push_str("{\"");
        out.push_str(field);
        out.push_str("\":");
        push_json_str(out, value);
        out.push_str("},\"finish_reason\":null}]}\n\n");
    }

    #[inline]
    fn emit_tool_arg_delta(&self, out: &mut String, tool_index: usize, part: &str) {
        out.reserve(self.chunk_prefix.len() + part.len() + 88);
        out.push_str(&self.chunk_prefix);
        let _ = write!(
            out,
            "{{\"tool_calls\":[{{\"index\":{tool_index},\"function\":{{\"arguments\":"
        );
        push_json_str(out, part);
        out.push_str("}}]},\"finish_reason\":null}]}\n\n");
    }

    fn emit_chunk(&self, out: &mut String, delta: V, finish_reason: Option<&str>) {
        let v = json!({
            "id": self.id,
            "object": "chat.completion.chunk",
            "created": 0,
            "model": self.model,
            "choices": [{
                "index": 0,
                "delta": delta,
                "finish_reason": finish_reason,
            }]
        });
        let _ = write!(out, "data: {v}\n\n");
    }

    fn push_chunk(&mut self, chunk: &mut Chunk) -> Option<String> {
        if let Some(v) = chunk.parsed.take() {
            return self.push_value(v);
        }
        self.push(&chunk.bytes)
    }

    fn push(&mut self, raw: &[u8]) -> Option<String> {
        let data = extract_sse_data(raw)?;
        if data.is_empty() {
            return Some(String::new());
        }
        if let Ok(fast) = serde_json::from_str::<AnthropicFastEvent<'_>>(&data)
            && !fast.has_error
            && let Some(kind) = fast.kind.as_deref()
        {
            match kind {
                "ping" => return Some(String::new()),
                "content_block_delta" => {
                    if !self.started || self.stop.is_some() {
                        return None;
                    }
                    let idx = usize::try_from(fast.index?).ok()?;
                    let delta = fast.delta?;
                    let delta_kind = delta.kind.as_deref()?;
                    let mut out = String::new();
                    let active = self.active.as_mut()?;
                    match (active, delta_kind) {
                        (ActiveBlock::Thinking { block_index }, "thinking_delta")
                            if *block_index == idx =>
                        {
                            if let Some(t) = delta.thinking.as_deref().filter(|s| !s.is_empty()) {
                                self.emit_str_delta(&mut out, "reasoning_content", t);
                            }
                            return Some(out);
                        }
                        (ActiveBlock::Thinking { block_index }, "signature_delta")
                            if *block_index == idx =>
                        {
                            return Some(out);
                        }
                        (ActiveBlock::Ignored { block_index }, _) if *block_index == idx => {
                            return Some(out);
                        }
                        (ActiveBlock::Text { block_index }, "text_delta")
                            if *block_index == idx =>
                        {
                            let text = delta.text.as_deref()?;
                            if !text.is_empty() {
                                self.emit_str_delta(&mut out, "content", text);
                            }
                            return Some(out);
                        }
                        (ActiveBlock::Text { block_index }, "citations_delta")
                            if *block_index == idx =>
                        {
                            return Some(out);
                        }
                        (
                            ActiveBlock::Tool {
                                block_index,
                                tool_index,
                                args,
                                initial_input,
                                saw_delta,
                            },
                            "input_json_delta",
                        ) if *block_index == idx => {
                            let part = delta.partial_json.as_deref()?;
                            if !part.is_empty() {
                                if !initial_input.as_object().is_some_and(|m| m.is_empty()) {
                                    return None;
                                }
                                self.tool_bytes += part.len();
                                self.fragments += 1;
                                if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                                    return None;
                                }
                                *saw_delta = true;
                                args.push_str(part);
                                let ti = *tool_index;
                                self.emit_tool_arg_delta(&mut out, ti, part);
                            }
                            return Some(out);
                        }
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
        let v: V = serde_json::from_str(&data).ok()?;
        self.push_value(v)
    }

    fn push_value(&mut self, v: V) -> Option<String> {
        if !v["error"].is_null() {
            return None;
        }
        let mut out = String::new();
        let kind = v["type"].as_str()?;
        match kind {
            "ping" => Some(out),
            "error" => None,
            "message_start" => {
                if self.started {
                    return None;
                }
                let msg = &v["message"];
                if msg["type"].as_str() != Some("message")
                    || msg["role"].as_str() != Some("assistant")
                {
                    return None;
                }
                self.id = msg["id"].as_str()?.to_owned();
                self.model = msg["model"].as_str()?.to_owned();
                self.init_chunk_prefix();
                if let Some(u) = msg.get("usage").filter(|x| !x.is_null()) {
                    if let Some(i) = u["input_tokens"].as_u64() {
                        self.input_tokens = Some(i);
                    }
                    if let Some(o) = u["output_tokens"].as_u64() {
                        self.output_tokens = Some(o);
                    }
                }
                self.started = true;
                self.emit_chunk(&mut out, json!({"role": "assistant", "content": ""}), None);
                Some(out)
            }
            "content_block_start" => {
                if !self.started || self.stop.is_some() || self.active.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                if idx != self.next_block {
                    return None;
                }
                self.next_block += 1;
                let cb = &v["content_block"];
                match cb["type"].as_str()? {
                    "thinking" => {
                        self.has_thinking = true;
                        if let Some(initial) = cb.get("thinking").and_then(V::as_str)
                            && !initial.is_empty()
                        {
                            self.emit_chunk(&mut out, json!({"reasoning_content": initial}), None);
                        }
                        self.active = Some(ActiveBlock::Thinking { block_index: idx });
                        Some(out)
                    }
                    "redacted_thinking" | "server_tool_use" | "web_search_tool_result" => {
                        self.active = Some(ActiveBlock::Ignored { block_index: idx });
                        Some(out)
                    }
                    "text" => {
                        let initial = cb["text"].as_str()?;
                        self.has_text = true;
                        if !initial.is_empty() {
                            self.emit_chunk(&mut out, json!({"content": initial}), None);
                        }
                        self.active = Some(ActiveBlock::Text { block_index: idx });
                        Some(out)
                    }
                    "tool_use" => {
                        if self.tool_count >= 128 {
                            return None;
                        }
                        let tid = cb["id"].as_str()?;
                        let name = cb["name"].as_str()?;
                        if tid.is_empty()
                            || name.is_empty()
                            || !self.tool_ids.insert(tid.to_owned())
                        {
                            return None;
                        }
                        let input = cb.get("input").cloned().unwrap_or_else(|| json!({}));
                        input.as_object()?;
                        self.tool_bytes += tid.len() + name.len();
                        if self.tool_bytes > 1_048_576 {
                            return None;
                        }
                        let tool_index = self.tool_count;
                        self.tool_count += 1;
                        self.emit_chunk(
                            &mut out,
                            json!({
                                "tool_calls": [{
                                    "index": tool_index,
                                    "id": tid,
                                    "type": "function",
                                    "function": {
                                        "name": name,
                                        "arguments": ""
                                    }
                                }]
                            }),
                            None,
                        );
                        self.active = Some(ActiveBlock::Tool {
                            block_index: idx,
                            tool_index,
                            args: String::new(),
                            initial_input: input,
                            saw_delta: false,
                        });
                        Some(out)
                    }
                    _ => None,
                }
            }
            "content_block_delta" => {
                if !self.started || self.stop.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                let delta = &v["delta"];
                let active = self.active.as_mut()?;
                match (active, delta["type"].as_str()?) {
                    (ActiveBlock::Thinking { block_index }, "thinking_delta")
                        if *block_index == idx =>
                    {
                        if let Some(t) = delta.get("thinking").and_then(V::as_str)
                            && !t.is_empty()
                        {
                            self.emit_chunk(&mut out, json!({"reasoning_content": t}), None);
                        }
                        Some(out)
                    }
                    (ActiveBlock::Thinking { block_index }, "signature_delta")
                        if *block_index == idx =>
                    {
                        Some(out)
                    }
                    (ActiveBlock::Ignored { block_index }, _) if *block_index == idx => Some(out),
                    (ActiveBlock::Text { block_index }, "text_delta") if *block_index == idx => {
                        let text = delta["text"].as_str()?;
                        if !text.is_empty() {
                            self.emit_chunk(&mut out, json!({"content": text}), None);
                        }
                        Some(out)
                    }
                    (ActiveBlock::Text { block_index }, "citations_delta")
                        if *block_index == idx =>
                    {
                        Some(out)
                    }
                    (
                        ActiveBlock::Tool {
                            block_index,
                            tool_index,
                            args,
                            initial_input,
                            saw_delta,
                        },
                        "input_json_delta",
                    ) if *block_index == idx => {
                        let part = delta["partial_json"].as_str()?;
                        if !part.is_empty() {
                            if !initial_input.as_object().is_some_and(|m| m.is_empty()) {
                                return None;
                            }
                            self.tool_bytes += part.len();
                            self.fragments += 1;
                            if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                                return None;
                            }
                            *saw_delta = true;
                            args.push_str(part);
                            let ti = *tool_index;
                            self.emit_chunk(
                                &mut out,
                                json!({
                                    "tool_calls": [{
                                        "index": ti,
                                        "function": {
                                            "arguments": part
                                        }
                                    }]
                                }),
                                None,
                            );
                        }
                        Some(out)
                    }
                    _ => None,
                }
            }
            "content_block_stop" => {
                if !self.started || self.stop.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                let active = self.active.take()?;
                match active {
                    ActiveBlock::Thinking { block_index }
                    | ActiveBlock::Ignored { block_index }
                    | ActiveBlock::Text { block_index }
                        if block_index == idx =>
                    {
                        Some(out)
                    }
                    ActiveBlock::Tool {
                        block_index,
                        tool_index,
                        args,
                        initial_input,
                        saw_delta,
                    } if block_index == idx => {
                        let final_args = if saw_delta {
                            args
                        } else {
                            let serialized = initial_input.to_string();
                            self.emit_chunk(
                                &mut out,
                                json!({
                                    "tool_calls": [{
                                        "index": tool_index,
                                        "function": {
                                            "arguments": serialized
                                        }
                                    }]
                                }),
                                None,
                            );
                            serialized
                        };
                        arguments(&final_args)?;
                        Some(out)
                    }
                    _ => None,
                }
            }
            "message_delta" => {
                if !self.started || self.stop.is_some() || self.active.is_some() {
                    return None;
                }
                let has_tools = self.tool_count > 0;
                if !has_tools && !self.has_text && !self.has_thinking {
                    return None;
                }
                if let Some(u) = v.get("usage").filter(|x| !x.is_null()) {
                    if let Some(i) = u["input_tokens"].as_u64() {
                        self.input_tokens = Some(i);
                    }
                    if let Some(o) = u["output_tokens"].as_u64() {
                        self.output_tokens = Some(o);
                    }
                }
                let finish = chat_finish_reason(&v["delta"]["stop_reason"], has_tools)?;
                self.stop = Some(finish);
                self.emit_chunk(&mut out, json!({}), Some(finish));
                Some(out)
            }
            "message_stop" => {
                if !self.started || self.stop.is_none() || self.active.is_some() {
                    return None;
                }
                if self.include_usage
                    && let (Some(input), Some(output)) = (self.input_tokens, self.output_tokens)
                {
                    let u = json!({
                        "id": self.id,
                        "object": "chat.completion.chunk",
                        "created": 0,
                        "model": self.model,
                        "choices": [],
                        "usage": chat_usage_json(input, output),
                    });
                    out.push_str(&format!("data: {u}\n\n"));
                }
                out.push_str("data: [DONE]\n\n");
                self.done = true;
                Some(out)
            }
            _ => None,
        }
    }
}

pub fn chat_stream(
    input: impl Stream<Item = io::Result<Chunk>> + Send,
    include_usage: bool,
) -> impl Stream<Item = io::Result<Chunk>> + Send {
    async_stream::stream! {
        pin_mut!(input);
        let mut state = ChatEvents::new(include_usage);
        let mut upstream_err: Option<io::Error> = None;
        while let Some(item) = input.next().await {
            let mut chunk = match item {
                Ok(chunk) => chunk,
                Err(err) => {
                    upstream_err = Some(err);
                    break;
                }
            };
            let Some(out) = state.push_chunk(&mut chunk) else { break };
            chunk.bytes = out.into();
            yield Ok(chunk);
            if state.done { return }
        }
        yield Ok(Chunk::from(Bytes::from_static(b"data: {\"error\":{\"message\":\"Magpie-Rust: upstream event stream ended early or contained invalid SSE. Check the provider and retry.\",\"type\":\"server_error\",\"code\":\"upstream_stream_malformed\"}}\n\n")));
        yield Err(upstream_err.unwrap_or_else(|| io::Error::other("incomplete messages stream")));
    }
}

type ResponsesReject = (&'static str, &'static str);

fn extract_responses_input_text(v: &V, allow_output_text: bool) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.to_owned());
    }
    let blocks = v.as_array()?;
    if blocks.is_empty() {
        return None;
    }
    let mut out = String::new();
    for b in blocks {
        let kind = b["type"].as_str()?;
        match kind {
            "input_text" | "text" if !allow_output_text => {
                fields(b, "type text")?;
                out.push_str(b["text"].as_str()?);
            }
            "output_text" if allow_output_text => {
                fields(b, "type text annotations logprobs")?;
                out.push_str(b["text"].as_str()?);
            }
            "text" if allow_output_text => {
                fields(b, "type text")?;
                out.push_str(b["text"].as_str()?);
            }
            _ => return None,
        }
    }
    Some(out)
}

fn extract_responses_user_blocks(v: &V) -> Result<Vec<V>, ResponsesReject> {
    let invalid = || {
        (
            "invalid_responses_request",
            "content must be a string or non-empty array of content blocks",
        )
    };
    if let Some(s) = v.as_str() {
        return Ok(vec![json!({"type": "text", "text": s})]);
    }
    let blocks = v.as_array().filter(|a| !a.is_empty()).ok_or_else(invalid)?;
    let mut out = Vec::with_capacity(blocks.len());
    for b in blocks {
        let kind = b.get("type").and_then(V::as_str).ok_or_else(invalid)?;
        match kind {
            "input_text" | "text" => {
                if fields(b, "type text").is_none() {
                    return Err((
                        "unsupported_responses_item",
                        "text block contains unsupported fields",
                    ));
                }
                let t = b.get("text").and_then(V::as_str).ok_or_else(invalid)?;
                out.push(json!({"type": "text", "text": t}));
            }
            "input_image" => {
                if fields(b, "type image_url file_id detail").is_none() {
                    return Err((
                        "unsupported_responses_item",
                        "input_image contains unsupported fields",
                    ));
                }
                let url = match b.get("image_url").filter(|x| !x.is_null()) {
                    Some(V::String(s)) => s.as_str(),
                    Some(obj) if obj.is_object() => {
                        if fields(obj, "url detail").is_none() {
                            return Err((
                                "unsupported_responses_item",
                                "input_image.image_url contains unsupported fields",
                            ));
                        }
                        obj.get("url").and_then(V::as_str).ok_or_else(invalid)?
                    }
                    _ => {
                        return Err((
                            "unsupported_responses_item",
                            "input_image without image_url (e.g. file_id) cannot be translated to Anthropic Messages",
                        ));
                    }
                };
                out.push(openai_image_url_to_anthropic(
                    url,
                    "unsupported_responses_item",
                )?);
            }
            "input_file" => {
                if fields(b, "type filename file_data file_url file_id").is_none() {
                    return Err((
                        "unsupported_responses_item",
                        "input_file contains unsupported fields",
                    ));
                }
                out.push(openai_file_to_anthropic(b, "unsupported_responses_item")?);
            }
            _ => {
                return Err((
                    "unsupported_responses_item",
                    "content block type cannot be translated to Anthropic Messages",
                ));
            }
        }
    }
    Ok(out)
}

fn check_optional_item_meta(item: &V) -> Option<()> {
    if let Some(id) = item.get("id").filter(|x| !x.is_null()) {
        id.as_str()?;
    }
    if let Some(status) = item.get("status").filter(|x| !x.is_null())
        && status.as_str()? != "completed"
    {
        return None;
    }
    Some(())
}

/// Translates a stateless OpenAI Responses API request to an Anthropic Messages request.
#[cfg(test)]
pub fn responses_request(bytes: &Bytes) -> Result<(Bytes, bool), ResponsesReject> {
    responses_request_with_sessions(bytes, None)
}

/// Translates an OpenAI Responses API request to an Anthropic Messages request,
/// optionally resolving `previous_response_id`, `conversation`, and `store=true`
/// against the local gateway `SessionStore`.
pub fn responses_request_with_sessions(
    bytes: &Bytes,
    sessions: Option<&mut HistoryReader<'_>>,
) -> Result<(Bytes, bool), ResponsesReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_responses_request",
            "request is malformed or missing required fields",
        )
    })?;
    responses_request_with_sessions_from_value(&v, sessions)
}

pub fn responses_request_with_sessions_from_value(
    v: &V,
    sessions: Option<&mut HistoryReader<'_>>,
) -> Result<(Bytes, bool), ResponsesReject> {
    responses_request_with_sessions_and_caps(v, sessions, None)
}

/// [`responses_request_with_sessions_from_value`] for a target whose catalog
/// entry is known.
pub fn responses_request_with_sessions_and_caps(
    v: &V,
    sessions: Option<&mut HistoryReader<'_>>,
    target_caps: Option<&crate::model_caps::ModelCaps>,
) -> Result<(Bytes, bool), ResponsesReject> {
    let invalid = || {
        (
            "invalid_responses_request",
            "request is malformed or missing required fields",
        )
    };
    let obj = v.as_object().ok_or_else(invalid)?;

    let prev_id = match obj.get("previous_response_id").filter(|x| !x.is_null()) {
        Some(val) => {
            let s = val.as_str().filter(|s| !s.is_empty()).ok_or_else(invalid)?;
            Some(s)
        }
        None => None,
    };
    let conv_id = crate::sessions::extract_conversation_id(obj.get("conversation"))
        .map_err(|()| invalid())?;

    if prev_id.is_some() && conv_id.is_some() {
        return Err(invalid());
    }

    if let Some(store) = obj.get("store").filter(|x| !x.is_null()) {
        match store.as_bool() {
            Some(true) if sessions.is_none() => {
                return Err((
                    "unsupported_stateful_responses",
                    "store=true is stateful and cannot be translated without local session storage",
                ));
            }
            Some(_) => {}
            None => return Err(invalid()),
        }
    }
    if let Some(bg) = obj.get("background").filter(|x| !x.is_null()) {
        match bg.as_bool() {
            Some(true) => {
                return Err((
                    "unsupported_stateful_responses",
                    "background=true is stateful and cannot be translated to Anthropic Messages",
                ));
            }
            Some(false) => {}
            None => return Err(invalid()),
        }
    }

    let history_items = match (prev_id, conv_id.as_deref(), sessions) {
        (None, None, _) => Vec::new(),
        (Some(_), _, None) => {
            return Err((
                "unsupported_stateful_responses",
                "stateful field previous_response_id cannot be translated without local session storage",
            ));
        }
        (_, Some(_), None) => {
            return Err((
                "unsupported_stateful_responses",
                "stateful field conversation cannot be translated without local session storage",
            ));
        }
        (prev, conv, Some(store)) => store.expand_history(prev, conv).map_err(|err| {
            use crate::sessions::HistoryError;
            match err {
                HistoryError::ConflictingIds => invalid(),
                HistoryError::Missing => (
                    "unsupported_stateful_responses",
                    "previous_response_id was not found or expired in the local gateway session store",
                ),
                HistoryError::TooLarge => (
                    "session_history_too_large",
                    "previous_response_id history exceeded the local session storage budget. Resend the conversation with reduced input",
                ),
                HistoryError::Evicted => (
                    "session_history_evicted",
                    "previous_response_id or an ancestor was evicted from local session storage. Resend the conversation",
                ),
                HistoryError::TooDeep => (
                    "previous_response_chain_too_deep",
                    "previous_response_id chain exceeds the local gateway limit of 64 ancestors",
                ),
                HistoryError::Cycle => (
                    "invalid_responses_request",
                    "previous_response_id chain contains a cycle",
                ),
            }
        })?,
    };

    const ALLOWED: &str = "model input instructions max_output_tokens temperature top_p stream tools tool_choice parallel_tool_calls store background text previous_response_id conversation reasoning include prompt_cache_key prompt_cache_retention client_metadata metadata service_tier truncation";
    if fields(v, ALLOWED).is_none() {
        return Err((
            "unsupported_responses_field",
            "request contains fields that cannot be equivalently translated to Anthropic Messages",
        ));
    }

    if let Some(trunc) = obj.get("truncation").filter(|x| !x.is_null())
        && trunc.as_str() != Some("disabled")
    {
        return Err((
            "unsupported_responses_field",
            "truncation other than disabled cannot be translated to Anthropic Messages",
        ));
    }

    if let Some(include) = obj.get("include").filter(|x| !x.is_null()) {
        let items = include.as_array().ok_or_else(invalid)?;
        for item in items {
            let name = item.as_str().ok_or_else(invalid)?;
            // Codex CLI 0.179+ sends include:["reasoning.encrypted_content"]; degrade safely.
            if name != "reasoning.encrypted_content" {
                return Err((
                    "unsupported_responses_field",
                    "unsupported include option cannot be translated to Anthropic Messages",
                ));
            }
        }
    }

    let model = obj
        .get("model")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    let explicit_max_tokens = obj.get("max_output_tokens").is_some_and(|x| !x.is_null());
    let mut max_tokens = match obj.get("max_output_tokens").filter(|x| !x.is_null()) {
        Some(x) => match x.as_u64() {
            Some(n) if n > 0 => n,
            _ => return Err(invalid()),
        },
        None => 4096,
    };
    let mut out = serde_json::Map::new();
    if let Some(r) = obj.get("reasoning").filter(|x| !x.is_null()) {
        if fields(r, "effort summary generate_summary").is_none() {
            return Err((
                "unsupported_responses_field",
                "reasoning contains unsupported fields for Anthropic Messages",
            ));
        }
        if let Some(eff) = r.get("effort").filter(|x| !x.is_null()) {
            apply_anthropic_effort(
                &mut out,
                model,
                eff.as_str().ok_or_else(invalid)?,
                target_caps,
                &mut max_tokens,
                explicit_max_tokens,
            )?;
        }
    }
    let stream = match obj.get("stream").filter(|x| !x.is_null()) {
        Some(x) => x.as_bool().ok_or_else(invalid)?,
        None => false,
    };

    let mut format_instruction: Option<String> = None;
    if let Some(text_cfg) = obj.get("text").filter(|x| !x.is_null()) {
        if fields(text_cfg, "format verbosity").is_none() {
            return Err((
                "unsupported_responses_field",
                "text options other than format or verbosity cannot be translated to Anthropic Messages",
            ));
        }
        if let Some(verb) = text_cfg.get("verbosity").filter(|x| !x.is_null())
            && verb.as_str().is_none()
        {
            return Err(invalid());
        }
        if let Some(fmt) = text_cfg.get("format").filter(|x| !x.is_null()) {
            format_instruction = structured_output_instruction(
                fmt,
                false,
                "unsupported_responses_field",
                "invalid_responses_request",
            )?;
        }
    }

    out.insert("model".into(), json!(model));
    out.insert("max_tokens".into(), json!(max_tokens));
    if stream {
        out.insert("stream".into(), json!(true));
    }
    for key in ["temperature", "top_p"] {
        if let Some(val) = obj.get(key).filter(|x| !x.is_null()) {
            val.as_f64().ok_or_else(invalid)?;
            out.insert(key.into(), val.clone());
        }
    }

    let mut had_strict_tool = false;
    if let Some(tools) = obj.get("tools").filter(|x| !x.is_null()) {
        let arr = tools.as_array().ok_or_else(invalid)?;
        let mut mapped = Vec::with_capacity(arr.len());
        for t in arr {
            let kind = t.get("type").and_then(V::as_str).ok_or_else(invalid)?;
            if is_openai_web_search_type(kind) {
                mapped.push(openai_web_search_to_anthropic(
                    t,
                    "unsupported_responses_tool",
                )?);
                continue;
            }
            if kind == "namespace" {
                if fields(t, "type name description tools").is_none() {
                    return Err((
                        "unsupported_responses_tool",
                        "namespace tool contains unsupported fields",
                    ));
                }
                let sub_tools = t.get("tools").and_then(V::as_array).ok_or_else(invalid)?;
                for sub in sub_tools {
                    let sub_kind = sub.get("type").and_then(V::as_str).ok_or_else(invalid)?;
                    if sub_kind != "function" {
                        continue;
                    }
                    if fields(sub, "type name description parameters strict").is_none() {
                        return Err((
                            "unsupported_responses_tool",
                            "function tool contains unsupported fields",
                        ));
                    }
                    if let Some(strict) = sub.get("strict").filter(|x| !x.is_null()) {
                        match strict.as_bool() {
                            Some(true) => had_strict_tool = true,
                            Some(false) => {}
                            None => return Err(invalid()),
                        }
                    }
                    let name = sub
                        .get("name")
                        .and_then(V::as_str)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(invalid)?;
                    let schema = match sub.get("parameters").filter(|x| !x.is_null()) {
                        Some(p) => {
                            p.as_object().ok_or_else(invalid)?;
                            p.clone()
                        }
                        None => json!({"type": "object", "properties": {}}),
                    };
                    let mut tool = json!({"name": name, "input_schema": schema});
                    if let Some(d) = sub.get("description").filter(|x| !x.is_null()) {
                        let desc = d.as_str().ok_or_else(invalid)?;
                        tool["description"] = json!(desc);
                    }
                    mapped.push(tool);
                }
                continue;
            }
            if kind != "function" {
                return Err((
                    "unsupported_responses_tool",
                    "only function tools and web_search/web_search_preview can be translated to Anthropic Messages",
                ));
            }
            if fields(t, "type name description parameters strict").is_none() {
                return Err((
                    "unsupported_responses_tool",
                    "function tool contains unsupported fields",
                ));
            }
            if let Some(strict) = t.get("strict").filter(|x| !x.is_null()) {
                match strict.as_bool() {
                    Some(true) => had_strict_tool = true,
                    Some(false) => {}
                    None => return Err(invalid()),
                }
            }
            let name = t
                .get("name")
                .and_then(V::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            let schema = match t.get("parameters").filter(|x| !x.is_null()) {
                Some(p) => {
                    p.as_object().ok_or_else(invalid)?;
                    p.clone()
                }
                None => json!({"type": "object", "properties": {}}),
            };
            let mut tool = json!({"name": name, "input_schema": schema});
            if let Some(d) = t.get("description").filter(|x| !x.is_null()) {
                let desc = d.as_str().ok_or_else(invalid)?;
                tool["description"] = json!(desc);
            }
            mapped.push(tool);
        }
        if !mapped.is_empty() {
            out.insert("tools".into(), V::Array(mapped));
        }
    }

    let mut tool_choice = match obj.get("tool_choice").filter(|x| !x.is_null()) {
        Some(tc) => {
            let mapped = if let Some(s) = tc.as_str() {
                match s {
                    "auto" => json!({"type": "auto"}),
                    "required" => json!({"type": "any"}),
                    "none" => json!({"type": "none"}),
                    _ => {
                        return Err(("unsupported_responses_tool", "unsupported tool_choice mode"));
                    }
                }
            } else {
                let tc_type = tc.get("type").and_then(V::as_str).ok_or_else(invalid)?;
                if is_openai_web_search_type(tc_type) {
                    json!({"type": "tool", "name": "web_search"})
                } else {
                    if fields(tc, "type name").is_none() || tc_type != "function" {
                        return Err((
                            "unsupported_responses_tool",
                            "only function or web_search tool_choice can be translated to Anthropic Messages",
                        ));
                    }
                    let name = tc
                        .get("name")
                        .and_then(V::as_str)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(invalid)?;
                    json!({"type": "tool", "name": name})
                }
            };
            Some(mapped)
        }
        None => None,
    };
    if let Some(ptc) = obj.get("parallel_tool_calls").filter(|x| !x.is_null()) {
        let parallel = ptc.as_bool().ok_or_else(invalid)?;
        if !parallel {
            let tc = tool_choice.get_or_insert_with(|| json!({"type": "auto"}));
            if tc["type"].as_str() == Some("none") {
                return Err(invalid());
            }
            tc["disable_parallel_tool_use"] = json!(true);
        }
    }
    if let Some(tc) = tool_choice {
        out.insert("tool_choice".into(), tc);
    }

    let mut system_parts = Vec::new();
    if let Some(inst) = obj.get("instructions").filter(|x| !x.is_null()) {
        let text = inst.as_str().ok_or_else(invalid)?;
        if !text.is_empty() {
            system_parts.push(text.to_owned());
        }
    }

    let input = obj.get("input").ok_or_else(invalid)?;
    let current_items = crate::sessions::normalize_input_items(input)
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    let mut combined_items = Vec::with_capacity(history_items.len() + current_items.len());
    combined_items.extend(history_items);
    combined_items.extend(current_items);

    let mut messages = Vec::new();
    let mut seen_call_ids = std::collections::HashSet::new();
    for item in &combined_items {
        let item_obj = item.as_object().ok_or_else(invalid)?;
        let item_type = match item_obj.get("type") {
            None => None,
            Some(t) => Some(t.as_str().ok_or_else(invalid)?),
        };
        match item_type {
            None | Some("message") => {
                fields(item, "type role content id status").ok_or((
                    "unsupported_responses_item",
                    "message item contains unsupported fields",
                ))?;
                check_optional_item_meta(item).ok_or_else(invalid)?;
                let role = item_obj
                    .get("role")
                    .and_then(V::as_str)
                    .ok_or_else(invalid)?;
                let content = item_obj.get("content").ok_or_else(invalid)?;
                match role {
                    "system" | "developer" => {
                        if !messages.is_empty() {
                            return Err((
                                "unsupported_responses_item",
                                "mid-conversation system or developer messages cannot be translated without reordering",
                            ));
                        }
                        let text = extract_responses_input_text(content, false).ok_or((
                            "unsupported_responses_item",
                            "only text content blocks can be translated in system/developer messages",
                        ))?;
                        if !text.is_empty() {
                            system_parts.push(text);
                        }
                    }
                    "user" => {
                        let blocks = extract_responses_user_blocks(content)?;
                        push_anthropic_blocks(&mut messages, "user", blocks);
                    }
                    "assistant" => {
                        let text = extract_responses_input_text(content, true).ok_or((
                            "unsupported_responses_item",
                            "only plain assistant text blocks can be translated to Anthropic Messages",
                        ))?;
                        if text.is_empty() {
                            return Err(invalid());
                        }
                        push_anthropic_blocks(
                            &mut messages,
                            "assistant",
                            vec![json!({"type": "text", "text": text})],
                        );
                    }
                    _ => {
                        return Err((
                            "unsupported_responses_item",
                            "unsupported message role in input",
                        ));
                    }
                }
            }
            Some("function_call") => {
                fields(item, "type call_id name arguments id status").ok_or((
                    "unsupported_responses_item",
                    "function_call item contains unsupported fields",
                ))?;
                check_optional_item_meta(item).ok_or_else(invalid)?;
                let call_id = item_obj
                    .get("call_id")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                if !seen_call_ids.insert(call_id.to_owned()) {
                    return Err(invalid());
                }
                let name = item_obj
                    .get("name")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                let raw_args = item_obj
                    .get("arguments")
                    .and_then(V::as_str)
                    .ok_or_else(invalid)?;
                let parsed = arguments(raw_args).ok_or_else(invalid)?;
                push_anthropic_blocks(
                    &mut messages,
                    "assistant",
                    vec![json!({"type": "tool_use", "id": call_id, "name": name, "input": parsed})],
                );
            }
            Some("function_call_output") => {
                fields(item, "type call_id output id status").ok_or((
                    "unsupported_responses_item",
                    "function_call_output item contains unsupported fields",
                ))?;
                check_optional_item_meta(item).ok_or_else(invalid)?;
                let call_id = item_obj
                    .get("call_id")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                let output_val = item_obj.get("output").ok_or_else(invalid)?;
                let tool_content = if let Some(s) = output_val.as_str() {
                    json!(s)
                } else {
                    let blocks = extract_responses_user_blocks(output_val)?;
                    if blocks.len() == 1 && blocks[0]["type"].as_str() == Some("text") {
                        blocks[0]["text"].clone()
                    } else {
                        V::Array(blocks)
                    }
                };
                push_anthropic_blocks(
                    &mut messages,
                    "user",
                    vec![
                        json!({"type": "tool_result", "tool_use_id": call_id, "content": tool_content}),
                    ],
                );
            }
            Some("reasoning" | "web_search_call") => {
                // Codex echoes prior encrypted reasoning items (and session history may contain
                // web_search_call items); degrade safely when building Anthropic messages.
            }
            Some("item_reference") => {
                return Err((
                    "unsupported_stateful_responses",
                    "item_reference is stateful and cannot be translated to Anthropic Messages",
                ));
            }
            Some(_) => {
                return Err((
                    "unsupported_responses_item",
                    "input contains item types that cannot be equivalently translated to Anthropic Messages",
                ));
            }
        }
    }

    if messages.is_empty() {
        return Err(invalid());
    }
    if had_strict_tool {
        system_parts.push(STRICT_TOOL_INSTRUCTION.to_owned());
    }
    if let Some(instr) = format_instruction {
        system_parts.push(instr);
    }
    if !system_parts.is_empty() {
        out.insert("system".into(), json!(system_parts.join("\n\n")));
    }
    out.insert("messages".into(), V::Array(messages));
    mark_prompt_cache(&mut out);
    Ok((V::Object(out).to_string().into(), stream))
}

fn responses_stop_status(v: &V, tools: bool) -> Option<(&'static str, Option<&'static str>)> {
    match v.as_str()? {
        "end_turn" | "stop_sequence" if !tools => Some(("completed", None)),
        "tool_use" if tools => Some(("completed", None)),
        "max_tokens" => Some(("incomplete", Some("max_output_tokens"))),
        "refusal" if !tools => Some(("incomplete", Some("content_filter"))),
        _ => None,
    }
}

fn responses_usage_json(input: u64, output: u64) -> V {
    json!({
        "input_tokens": input,
        "output_tokens": output,
        "total_tokens": input.saturating_add(output),
    })
}

fn responses_object(
    id: &str,
    model: &str,
    status: &str,
    incomplete_reason: Option<&str>,
    output: Vec<V>,
    usage: Option<V>,
) -> V {
    let mut obj = json!({
        "id": id,
        "object": "response",
        "created_at": 0,
        "status": status,
        "error": null,
        "incomplete_details": incomplete_reason.map(|r| json!({"reason": r})),
        "model": model,
    });
    obj["output"] = V::Array(output);
    if let Some(u) = usage {
        obj["usage"] = u;
    }
    obj
}

fn responses_answer(v: V) -> Option<V> {
    if !v["error"].is_null()
        || v["type"].as_str() != Some("message")
        || v["role"].as_str() != Some("assistant")
    {
        return None;
    }
    let id = v["id"].as_str().filter(|s| !s.is_empty())?;
    let model = v["model"].as_str().filter(|s| !s.is_empty())?;
    let blocks = v["content"].as_array()?;
    if blocks.is_empty() {
        return None;
    }
    let mut output = Vec::with_capacity(blocks.len());
    let mut tool_ids = std::collections::HashSet::new();
    let mut has_tools = false;
    for (idx, b) in blocks.iter().enumerate() {
        match b["type"].as_str()? {
            "thinking" => {
                let text = b["thinking"].as_str()?;
                let summary = if text.is_empty() {
                    vec![]
                } else {
                    vec![json!({"type": "summary_text", "text": text})]
                };
                let mut item = json!({
                    "type": "reasoning",
                    "id": format!("rs_{id}_{idx}"),
                    "status": "completed",
                    "summary": summary,
                });
                if let Some(sig) = b
                    .get("signature")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                {
                    item["encrypted_content"] = json!(sig);
                }
                output.push(item);
            }
            "redacted_thinking" => {
                let mut item = json!({
                    "type": "reasoning",
                    "id": format!("rs_{id}_{idx}"),
                    "status": "completed",
                    "summary": [],
                });
                if let Some(data) = b.get("data").and_then(V::as_str).filter(|s| !s.is_empty()) {
                    item["encrypted_content"] = json!(data);
                }
                output.push(item);
            }
            "text" => {
                let text = b["text"].as_str()?;
                output.push(json!({
                    "type": "message",
                    "id": format!("msg_{id}_{idx}"),
                    "status": "completed",
                    "role": "assistant",
                    "content": [{
                        "type": "output_text",
                        "text": text,
                        "annotations": [],
                    }],
                }));
            }
            "tool_use" => {
                let tid = b["id"].as_str()?;
                let name = b["name"].as_str()?;
                if tid.is_empty() || name.is_empty() || !tool_ids.insert(tid) {
                    return None;
                }
                b["input"].as_object()?;
                has_tools = true;
                output.push(json!({
                    "type": "function_call",
                    "id": format!("fc_{id}_{idx}"),
                    "call_id": tid,
                    "name": name,
                    "arguments": b["input"].to_string(),
                    "status": "completed",
                }));
            }
            "server_tool_use" => {
                if b.get("name").and_then(V::as_str) == Some("web_search") {
                    let ws_id = b
                        .get("id")
                        .and_then(V::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("ws_{id}_{idx}"));
                    let mut item = json!({
                        "type": "web_search_call",
                        "id": ws_id,
                        "status": "completed",
                    });
                    if let Some(query) = b["input"].get("query").and_then(V::as_str) {
                        item["action"] = json!({"type": "search", "query": query});
                    }
                    output.push(item);
                }
            }
            "web_search_tool_result" => {}
            _ => return None,
        }
    }
    if output.is_empty() {
        return None;
    }
    let (status, incomplete_reason) = responses_stop_status(&v["stop_reason"], has_tools)?;
    let usage = match v.get("usage").filter(|x| !x.is_null()) {
        Some(u) => Some(responses_usage_json(
            u["input_tokens"].as_u64()?,
            u["output_tokens"].as_u64()?,
        )),
        None => None,
    };
    Some(responses_object(
        id,
        model,
        status,
        incomplete_reason,
        output,
        usage,
    ))
}

enum ActiveResponsesBlock {
    Thinking {
        block_index: usize,
        output_index: usize,
        item_id: String,
        text: String,
        signature: String,
        redacted: bool,
    },
    WebSearch {
        block_index: usize,
        output_index: usize,
        item_id: String,
        args: String,
        initial_input: V,
    },
    Ignored {
        block_index: usize,
    },
    Text {
        block_index: usize,
        output_index: usize,
        item_id: String,
        text: String,
    },
    Tool {
        block_index: usize,
        output_index: usize,
        item_id: String,
        call_id: String,
        name: String,
        args: String,
        initial_input: V,
        saw_delta: bool,
    },
}

#[derive(Default)]
struct ResponsesEvents {
    started: bool,
    id: String,
    model: String,
    seq: u64,
    next_block: usize,
    next_output_index: usize,
    active: Option<ActiveResponsesBlock>,
    output: Vec<V>,
    text_bytes: usize,
    tool_count: usize,
    tool_ids: std::collections::HashSet<String>,
    tool_bytes: usize,
    fragments: usize,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    stop: Option<(&'static str, Option<&'static str>)>,
    completed_response: Option<V>,
    done: bool,
}

impl ResponsesEvents {
    fn emit_event(&mut self, out: &mut String, event: &str, mut payload: V) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("type".into(), json!(event));
            obj.insert("sequence_number".into(), json!(self.seq));
        }
        self.seq += 1;
        let _ = write!(out, "event: {event}\ndata: {payload}\n\n");
    }

    fn push_chunk(&mut self, chunk: &mut Chunk) -> Option<String> {
        if let Some(v) = chunk.parsed.take() {
            return self.push_value(v);
        }
        self.push(&chunk.bytes)
    }

    fn push(&mut self, raw: &[u8]) -> Option<String> {
        let data = extract_sse_data(raw)?;
        if data.is_empty() {
            return Some(String::new());
        }
        if let Ok(fast) = serde_json::from_str::<AnthropicFastEvent<'_>>(&data)
            && !fast.has_error
            && let Some(kind) = fast.kind.as_deref()
        {
            match kind {
                "ping" => return Some(String::new()),
                "content_block_delta" => {
                    if !self.started || self.stop.is_some() {
                        return None;
                    }
                    let idx = usize::try_from(fast.index?).ok()?;
                    let delta = fast.delta?;
                    let delta_kind = delta.kind.as_deref()?;
                    let mut out = String::new();
                    let active = self.active.as_mut()?;
                    match (active, delta_kind) {
                        (
                            ActiveResponsesBlock::Thinking {
                                block_index,
                                output_index,
                                item_id,
                                text,
                                redacted: false,
                                ..
                            },
                            "thinking_delta",
                        ) if *block_index == idx => {
                            let part = delta.thinking.as_deref()?;
                            if !part.is_empty() {
                                self.text_bytes += part.len();
                                if self.text_bytes > 4 * 1024 * 1024 {
                                    return None;
                                }
                                text.push_str(part);
                                let seq = self.seq;
                                self.seq += 1;
                                out.reserve(item_id.len() + part.len() + 160);
                                let _ = write!(
                                    out,
                                    "event: response.reasoning_summary_text.delta\ndata: {{\"type\":\"response.reasoning_summary_text.delta\",\"sequence_number\":{seq},\"item_id\":"
                                );
                                push_json_str(&mut out, item_id);
                                let _ = write!(
                                    out,
                                    ",\"output_index\":{},\"summary_index\":0,\"delta\":",
                                    *output_index
                                );
                                push_json_str(&mut out, part);
                                out.push_str("}\n\n");
                            }
                            return Some(out);
                        }
                        (
                            ActiveResponsesBlock::Thinking {
                                block_index,
                                signature,
                                ..
                            },
                            "signature_delta",
                        ) if *block_index == idx => {
                            if let Some(sig) = delta.signature.as_deref() {
                                self.text_bytes += sig.len();
                                if self.text_bytes > 4 * 1024 * 1024 {
                                    return None;
                                }
                                signature.push_str(sig);
                            }
                            return Some(out);
                        }
                        (
                            ActiveResponsesBlock::WebSearch {
                                block_index, args, ..
                            },
                            "input_json_delta",
                        ) if *block_index == idx => {
                            if let Some(part) = delta.partial_json.as_deref() {
                                self.tool_bytes += part.len();
                                if self.tool_bytes > 1_048_576 {
                                    return None;
                                }
                                args.push_str(part);
                            }
                            return Some(out);
                        }
                        (ActiveResponsesBlock::Ignored { block_index }, _)
                            if *block_index == idx =>
                        {
                            return Some(out);
                        }
                        (
                            ActiveResponsesBlock::Text {
                                block_index,
                                output_index,
                                item_id,
                                text,
                            },
                            "text_delta",
                        ) if *block_index == idx => {
                            let part = delta.text.as_deref()?;
                            if !part.is_empty() {
                                self.text_bytes += part.len();
                                if self.text_bytes > 4 * 1024 * 1024 {
                                    return None;
                                }
                                text.push_str(part);
                                let seq = self.seq;
                                self.seq += 1;
                                out.reserve(item_id.len() + part.len() + 144);
                                let _ = write!(
                                    out,
                                    "event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"sequence_number\":{seq},\"item_id\":"
                                );
                                push_json_str(&mut out, item_id);
                                let _ = write!(
                                    out,
                                    ",\"output_index\":{},\"content_index\":0,\"delta\":",
                                    *output_index
                                );
                                push_json_str(&mut out, part);
                                out.push_str("}\n\n");
                            }
                            return Some(out);
                        }
                        (ActiveResponsesBlock::Text { block_index, .. }, "citations_delta")
                            if *block_index == idx =>
                        {
                            return Some(out);
                        }
                        (
                            ActiveResponsesBlock::Tool {
                                block_index,
                                output_index,
                                item_id,
                                args,
                                initial_input,
                                saw_delta,
                                ..
                            },
                            "input_json_delta",
                        ) if *block_index == idx => {
                            let part = delta.partial_json.as_deref()?;
                            if !part.is_empty() {
                                if !initial_input.as_object().is_some_and(|m| m.is_empty()) {
                                    return None;
                                }
                                self.tool_bytes += part.len();
                                self.fragments += 1;
                                if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                                    return None;
                                }
                                *saw_delta = true;
                                args.push_str(part);
                                let seq = self.seq;
                                self.seq += 1;
                                out.reserve(item_id.len() + part.len() + 152);
                                let _ = write!(
                                    out,
                                    "event: response.function_call_arguments.delta\ndata: {{\"type\":\"response.function_call_arguments.delta\",\"sequence_number\":{seq},\"item_id\":"
                                );
                                push_json_str(&mut out, item_id);
                                let _ =
                                    write!(out, ",\"output_index\":{},\"delta\":", *output_index);
                                push_json_str(&mut out, part);
                                out.push_str("}\n\n");
                            }
                            return Some(out);
                        }
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
        let v: V = serde_json::from_str(&data).ok()?;
        self.push_value(v)
    }

    fn push_value(&mut self, v: V) -> Option<String> {
        if !v["error"].is_null() {
            return None;
        }
        let mut out = String::new();
        let kind = v["type"].as_str()?;
        match kind {
            "ping" => Some(out),
            "error" => None,
            "message_start" => {
                if self.started {
                    return None;
                }
                let msg = &v["message"];
                if msg["type"].as_str() != Some("message")
                    || msg["role"].as_str() != Some("assistant")
                {
                    return None;
                }
                let id = msg["id"].as_str().filter(|s| !s.is_empty())?;
                let model = msg["model"].as_str().filter(|s| !s.is_empty())?;
                self.id = id.to_owned();
                self.model = model.to_owned();
                if let Some(u) = msg.get("usage").filter(|x| !x.is_null()) {
                    if let Some(i) = u["input_tokens"].as_u64() {
                        self.input_tokens = Some(i);
                    }
                    if let Some(o) = u["output_tokens"].as_u64() {
                        self.output_tokens = Some(o);
                    }
                }
                self.started = true;
                let resp =
                    responses_object(&self.id, &self.model, "in_progress", None, vec![], None);
                self.emit_event(&mut out, "response.created", json!({"response": resp}));
                let resp2 =
                    responses_object(&self.id, &self.model, "in_progress", None, vec![], None);
                self.emit_event(&mut out, "response.in_progress", json!({"response": resp2}));
                Some(out)
            }
            "content_block_start" => {
                if !self.started || self.stop.is_some() || self.active.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                if idx != self.next_block || idx >= 256 {
                    return None;
                }
                self.next_block += 1;
                let cb = &v["content_block"];
                match cb["type"].as_str()? {
                    "thinking" => {
                        let initial = cb.get("thinking").and_then(V::as_str).unwrap_or_default();
                        self.text_bytes += initial.len();
                        if self.text_bytes > 4 * 1024 * 1024 {
                            return None;
                        }
                        let out_idx = self.next_output_index;
                        self.next_output_index += 1;
                        let item_id = format!("rs_{}_{out_idx}", self.id);
                        self.emit_event(
                            &mut out,
                            "response.output_item.added",
                            json!({
                                "output_index": out_idx,
                                "item": {
                                    "type": "reasoning",
                                    "id": item_id,
                                    "status": "in_progress",
                                    "summary": [],
                                }
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.reasoning_summary_part.added",
                            json!({
                                "item_id": item_id,
                                "output_index": out_idx,
                                "summary_index": 0,
                                "part": {
                                    "type": "summary_text",
                                    "text": "",
                                }
                            }),
                        );
                        if !initial.is_empty() {
                            self.emit_event(
                                &mut out,
                                "response.reasoning_summary_text.delta",
                                json!({
                                    "item_id": item_id,
                                    "output_index": out_idx,
                                    "summary_index": 0,
                                    "delta": initial,
                                }),
                            );
                        }
                        self.active = Some(ActiveResponsesBlock::Thinking {
                            block_index: idx,
                            output_index: out_idx,
                            item_id,
                            text: initial.to_owned(),
                            signature: cb
                                .get("signature")
                                .and_then(V::as_str)
                                .unwrap_or_default()
                                .to_owned(),
                            redacted: false,
                        });
                        Some(out)
                    }
                    "redacted_thinking" => {
                        let data = cb.get("data").and_then(V::as_str).unwrap_or_default();
                        let out_idx = self.next_output_index;
                        self.next_output_index += 1;
                        let item_id = format!("rs_{}_{out_idx}", self.id);
                        self.emit_event(
                            &mut out,
                            "response.output_item.added",
                            json!({
                                "output_index": out_idx,
                                "item": {
                                    "type": "reasoning",
                                    "id": item_id,
                                    "status": "in_progress",
                                    "summary": [],
                                }
                            }),
                        );
                        self.active = Some(ActiveResponsesBlock::Thinking {
                            block_index: idx,
                            output_index: out_idx,
                            item_id,
                            text: String::new(),
                            signature: data.to_owned(),
                            redacted: true,
                        });
                        Some(out)
                    }
                    "server_tool_use" => {
                        if cb.get("name").and_then(V::as_str) == Some("web_search") {
                            let out_idx = self.next_output_index;
                            self.next_output_index += 1;
                            let item_id = cb
                                .get("id")
                                .and_then(V::as_str)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| format!("ws_{}_{out_idx}", self.id));
                            self.emit_event(
                                &mut out,
                                "response.output_item.added",
                                json!({
                                    "output_index": out_idx,
                                    "item": {
                                        "type": "web_search_call",
                                        "id": item_id,
                                        "status": "in_progress",
                                    }
                                }),
                            );
                            self.emit_event(
                                &mut out,
                                "response.web_search_call.in_progress",
                                json!({
                                    "item_id": item_id,
                                    "output_index": out_idx,
                                }),
                            );
                            self.emit_event(
                                &mut out,
                                "response.web_search_call.searching",
                                json!({
                                    "item_id": item_id,
                                    "output_index": out_idx,
                                }),
                            );
                            self.active = Some(ActiveResponsesBlock::WebSearch {
                                block_index: idx,
                                output_index: out_idx,
                                item_id,
                                args: String::new(),
                                initial_input: cb
                                    .get("input")
                                    .cloned()
                                    .unwrap_or_else(|| json!({})),
                            });
                        } else {
                            self.active = Some(ActiveResponsesBlock::Ignored { block_index: idx });
                        }
                        Some(out)
                    }
                    "web_search_tool_result" => {
                        self.active = Some(ActiveResponsesBlock::Ignored { block_index: idx });
                        Some(out)
                    }
                    "text" => {
                        let initial = cb["text"].as_str()?;
                        self.text_bytes += initial.len();
                        if self.text_bytes > 4 * 1024 * 1024 {
                            return None;
                        }
                        let out_idx = self.next_output_index;
                        self.next_output_index += 1;
                        let item_id = format!("msg_{}_{out_idx}", self.id);
                        self.emit_event(
                            &mut out,
                            "response.output_item.added",
                            json!({
                                "output_index": out_idx,
                                "item": {
                                    "type": "message",
                                    "id": item_id,
                                    "status": "in_progress",
                                    "role": "assistant",
                                    "content": [],
                                }
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.content_part.added",
                            json!({
                                "item_id": item_id,
                                "output_index": out_idx,
                                "content_index": 0,
                                "part": {
                                    "type": "output_text",
                                    "text": "",
                                    "annotations": [],
                                }
                            }),
                        );
                        if !initial.is_empty() {
                            self.emit_event(
                                &mut out,
                                "response.output_text.delta",
                                json!({
                                    "item_id": item_id,
                                    "output_index": out_idx,
                                    "content_index": 0,
                                    "delta": initial,
                                }),
                            );
                        }
                        self.active = Some(ActiveResponsesBlock::Text {
                            block_index: idx,
                            output_index: out_idx,
                            item_id,
                            text: initial.to_owned(),
                        });
                        Some(out)
                    }
                    "tool_use" => {
                        if self.tool_count >= 128 {
                            return None;
                        }
                        let call_id = cb["id"].as_str()?;
                        let name = cb["name"].as_str()?;
                        if call_id.is_empty()
                            || name.is_empty()
                            || !self.tool_ids.insert(call_id.to_owned())
                        {
                            return None;
                        }
                        let input = cb.get("input").cloned().unwrap_or_else(|| json!({}));
                        input.as_object()?;
                        self.tool_bytes += call_id.len() + name.len();
                        if self.tool_bytes > 1_048_576 {
                            return None;
                        }
                        self.tool_count += 1;
                        let out_idx = self.next_output_index;
                        self.next_output_index += 1;
                        let item_id = format!("fc_{}_{out_idx}", self.id);
                        self.emit_event(
                            &mut out,
                            "response.output_item.added",
                            json!({
                                "output_index": out_idx,
                                "item": {
                                    "type": "function_call",
                                    "id": item_id,
                                    "call_id": call_id,
                                    "name": name,
                                    "arguments": "",
                                    "status": "in_progress",
                                }
                            }),
                        );
                        self.active = Some(ActiveResponsesBlock::Tool {
                            block_index: idx,
                            output_index: out_idx,
                            item_id,
                            call_id: call_id.to_owned(),
                            name: name.to_owned(),
                            args: String::new(),
                            initial_input: input,
                            saw_delta: false,
                        });
                        Some(out)
                    }
                    _ => None,
                }
            }
            "content_block_delta" => {
                if !self.started || self.stop.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                let delta = &v["delta"];
                let active = self.active.as_mut()?;
                match (active, delta["type"].as_str()?) {
                    (
                        ActiveResponsesBlock::Thinking {
                            block_index,
                            output_index,
                            item_id,
                            text,
                            redacted: false,
                            ..
                        },
                        "thinking_delta",
                    ) if *block_index == idx => {
                        let part = delta["thinking"].as_str()?;
                        if !part.is_empty() {
                            self.text_bytes += part.len();
                            if self.text_bytes > 4 * 1024 * 1024 {
                                return None;
                            }
                            text.push_str(part);
                            let id_clone = item_id.clone();
                            let out_idx = *output_index;
                            self.emit_event(
                                &mut out,
                                "response.reasoning_summary_text.delta",
                                json!({
                                    "item_id": id_clone,
                                    "output_index": out_idx,
                                    "summary_index": 0,
                                    "delta": part,
                                }),
                            );
                        }
                        Some(out)
                    }
                    (
                        ActiveResponsesBlock::Thinking {
                            block_index,
                            signature,
                            ..
                        },
                        "signature_delta",
                    ) if *block_index == idx => {
                        if let Some(sig) = delta.get("signature").and_then(V::as_str) {
                            self.text_bytes += sig.len();
                            if self.text_bytes > 4 * 1024 * 1024 {
                                return None;
                            }
                            signature.push_str(sig);
                        }
                        Some(out)
                    }
                    (
                        ActiveResponsesBlock::WebSearch {
                            block_index, args, ..
                        },
                        "input_json_delta",
                    ) if *block_index == idx => {
                        if let Some(part) = delta.get("partial_json").and_then(V::as_str) {
                            self.tool_bytes += part.len();
                            if self.tool_bytes > 1_048_576 {
                                return None;
                            }
                            args.push_str(part);
                        }
                        Some(out)
                    }
                    (ActiveResponsesBlock::Ignored { block_index }, _) if *block_index == idx => {
                        Some(out)
                    }
                    (
                        ActiveResponsesBlock::Text {
                            block_index,
                            output_index,
                            item_id,
                            text,
                        },
                        "text_delta",
                    ) if *block_index == idx => {
                        let part = delta["text"].as_str()?;
                        if !part.is_empty() {
                            self.text_bytes += part.len();
                            if self.text_bytes > 4 * 1024 * 1024 {
                                return None;
                            }
                            text.push_str(part);
                            let id_clone = item_id.clone();
                            let out_idx = *output_index;
                            self.emit_event(
                                &mut out,
                                "response.output_text.delta",
                                json!({
                                    "item_id": id_clone,
                                    "output_index": out_idx,
                                    "content_index": 0,
                                    "delta": part,
                                }),
                            );
                        }
                        Some(out)
                    }
                    (ActiveResponsesBlock::Text { block_index, .. }, "citations_delta")
                        if *block_index == idx =>
                    {
                        Some(out)
                    }
                    (
                        ActiveResponsesBlock::Tool {
                            block_index,
                            output_index,
                            item_id,
                            args,
                            initial_input,
                            saw_delta,
                            ..
                        },
                        "input_json_delta",
                    ) if *block_index == idx => {
                        let part = delta["partial_json"].as_str()?;
                        if !part.is_empty() {
                            if !initial_input.as_object().is_some_and(|m| m.is_empty()) {
                                return None;
                            }
                            self.tool_bytes += part.len();
                            self.fragments += 1;
                            if self.tool_bytes > 1_048_576 || self.fragments > 16384 {
                                return None;
                            }
                            *saw_delta = true;
                            args.push_str(part);
                            let id_clone = item_id.clone();
                            let out_idx = *output_index;
                            self.emit_event(
                                &mut out,
                                "response.function_call_arguments.delta",
                                json!({
                                    "item_id": id_clone,
                                    "output_index": out_idx,
                                    "delta": part,
                                }),
                            );
                        }
                        Some(out)
                    }
                    _ => None,
                }
            }
            "content_block_stop" => {
                if !self.started || self.stop.is_some() {
                    return None;
                }
                let idx = usize::try_from(v["index"].as_u64()?).ok()?;
                let active = self.active.take()?;
                match active {
                    ActiveResponsesBlock::Thinking {
                        block_index,
                        output_index,
                        item_id,
                        text,
                        signature,
                        redacted,
                    } if block_index == idx => {
                        let summary = if redacted {
                            vec![]
                        } else {
                            let part = json!({
                                "type": "summary_text",
                                "text": text,
                            });
                            self.emit_event(
                                &mut out,
                                "response.reasoning_summary_text.done",
                                json!({
                                    "item_id": item_id,
                                    "output_index": output_index,
                                    "summary_index": 0,
                                    "text": text,
                                }),
                            );
                            self.emit_event(
                                &mut out,
                                "response.reasoning_summary_part.done",
                                json!({
                                    "item_id": item_id,
                                    "output_index": output_index,
                                    "summary_index": 0,
                                    "part": part,
                                }),
                            );
                            if text.is_empty() { vec![] } else { vec![part] }
                        };
                        let mut item = json!({
                            "type": "reasoning",
                            "id": item_id,
                            "status": "completed",
                            "summary": summary,
                        });
                        if !signature.is_empty() {
                            item["encrypted_content"] = json!(signature);
                        }
                        self.emit_event(
                            &mut out,
                            "response.output_item.done",
                            json!({
                                "output_index": output_index,
                                "item": item,
                            }),
                        );
                        self.output.push(item);
                        Some(out)
                    }
                    ActiveResponsesBlock::WebSearch {
                        block_index,
                        output_index,
                        item_id,
                        args,
                        initial_input,
                    } if block_index == idx => {
                        let parsed = if !args.is_empty() {
                            serde_json::from_str::<V>(&args).unwrap_or(initial_input)
                        } else {
                            initial_input
                        };
                        let mut item = json!({
                            "type": "web_search_call",
                            "id": item_id,
                            "status": "completed",
                        });
                        if let Some(q) = parsed.get("query").and_then(V::as_str) {
                            item["action"] = json!({"type": "search", "query": q});
                        }
                        self.emit_event(
                            &mut out,
                            "response.web_search_call.completed",
                            json!({
                                "item_id": item_id,
                                "output_index": output_index,
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.output_item.done",
                            json!({
                                "output_index": output_index,
                                "item": item,
                            }),
                        );
                        self.output.push(item);
                        Some(out)
                    }
                    ActiveResponsesBlock::Ignored { block_index } if block_index == idx => {
                        Some(out)
                    }
                    ActiveResponsesBlock::Text {
                        block_index,
                        output_index,
                        item_id,
                        text,
                    } if block_index == idx => {
                        let part = json!({
                            "type": "output_text",
                            "text": text,
                            "annotations": [],
                        });
                        let item = json!({
                            "type": "message",
                            "id": item_id,
                            "status": "completed",
                            "role": "assistant",
                            "content": [part],
                        });
                        self.emit_event(
                            &mut out,
                            "response.output_text.done",
                            json!({
                                "item_id": item_id,
                                "output_index": output_index,
                                "content_index": 0,
                                "text": text,
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.content_part.done",
                            json!({
                                "item_id": item_id,
                                "output_index": output_index,
                                "content_index": 0,
                                "part": part,
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.output_item.done",
                            json!({
                                "output_index": output_index,
                                "item": item,
                            }),
                        );
                        self.output.push(item);
                        Some(out)
                    }
                    ActiveResponsesBlock::Tool {
                        block_index,
                        output_index,
                        item_id,
                        call_id,
                        name,
                        args,
                        initial_input,
                        saw_delta,
                    } if block_index == idx => {
                        let final_args = if saw_delta {
                            args
                        } else {
                            let serialized = initial_input.to_string();
                            self.emit_event(
                                &mut out,
                                "response.function_call_arguments.delta",
                                json!({
                                    "item_id": item_id,
                                    "output_index": output_index,
                                    "delta": serialized,
                                }),
                            );
                            serialized
                        };
                        arguments(&final_args)?;
                        let item = json!({
                            "type": "function_call",
                            "id": item_id,
                            "call_id": call_id,
                            "name": name,
                            "arguments": final_args,
                            "status": "completed",
                        });
                        self.emit_event(
                            &mut out,
                            "response.function_call_arguments.done",
                            json!({
                                "item_id": item_id,
                                "output_index": output_index,
                                "arguments": final_args,
                            }),
                        );
                        self.emit_event(
                            &mut out,
                            "response.output_item.done",
                            json!({
                                "output_index": output_index,
                                "item": item,
                            }),
                        );
                        self.output.push(item);
                        Some(out)
                    }
                    _ => None,
                }
            }
            "message_delta" => {
                if !self.started || self.stop.is_some() || self.active.is_some() {
                    return None;
                }
                if self.output.is_empty() {
                    return None;
                }
                if let Some(u) = v.get("usage").filter(|x| !x.is_null()) {
                    if let Some(i) = u["input_tokens"].as_u64() {
                        self.input_tokens = Some(i);
                    }
                    if let Some(o) = u["output_tokens"].as_u64() {
                        self.output_tokens = Some(o);
                    }
                }
                let has_tools = self.tool_count > 0;
                self.stop = Some(responses_stop_status(
                    &v["delta"]["stop_reason"],
                    has_tools,
                )?);
                Some(out)
            }
            "message_stop" => {
                if !self.started || self.active.is_some() {
                    return None;
                }
                let (status, incomplete_reason) = self.stop?;
                let usage = match (self.input_tokens, self.output_tokens) {
                    (Some(i), Some(o)) => Some(responses_usage_json(i, o)),
                    _ => None,
                };
                let resp = responses_object(
                    &self.id,
                    &self.model,
                    status,
                    incomplete_reason,
                    std::mem::take(&mut self.output),
                    usage,
                );
                self.completed_response = Some(resp.clone());
                let terminal = if status == "completed" {
                    "response.completed"
                } else {
                    "response.incomplete"
                };
                self.emit_event(&mut out, terminal, json!({"response": resp}));
                self.done = true;
                Some(out)
            }
            _ => None,
        }
    }
}

pub fn responses_stream(
    input: impl Stream<Item = io::Result<Chunk>> + Send,
) -> impl Stream<Item = io::Result<Chunk>> + Send {
    async_stream::stream! {
        pin_mut!(input);
        let mut state = ResponsesEvents::default();
        let mut upstream_err: Option<io::Error> = None;
        while let Some(item) = input.next().await {
            let mut chunk = match item {
                Ok(chunk) => chunk,
                Err(err) => {
                    upstream_err = Some(err);
                    break;
                }
            };
            let Some(out) = state.push_chunk(&mut chunk) else { break };
            chunk.bytes = out.into();
            if let Some(resp) = state.completed_response.take() {
                chunk.completed_response = Some(resp);
            }
            yield Ok(chunk);
            if state.done { return }
        }
        yield Ok(Chunk::from(Bytes::from_static(b"event: error\ndata: {\"type\":\"error\",\"code\":\"upstream_stream_malformed\",\"message\":\"Magpie-Rust: upstream event stream ended early or contained invalid SSE. Check the provider and retry.\",\"param\":null}\n\n")));
        yield Err(upstream_err.unwrap_or_else(|| io::Error::other("incomplete messages stream")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_json_error(modes: &[Mode], mut reply: V) {
        for &mode in modes {
            reply["error"] = V::Null;
            let bytes = translate_json_value(mode, reply.clone(), None).unwrap();
            assert!(std::str::from_utf8(&bytes).unwrap().contains("hello"));
            reply["error"] = json!({"message":"upstream failed"});
            assert!(translate_json_value(mode, reply.clone(), None).is_none());
        }
    }

    #[test]
    fn chat_json_null_error() {
        check_json_error(
            &[Mode::MessagesToChat, Mode::ResponsesToChat],
            json!({"id":"c","model":"m","choices":[{"message":{"role":"assistant","content":"hello"},"finish_reason":"stop"}]}),
        );
    }

    #[test]
    fn messages_json_null_error() {
        check_json_error(
            &[Mode::ChatToMessages, Mode::ResponsesToMessages],
            json!({"id":"msg","model":"m","type":"message","role":"assistant","content":[{"type":"text","text":"hello"}],"stop_reason":"end_turn"}),
        );
    }

    #[test]
    fn responses_json_null_error() {
        check_json_error(
            &[Mode::MessagesToResponses],
            json!({"id":"r","model":"m","status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hello"}]}]}),
        );
    }

    // Exercise both the initial envelope and the fast delta path. A real
    // error on any frame must prevent the downstream success marker.
    async fn check_sse_error(mode: Mode, frames: &[V], terminal: &str) {
        for bad in std::iter::once(None).chain((0..frames.len()).map(Some)) {
            let input = futures_util::stream::iter(frames.iter().cloned().enumerate().map(
                |(i, mut frame)| {
                    frame["error"] = if bad == Some(i) {
                        json!({"message":"upstream failed"})
                    } else {
                        V::Null
                    };
                    Ok(Chunk::from(Bytes::from(format!("data: {frame}\n\n"))))
                },
            ));
            let output = match mode {
                Mode::MessagesToChat => stream(input).boxed(),
                Mode::ResponsesToChat => {
                    responses_chat::chat_to_responses_stream(input, None).boxed()
                }
                Mode::ChatToMessages => chat_stream(input, false).boxed(),
                Mode::ResponsesToMessages => responses_stream(input).boxed(),
                Mode::MessagesToResponses => messages_from_responses_stream(input).boxed(),
                _ => unreachable!(),
            }
            .collect::<Vec<_>>()
            .await;
            let wire: String = output
                .iter()
                .flatten()
                .map(|c| std::str::from_utf8(&c.bytes).unwrap())
                .collect();
            assert_eq!(
                output.iter().all(Result::is_ok),
                bad.is_none(),
                "{bad:?}: {wire}"
            );
            assert_eq!(wire.contains(terminal), bad.is_none(), "{bad:?}: {wire}");
            if bad.is_none() {
                assert!(wire.contains("hello"));
            }
        }
    }

    #[tokio::test]
    async fn chat_sse_null_error() {
        let frames = [
            json!({"id":"c","model":"m","choices":[{"delta":{"role":"assistant"}}]}),
            json!({"choices":[{"delta":{"content":"hello"}}]}),
            json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
        ];
        check_sse_error(Mode::MessagesToChat, &frames, "message_stop").await;
        check_sse_error(Mode::ResponsesToChat, &frames, "response.completed").await;
    }

    #[tokio::test]
    async fn messages_sse_null_error() {
        let frames = [
            json!({"type":"message_start","message":{"id":"msg","model":"m","type":"message","role":"assistant","content":[]}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"hello"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":1}}),
            json!({"type":"message_stop"}),
        ];
        check_sse_error(Mode::ChatToMessages, &frames, "[DONE]").await;
        check_sse_error(Mode::ResponsesToMessages, &frames, "response.completed").await;
    }

    #[tokio::test]
    async fn responses_sse_null_error() {
        let frames = [
            json!({"type":"response.created","response":{"id":"r","model":"m","error":null}}),
            json!({"type":"response.output_item.added","output_index":0,"item":{"id":"msg","type":"message","role":"assistant","content":[]}}),
            json!({"type":"response.output_text.delta","output_index":0,"delta":"hello"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"msg","role":"assistant","content":[{"type":"output_text","text":"hello"}]}}),
            json!({"type":"response.completed","response":{"id":"r","status":"completed","error":null}}),
        ];
        check_sse_error(Mode::MessagesToResponses, &frames, "message_stop").await;
    }

    #[test]
    fn anthropic_sdk_can_accumulate_chat_usage_even_if_provider_omits_it() {
        for count in [None, Some(7)] {
            let mut state = Events::default();
            let start=state.push(br#"data: {"id":"c1","model":"m","choices":[{"delta":{"content":"hi"},"finish_reason":"stop"}]}"#).unwrap();
            assert!(start.contains(r#""usage":{"input_tokens":0,"output_tokens":0}"#));
            if count.is_some() {
                state.push(br#"data: {"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":7}}"#).unwrap();
            }
            let end = state.push(b"data: [DONE]").unwrap();
            let delta: V =
                serde_json::from_str(end.lines().find_map(|l| l.strip_prefix("data: ")).unwrap())
                    .unwrap();
            assert_eq!(delta["usage"]["output_tokens"], count.unwrap_or(0));
        }
    }

    #[tokio::test]
    async fn an_empty_stream_without_a_terminal_event_is_still_an_error() {
        let start = Bytes::from_static(
            b"event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_x\",\"model\":\"m\"}}\n\n",
        );
        let input = futures_util::stream::iter([Ok(Chunk::from(start))]);
        let chunks = messages_from_responses_stream(input)
            .collect::<Vec<_>>()
            .await;
        assert!(chunks.last().unwrap().is_err());
        let events: String = chunks
            .iter()
            .flatten()
            .map(|c| std::str::from_utf8(&c.bytes).unwrap())
            .collect();
        assert!(events.contains("upstream_stream_malformed"));
        assert!(!events.contains("message_stop"));
    }

    #[test]
    fn empty_responses_require_an_explicit_token_limit_terminal() {
        let valid = json!({"id":"resp_cap","model":"m","output":[],"status":"incomplete",
            "incomplete_details":{"reason":"max_output_tokens"}});
        let start = || {
            let mut state = MessagesFromResponsesEvents::default();
            state
                .push_value(
                    json!({"type":"response.created","response":{"id":"resp_cap","model":"m"}}),
                )
                .unwrap();
            state
        };
        for (key, value) in [
            ("status", json!("completed")),
            ("status", json!("failed")),
            ("error", json!({"type":"invalid_request_error"})),
            ("incomplete_details", json!(null)),
            ("incomplete_details", json!({"reason":"content_filter"})),
            ("output", json!(null)),
            ("output", json!([{"type":"message","content":[]}])),
        ] {
            let mut invalid = valid.clone();
            invalid[key] = value;
            assert!(messages_from_responses_answer(invalid.clone()).is_none());
            assert!(
                start()
                    .push_value(json!({"type":"response.incomplete","response":invalid}))
                    .is_none()
            );
        }
        for kind in [
            "response.completed",
            "response.failed",
            "response.cancelled",
            "error",
        ] {
            assert!(
                start()
                    .push_value(json!({"type":kind,"response":valid}))
                    .is_none()
            );
        }
        let mut partial = start();
        partial.push_value(json!({"type":"response.output_item.added","output_index":0,"item":{"id":"msg_x","type":"message","role":"assistant"}})).unwrap();
        assert!(
            partial
                .push_value(json!({"type":"response.incomplete","response":valid}))
                .is_none()
        );
    }

    #[test]
    fn messages_effort_translation_respects_target_catalog_and_legacy_defaults() {
        let declared = crate::model_caps::ModelCaps::from_row(&json!({
            "supported_reasoning_levels": [
                {"effort":"low"}, {"effort":"medium"}, {"effort":"high"},
                {"effort":"xhigh"}, {"effort":"max"}
            ]
        }))
        .unwrap();
        let denied = crate::model_caps::ModelCaps::from_row(&json!({"reasoning":false})).unwrap();
        let convert = |request: V, caps| -> Result<Option<V>, BridgeReject> {
            let (out, streamed) = messages_to_responses_request_from_value(&request, caps)?;
            let out: V = serde_json::from_slice(&out).unwrap();
            assert_eq!(out.get("stream"), streamed.then_some(&V::Bool(true)));
            Ok(out.get("reasoning").cloned())
        };
        for stream in [false, true] {
            for thinking in [V::Null, json!({"type":"adaptive"})] {
                let mut request = json!({
                    "model":"synthetic", "max_tokens":32768, "stream":stream,
                    "messages":[{"role":"user","content":"OrcaQA"}]
                });
                if !thinking.is_null() {
                    request["thinking"] = thinking;
                }
                for effort in ["low", "medium", "high", "xhigh", "max"] {
                    request["output_config"] = json!({"effort":effort});
                    let expected = Some(json!({"effort": effort, "summary": "auto"}));
                    assert_eq!(
                        convert(request.clone(), Some(&declared)),
                        Ok(expected.clone())
                    );
                    assert_eq!(convert(request.clone(), None), Ok(expected));
                    assert_eq!(
                        convert(request.clone(), Some(&denied)).unwrap_err().0,
                        "unsupported_messages_effort"
                    );
                }
                request["output_config"] = json!({"effort":"ultra"});
                assert_eq!(
                    convert(request.clone(), Some(&declared)).unwrap_err().0,
                    "unsupported_messages_effort"
                );
                request["output_config"] = json!({"effort":"unknown"});
                assert_eq!(
                    convert(request.clone(), Some(&declared)).unwrap_err().0,
                    "unsupported_messages_effort"
                );
                request["output_config"] = json!({"effort":42});
                assert_eq!(
                    convert(request, None).unwrap_err().0,
                    "invalid_messages_request"
                );
            }
        }

        let mut request = json!({
            "model":"synthetic", "max_tokens":32768,
            "messages":[{"role":"user","content":"OrcaQA"}]
        });
        assert_eq!(convert(request.clone(), Some(&denied)), Ok(None));
        request["thinking"] = json!({"type":"adaptive"});
        assert_eq!(
            convert(request.clone(), None),
            Ok(Some(json!({"effort":"medium","summary":"auto"})))
        );
        for (budget, effort) in [(2048, "low"), (8192, "medium"), (8193, "high")] {
            request["thinking"] = json!({"type":"enabled","budget_tokens":budget});
            assert_eq!(
                convert(request.clone(), None),
                Ok(Some(json!({"effort":effort,"summary":"auto"})))
            );
        }
        request["thinking"] = json!({"type":"disabled"});
        assert_eq!(convert(request.clone(), Some(&declared)), Ok(None));
        request["output_config"] = json!({"effort":"max"});
        assert_eq!(
            convert(request.clone(), Some(&declared)).unwrap_err().0,
            "unsupported_messages_effort"
        );

        request["thinking"] = json!({"type":"adaptive"});
        let (chat, _) = request_from_value(request.clone()).unwrap();
        assert_eq!(
            serde_json::from_slice::<V>(&chat).unwrap()["reasoning_effort"],
            "max"
        );
        request["output_config"]["effort"] = json!("xhigh");
        let (chat, _) = request_from_value(request).unwrap();
        assert_eq!(
            serde_json::from_slice::<V>(&chat).unwrap()["reasoning_effort"],
            "xhigh"
        );
    }

    #[test]
    fn messages_to_chat_preserves_standard_high_effort_and_rejects_catalog_denials() {
        let limited = crate::model_caps::ModelCaps::from_row(&json!({
            "reasoning_levels": ["low", "medium", "high"]
        }))
        .unwrap();
        for (effort, adaptive) in [("xhigh", true), ("max", false)] {
            let mut request = json!({
                "model":"synthetic", "max_tokens":32768,
                "messages":[{"role":"user","content":"OrcaQA"}],
                "output_config":{"effort":effort}
            });
            if adaptive {
                request["thinking"] = json!({"type":"adaptive"});
            }
            let (body, _) = request_from_value_with_caps(request, None).unwrap();
            let body: V = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["reasoning_effort"], effort);
        }
        let mut disabled = json!({
            "model":"synthetic", "max_tokens":32768,
            "messages":[{"role":"user","content":"OrcaQA"}],
            "thinking":{"type":"disabled"},
            "output_config":{"effort":"max"}
        });
        assert_eq!(
            request_from_value_with_caps(disabled.clone(), None)
                .unwrap_err()
                .0,
            "unsupported_messages_effort"
        );
        disabled["thinking"] = json!({"type":"adaptive"});
        assert_eq!(
            request_from_value_with_caps(disabled, Some(&limited))
                .unwrap_err()
                .0,
            "unsupported_messages_effort"
        );
        let no_effort = json!({
            "model":"synthetic", "max_tokens":32768,
            "messages":[{"role":"user","content":"OrcaQA"}]
        });
        let (body, _) = request_from_value_with_caps(no_effort, Some(&limited)).unwrap();
        assert!(
            serde_json::from_slice::<V>(&body)
                .unwrap()
                .get("reasoning_effort")
                .is_none()
        );
    }

    #[test]
    fn xhigh_inline_system_effort_survives_tool_continuation() {
        let mut req = json!({
            "model":"m","max_tokens":256,"thinking":{"type":"adaptive"},
            "output_config":{"effort":"xhigh"},
            "messages":[
                {"role":"user","content":"start"},
                {"role":"system","content":"rule","output_config":{"effort":"xhigh"}},
                {"role":"assistant","content":[{"type":"tool_use","id":"id1","name":"lookup","input":{},"caller":{"type":"direct"}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"id1","content":"done"}]}
            ]
        });
        for stream in [true, false] {
            req["stream"] = json!(stream);
            let (raw, streamed) = request_from_value(req.clone()).unwrap();
            assert_eq!(streamed, stream);
            let chat: V = serde_json::from_slice(&raw).unwrap();
            assert_eq!(chat["reasoning_effort"], "xhigh");
            assert_eq!(chat["messages"][1]["content"], "rule");
            assert_eq!(chat["messages"][3]["tool_call_id"], "id1");
            let (raw, streamed) = messages_to_responses_request_from_value(&req, None).unwrap();
            assert_eq!(streamed, stream);
            let resp: V = serde_json::from_slice(&raw).unwrap();
            assert_eq!(resp["reasoning"]["effort"], "xhigh");
            assert_eq!(resp["input"][1]["role"], "system");
            assert_eq!(resp["input"][3]["call_id"], "id1");
        }
        for root in [json!({"effort":"high"}), V::Null] {
            req["output_config"] = root;
            assert_eq!(
                request_from_value(req.clone()).unwrap_err().0,
                "unsupported_messages_field"
            );
            assert_eq!(
                messages_to_responses_request_from_value(&req, None)
                    .unwrap_err()
                    .0,
                "unsupported_messages_field"
            );
        }
    }

    #[test]
    fn inline_system_turns_keep_their_position_and_only_mirror_request_effort() {
        let mut request = json!({
            "model":"m", "max_tokens":64, "system":"global",
            "output_config":{"effort":"medium"},
            "messages":[
                {"role":"user","content":"start"},
                {"role":"system","content":[{"type":"text","text":"rule","cache_control":{"type":"ephemeral"}}],
                 "output_config":{"effort":"medium"}},
                {"role":"assistant","content":[{"type":"tool_use","id":"call_one","name":"read","input":{}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_one","content":"result"}]},
                {"role":"system","content":"next"},
                {"role":"user","content":"continue"}
            ]
        });
        for stream in [true, false] {
            request["stream"] = json!(stream);
            let (chat, streamed) = request_from_value(request.clone()).unwrap();
            assert_eq!(streamed, stream);
            let chat: V = serde_json::from_slice(&chat).unwrap();
            assert_eq!(chat["reasoning_effort"], "medium");
            assert_eq!(
                chat["messages"][2],
                json!({"role":"system","content":"rule"})
            );
            assert_eq!(chat["messages"][3]["tool_calls"][0]["id"], "call_one");
            assert_eq!(chat["messages"][4]["tool_call_id"], "call_one");
            assert_eq!(chat["messages"][5]["content"], "next");
            let (raw, streamed) = messages_to_responses_request_from_value(&request, None).unwrap();
            assert_eq!(streamed, stream);
            let resp: V = serde_json::from_slice(&raw).unwrap();
            assert_eq!(resp["reasoning"]["effort"], "medium");
            assert_eq!(resp["instructions"], "global");
            assert_eq!(resp["input"][1]["role"], "system");
            assert_eq!(resp["input"][1]["content"][0]["text"], "rule");
            assert_eq!(resp["input"][2]["call_id"], "call_one");
            assert_eq!(resp["input"][3]["call_id"], "call_one");
            assert_eq!(resp["input"][3]["output"], "result");
            assert_eq!(resp["input"][4]["role"], "system");
            assert_eq!(resp["input"][4]["content"][0]["text"], "next");
            assert_eq!(resp["input"].as_array().unwrap().len(), 6);
        }
        for local in [
            json!({"effort":"low"}),
            json!({"effort":"medium","format":{}}),
            json!(null),
        ] {
            request["messages"][1]["output_config"] = local;
            for err in [
                request_from_value(request.clone()).unwrap_err(),
                messages_to_responses_request_from_value(&request, None).unwrap_err(),
            ] {
                assert_eq!(err.0, "unsupported_messages_field");
                assert!(err.1.contains("output_config"));
            }
        }
        request["messages"][1]["output_config"] = json!({"effort":"medium"});
        request["messages"][1]["content"] =
            json!([{"type":"tool_result","tool_use_id":"unsafe","content":"no"}]);
        assert!(request_from_value(request.clone()).is_err());
        assert!(messages_to_responses_request_from_value(&request, None).is_err());
    }

    #[test]
    fn messages_direct_tool_history_keeps_both_wire_formats_equivalent() {
        let mut req = json!({"model":"demo","max_tokens":64,"stream":true,"messages":[
            {"role":"user","content":"lookup"},
            {"role":"assistant","content":[{"type":"tool_use","id":"call_1","name":"lookup","input":{"id":"a"}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1","content":"done"}]}
        ]});
        let chat = request_from_value(req.clone()).unwrap();
        let resp = messages_to_responses_request_from_value(&req, None).unwrap();
        req["messages"][1]["content"][0]["caller"] = json!({"type":"direct"});
        assert_eq!(request_from_value(req.clone()).unwrap(), chat);
        assert_eq!(
            messages_to_responses_request_from_value(&req, None).unwrap(),
            resp
        );
        for invalid in [
            json!(null),
            json!({}),
            json!({"type":"direct","id":"other"}),
            json!({"type":"code_execution_20250825","tool_id":"server"}),
        ] {
            req["messages"][1]["content"][0]["caller"] = invalid;
            assert!(request_from_value(req.clone()).is_err());
            assert!(messages_to_responses_request_from_value(&req, None).is_err());
        }
    }

    #[test]
    fn messages_tool_streaming_hint_is_local_to_anthropic() {
        let original = json!({"model":"demo","messages":[{"role":"user","content":"hi"}],"max_tokens":64,"stream":true,
            "tools":[{"name":"lookup","description":"Read","input_schema":{"type":"object","properties":{"id":{"type":"string"}}}}]});
        let chat = request_from_value(original.clone()).unwrap();
        let responses = messages_to_responses_request_from_value(&original, None).unwrap();
        for flag in [json!(true), json!(false)] {
            let mut v = original.clone();
            v["tools"][0]["eager_input_streaming"] = flag;
            assert_eq!(request_from_value(v.clone()).unwrap(), chat);
            assert_eq!(
                messages_to_responses_request_from_value(&v, None).unwrap(),
                responses
            );
        }
        for field in ["eager_input_streaming", "other_setting"] {
            let mut v = original.clone();
            v["tools"][0][field] = json!("invalid");
            assert!(request_from_value(v.clone()).is_err());
            assert!(messages_to_responses_request_from_value(&v, None).is_err());
        }
    }

    #[test]
    fn content_type_diagnostic_strips_controls_and_bounds_length() {
        let raw = format!("application/json\u{7}\u{1b}{}", "x".repeat(200));
        let sanitized = sanitize_content_type(&raw);
        assert!(!sanitized.chars().any(char::is_control));
        assert_eq!(sanitized.len(), 128);
        assert_eq!(&sanitized[..16], "application/json");
    }

    #[test]
    fn invalid_data_never_completes() {
        for data in ["data: [DONE]", "data: nonsense", "data: {\"error\":{}}"] {
            assert!(Events::default().push(data.as_bytes()).is_none());
        }
        assert!(arguments("{").is_none());
        assert!(answer(json!({"choices":[]})).is_none());
        let v = json!({"model":"m","max_tokens":1,"messages":[{"role":"user","content":[{"type":"image"}]}]});
        assert!(request(&v.to_string().into()).is_err());
    }

    #[tokio::test]
    async fn errors_and_truncation_cannot_emit_success() {
        let start=Bytes::from_static(br#"data: {"id":"i","model":"m","choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]}"#);
        let complete = stream(futures_util::stream::iter([Ok(Chunk::from(start.clone()))]))
            .collect::<Vec<_>>()
            .await;
        assert!(complete.iter().all(Result::is_ok));
        assert!(
            String::from_utf8_lossy(&complete.last().unwrap().as_ref().unwrap().bytes)
                .contains("message_stop")
        );
        let unfinished = Bytes::from_static(br#"data: {"id":"i","model":"m","choices":[{"delta":{"content":"ok"},"finish_reason":null}]}"#);
        for (first, suffix) in [
            (unfinished, vec![]),
            (start.clone(), vec![Err(io::Error::other("disconnect"))]),
            (
                start,
                vec![Ok(Chunk::from(Bytes::from_static(
                    br#"data: {"error":{"message":"private"}}"#,
                )))],
            ),
        ] {
            let chunks = std::iter::once(Ok(Chunk::from(first))).chain(suffix);
            let result = stream(futures_util::stream::iter(chunks))
                .collect::<Vec<_>>()
                .await;
            assert!(result.last().unwrap().is_err());
            let body: String = result
                .iter()
                .flatten()
                .map(|c| std::str::from_utf8(&c.bytes).unwrap())
                .collect();
            assert!(body.contains("event: error"));
            assert!(!body.contains("message_stop") && !body.contains("private"));
        }
    }

    #[test]
    fn finish_requires_valid_arguments_for_every_tool() {
        for (finish, expected) in [("stop", "end_turn"), ("length", "max_tokens")] {
            let mut e = Events::default();
            let data = json!({"id":"i","model":"m","choices":[{"delta":{"content":"hello"},"finish_reason":finish}]});
            e.push(format!("data: {data}").as_bytes()).unwrap();
            assert!(e.push(b"data: [DONE]").unwrap().contains(expected));
        }
        let mut e = Events::default();
        let data = json!({"id":"i","model":"m","choices":[{"delta":{"tool_calls":[
            {"index":0,"id":"a","function":{"name":"get","arguments":"{}"}},
            {"index":1,"id":"b","function":{"name":"get","arguments":"{"}}
        ]},"finish_reason":"tool_calls"}]});
        assert!(e.push(format!("data: {data}").as_bytes()).is_none());
    }

    #[test]
    fn interleaved_metadata_and_argument_visibility() {
        let mut e = Events::default();
        let mut push = |call: V| {
            let v = json!({"id":"m","model":"m","choices":[{"delta":{"tool_calls":[call]}}]});
            e.push(format!("data: {v}").as_bytes()).unwrap()
        };
        assert!(
            !push(json!({"index":1,"id":"call_","function":{"name":"we"}}))
                .contains("content_block_start")
        );
        assert!(push(json!({"index":0,"id":"call_","function":{"name":"ti"}})).is_empty());
        assert!(
            push(json!({"index":1,"id":"B","function":{"name":"ather","arguments":"{"}}))
                .is_empty()
        );
        let first = push(json!({"index":0,"id":"A","function":{"name":"me","arguments":"{"}}));
        assert!(
            first.contains("call_A")
                && first.contains("time")
                && first.contains("input_json_delta")
        );
        assert!(push(json!({"index":1,"function":{"arguments":"}"}})).is_empty());
        assert!(push(json!({"index":0,"function":{"arguments":"}"}})).contains("input_json_delta"));
        let tail = e
            .push(br#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#)
            .unwrap();
        assert!(tail.contains("call_B") && tail.contains("weather"));
        assert_eq!(tail.matches("input_json_delta").count(), 2);
        assert!(!tail.contains("message_stop"));
        assert!(e.push(b"data: [DONE]").unwrap().contains("message_stop"));
    }

    #[test]
    fn chat_request_maps_system_tools_parallel_results_and_fails_closed() {
        let req = json!({
            "model": "claude-sonnet-4-5",
            "stream": true,
            "stream_options": {"include_usage": true},
            "stop": "END",
            "tool_choice": "required",
            "parallel_tool_calls": false,
            "tools": [{
                "type": "function",
                "function": {"name": "get_weather", "description": "Weather", "parameters": {"type": "object"}}
            }],
            "messages": [
                {"role": "system", "content": "Be brief."},
                {"role": "developer", "content": [{"type": "text", "text": "Use tools."}]},
                {"role": "user", "content": "NYC and SF?"},
                {"role": "assistant", "content": null, "tool_calls": [
                    {"id": "c1", "type": "function", "function": {"name": "get_weather", "arguments": "{\"city\":\"NYC\"}"}},
                    {"id": "c2", "type": "function", "function": {"name": "get_weather", "arguments": "{\"city\":\"SF\"}"}}
                ]},
                {"role": "tool", "tool_call_id": "c1", "content": "sunny"},
                {"role": "tool", "tool_call_id": "c2", "content": "foggy"}
            ]
        });
        let (bytes, stream, include_usage) = chat_request(&req.to_string().into()).unwrap();
        assert!(stream && include_usage);
        let out: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out["max_tokens"], 4096);
        assert_eq!(out["system"], "Be brief.\n\nUse tools.");
        assert_eq!(out["stop_sequences"], json!(["END"]));
        assert_eq!(
            out["tool_choice"],
            json!({"type": "any", "disable_parallel_tool_use": true})
        );
        assert_eq!(out["tools"][0]["name"], "get_weather");
        assert_eq!(out["tools"][0]["input_schema"], json!({"type": "object"}));
        // Consecutive tool results are merged into a single Anthropic user message.
        let msgs = out["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[2]["role"], "user");
        assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
        assert_eq!(msgs[2]["content"][0]["tool_use_id"], "c1");
        assert_eq!(msgs[2]["content"][1]["type"], "tool_result");
        assert_eq!(msgs[2]["content"][1]["tool_use_id"], "c2");

        // Fail closed on unsupported or invalid fields.
        for bad in [
            json!({"model":"m","max_tokens":0,"messages":[{"role":"user","content":"hi"}]}),
            json!({"model":"m","n":2,"messages":[{"role":"user","content":"hi"}]}),
            json!({"model":"m","stream":false,"stream_options":{"include_usage":true},"messages":[{"role":"user","content":"hi"}]}),
            json!({"model":"m","messages":[{"role":"user","content":[{"type":"image_url","image_url":{"url":"x"}}]}]}),
            json!({"model":"m","messages":[{"role":"user","content":[{"type":"input_audio","input_audio":{"data":"AA==","format":"wav"}}]}]}),
            json!({"model":"m","messages":[{"role":"user","content":"hi"},{"role":"system","content":"late"}]}),
            json!({"model":"m","tools":[{"type":"file_search"}],"messages":[{"role":"user","content":"hi"}]}),
        ] {
            assert!(chat_request(&bad.to_string().into()).is_err(), "{bad}");
        }
    }

    #[test]
    fn chat_stream_maps_parallel_tools_usage_and_stop_reasons() {
        let mut e = ChatEvents::new(true);
        let mut all = String::new();
        for ev in [
            json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude","content":[],"stop_reason":null,"usage":{"input_tokens":12,"output_tokens":1}}}),
            json!({"type":"ping"}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"weather","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"NYC\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t2","name":"time","input":{}}}),
            json!({"type":"content_block_stop","index":2}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":9}}),
            json!({"type":"message_stop"}),
        ] {
            all.push_str(&e.push(format!("data: {ev}").as_bytes()).unwrap());
        }
        assert!(e.done);
        let lines: Vec<&str> = all
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .collect();
        assert_eq!(*lines.last().unwrap(), "[DONE]");
        let chunks: Vec<V> = lines[..lines.len() - 1]
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(chunks[0]["choices"][0]["delta"]["role"], "assistant");
        assert_eq!(chunks[1]["choices"][0]["delta"]["content"], "Checking");
        // Tool 0 (from Anthropic block 1)
        assert_eq!(
            chunks[2]["choices"][0]["delta"]["tool_calls"][0]["index"],
            0
        );
        assert_eq!(
            chunks[2]["choices"][0]["delta"]["tool_calls"][0]["id"],
            "t1"
        );
        assert_eq!(
            chunks[3]["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"],
            "{\"city\":"
        );
        assert_eq!(
            chunks[4]["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"],
            "\"NYC\"}"
        );
        // Tool 1 (from Anthropic block 2, empty input emits "{}")
        assert_eq!(
            chunks[5]["choices"][0]["delta"]["tool_calls"][0]["index"],
            1
        );
        assert_eq!(
            chunks[5]["choices"][0]["delta"]["tool_calls"][0]["id"],
            "t2"
        );
        assert_eq!(
            chunks[6]["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"],
            "{}"
        );
        // Finish + usage
        assert_eq!(chunks[7]["choices"][0]["finish_reason"], "tool_calls");
        assert_eq!(
            chunks[8]["usage"],
            json!({"prompt_tokens": 12, "completion_tokens": 9, "total_tokens": 21})
        );
    }

    #[tokio::test]
    async fn chat_stream_errors_truncation_and_bad_tool_json_never_done() {
        let start = Bytes::from_static(
            br#"data: {"type":"message_start","message":{"id":"m1","type":"message","role":"assistant","model":"c","content":[],"usage":{"input_tokens":1,"output_tokens":0}}}"#,
        );
        let block = Bytes::from_static(
            br#"data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"f","input":{}}}"#,
        );
        let bad_json = Bytes::from_static(
            br#"data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{"}}"#,
        );
        let stop_block = Bytes::from_static(br#"data: {"type":"content_block_stop","index":0}"#);
        for suffix in [
            vec![],
            vec![Err(io::Error::other("disconnect"))],
            vec![Ok(Chunk::from(Bytes::from_static(
                br#"data: {"type":"error","error":{"type":"api_error","message":"private"}}"#,
            )))],
            vec![
                Ok(Chunk::from(block)),
                Ok(Chunk::from(bad_json)),
                Ok(Chunk::from(stop_block)),
            ],
        ] {
            let chunks = std::iter::once(Ok(Chunk::from(start.clone()))).chain(suffix);
            let result = chat_stream(futures_util::stream::iter(chunks), true)
                .collect::<Vec<_>>()
                .await;
            assert!(result.last().unwrap().is_err());
            let body: String = result
                .iter()
                .flatten()
                .map(|c| std::str::from_utf8(&c.bytes).unwrap())
                .collect();
            assert!(
                body.contains("upstream_stream_malformed")
                    && body.contains("Magpie-Rust: upstream event stream")
            );
            assert!(!body.contains("[DONE]") && !body.contains("private"));
        }
    }

    #[test]
    fn opus_55_responses_preserve_effort_model_and_output_limit() {
        for model in ["claude-opus-5-5", "tripo-claude/claude-opus-5-5"] {
            for effort in ["low", "medium", "high", "xhigh", "max"] {
                for limit in [None, Some(1024), Some(32768)] {
                    let mut request = json!({
                        "model": model, "input": "synthetic", "stream": true,
                        "reasoning": {"effort": effort},
                        "tools": [{"type":"function","name":"lookup","parameters":{"type":"object"}}]
                    });
                    if let Some(limit) = limit {
                        request["max_output_tokens"] = json!(limit);
                    }
                    let (bytes, stream) = responses_request(&request.to_string().into()).unwrap();
                    let body: V = serde_json::from_slice(&bytes).unwrap();
                    assert!(stream);
                    assert_eq!(body["stream"], true);
                    assert_eq!(body["model"], model);
                    assert_eq!(body["max_tokens"], limit.unwrap_or(4096));
                    assert_eq!(body["thinking"], json!({"type":"adaptive"}));
                    assert_eq!(body["output_config"], json!({"effort":effort}));
                    assert_eq!(body["tools"][0]["name"], "lookup");
                }
            }
        }
    }

    #[test]
    fn opus_55_chat_preserves_effort_and_completion_limit() {
        let mut request = json!({
            "model":"claude-opus-5-5", "max_completion_tokens":512,
            "messages":[{"role":"user","content":"synthetic"}]
        });
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            request["reasoning_effort"] = json!(effort);
            let (bytes, _, _) = chat_request_from_value(&request).unwrap();
            let body: V = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["max_tokens"], 512);
            assert_eq!(body["thinking"], json!({"type":"adaptive"}));
            assert_eq!(body["output_config"], json!({"effort":effort}));
        }
        request["reasoning_effort"] = json!("ultra");
        let (reason, detail) = chat_request_from_value(&request).unwrap_err();
        assert_eq!(reason, UNSUPPORTED_EFFORT);
        assert!(detail.contains("ultra") && detail.contains("max"));
    }

    #[tokio::test]
    async fn opus_55_adaptive_stream_preserves_thinking_tool_and_usage() {
        let mut events = ResponsesEvents::default();
        let mut stream = String::new();
        for event in [
            json!({"type":"message_start","message":{"id":"msg_test","type":"message","role":"assistant","model":"claude-opus-5-5","content":[],"stop_reason":null,"usage":{"input_tokens":12,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"plan"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"synthetic"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"call_test","name":"lookup","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"id\":1}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":9}}),
            json!({"type":"message_stop"}),
        ] {
            stream.push_str(&events.push(format!("data: {event}").as_bytes()).unwrap());
        }
        let validated: Vec<_> = sse::validated(
            futures_util::stream::iter([Ok(Bytes::from(stream.clone()))]),
            sse::Mode::Responses,
            |reason| panic!("unexpected SSE validation error: {reason}"),
        )
        .collect()
        .await;
        assert!(validated.iter().all(Result::is_ok));
        let terminal: V = serde_json::from_str(
            stream
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .next_back()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(terminal["type"], "response.completed");
        let response = &terminal["response"];
        assert_eq!(response["model"], "claude-opus-5-5");
        assert_eq!(response["output"][0]["summary"][0]["text"], "plan");
        assert_eq!(response["output"][1]["call_id"], "call_test");
        assert_eq!(response["output"][1]["arguments"], "{\"id\":1}");
        assert_eq!(
            response["usage"],
            json!({"input_tokens":12,"output_tokens":9,"total_tokens":21})
        );
    }

    #[test]
    fn opus_55_responses_ultra_requires_explicit_user_choice() {
        let mut request = json!({
            "model":"claude-opus-5-5", "input":"synthetic",
            "reasoning":{"effort":"ultra"}, "max_output_tokens":32768
        });
        for model in ["claude-opus-5-5", "tripo-claude/claude-opus-5-5"] {
            request["model"] = json!(model);
            let (reason, detail) = responses_request(&request.to_string().into()).unwrap_err();
            assert_eq!(reason, UNSUPPORTED_EFFORT);
            assert!(detail.contains("ultra") && detail.contains("max"));
            let response = responses_reject(reason, detail);
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(response.headers()["x-should-retry"], "false");
        }
        // A model that takes budgets gets max as the largest budget that
        // fits the explicit limit; ultra still has no equivalent.
        request["model"] = json!("other");
        request["reasoning"]["effort"] = json!("max");
        let (bytes, _) = responses_request(&request.to_string().into()).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["max_tokens"], 32768);
        assert_eq!(
            body["thinking"],
            json!({"type":"enabled","budget_tokens":32767})
        );
        request["reasoning"]["effort"] = json!("ultra");
        let (reason, _) = responses_request(&request.to_string().into()).unwrap_err();
        assert_eq!(reason, UNSUPPORTED_EFFORT);
    }

    #[test]
    fn responses_request_maps_stateless_text_multi_tools_and_rejects_stateful() {
        let req = json!({
            "model": "claude-sonnet-4-5",
            "instructions": "Be concise.",
            "max_output_tokens": 512,
            "temperature": 0.2,
            "stream": true,
            "store": false,
            "background": false,
            "text": {"format": {"type": "text"}},
            "tool_choice": {"type": "function", "name": "get_weather"},
            "parallel_tool_calls": false,
            "tools": [
                {
                    "type": "function",
                    "name": "get_weather",
                    "description": "Weather lookup",
                    "strict": false,
                    "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}
                },
                {
                    "type": "function",
                    "name": "get_time"
                }
            ],
            "input": [
                {"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "Use tools."}]},
                {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "NYC and SF?"}]},
                {"type": "message", "role": "assistant", "id": "msg_1", "status": "completed", "content": [{"type": "output_text", "text": "Checking", "annotations": []}]},
                {"type": "function_call", "id": "fc_1", "status": "completed", "call_id": "c1", "name": "get_weather", "arguments": "{\"city\":\"NYC\"}"},
                {"type": "function_call", "id": "fc_2", "status": "completed", "call_id": "c2", "name": "get_time", "arguments": "{}"},
                {"type": "function_call_output", "id": "fco_1", "call_id": "c1", "output": "sunny"},
                {"type": "function_call_output", "id": "fco_2", "call_id": "c2", "output": [{"type": "input_text", "text": "12:00"}]}
            ]
        });
        let (bytes, stream) = responses_request(&req.to_string().into()).unwrap();
        assert!(stream);
        let out: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(out["model"], "claude-sonnet-4-5");
        assert_eq!(out["max_tokens"], 512);
        assert_eq!(out["system"], "Be concise.\n\nUse tools.");
        assert_eq!(
            out["tool_choice"],
            json!({"type": "tool", "name": "get_weather", "disable_parallel_tool_use": true})
        );
        assert_eq!(out["tools"].as_array().unwrap().len(), 2);
        assert_eq!(out["tools"][0]["name"], "get_weather");
        assert_eq!(
            out["tools"][1]["input_schema"],
            json!({"type": "object", "properties": {}})
        );
        let msgs = out["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0]["role"], "user");
        // Assistant text + two parallel function_calls merged into one assistant message.
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["content"][0]["type"], "text");
        assert_eq!(msgs[1]["content"][1]["type"], "tool_use");
        assert_eq!(msgs[1]["content"][1]["id"], "c1");
        assert_eq!(msgs[1]["content"][2]["type"], "tool_use");
        assert_eq!(msgs[1]["content"][2]["id"], "c2");
        // Two parallel function_call_outputs merged into one user message.
        assert_eq!(msgs[2]["role"], "user");
        assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
        assert_eq!(msgs[2]["content"][0]["tool_use_id"], "c1");
        assert_eq!(msgs[2]["content"][1]["type"], "tool_result");
        assert_eq!(msgs[2]["content"][1]["tool_use_id"], "c2");
        assert_eq!(msgs[2]["content"][1]["content"], "12:00");

        // Plain string input with default max_tokens.
        let (simple_bytes, simple_stream) =
            responses_request(&json!({"model": "m", "input": "hello"}).to_string().into()).unwrap();
        assert!(!simple_stream);
        let simple: V = serde_json::from_slice(&simple_bytes).unwrap();
        assert_eq!(simple["max_tokens"], 4096);
        assert_eq!(simple["messages"][0]["content"][0]["text"], "hello");

        // Stateful requests must be rejected with unsupported_stateful_responses.
        for stateful in [
            json!({"model": "m", "input": "hi", "previous_response_id": "resp_prev"}),
            json!({"model": "m", "input": "hi", "conversation": "conv_1"}),
            json!({"model": "m", "input": "hi", "store": true}),
            json!({"model": "m", "input": "hi", "background": true}),
            json!({"model": "m", "input": [{"type": "item_reference", "id": "item_1"}]}),
        ] {
            let (code, _) = responses_request(&stateful.to_string().into()).unwrap_err();
            assert_eq!(code, "unsupported_stateful_responses", "{stateful}");
        }

        // Real Codex CLI 0.179+ fields: reasoning.effort -> Anthropic thinking,
        // include:["reasoning.encrypted_content"], text.verbosity, prompt_cache_key, client_metadata.
        let codex = json!({
            "model": "claude-sonnet-4-5",
            "input": "hi",
            "reasoning": {"effort": "medium"},
            "include": ["reasoning.encrypted_content"],
            "text": {"verbosity": "low"},
            "prompt_cache_key": "fixture",
            "client_metadata": {},
            "metadata": {"k": "v"}
        });
        let (codex_bytes, _) = responses_request(&codex.to_string().into()).unwrap();
        let codex_out: V = serde_json::from_slice(&codex_bytes).unwrap();
        assert_eq!(
            codex_out["thinking"],
            json!({"type": "enabled", "budget_tokens": 4096})
        );
        assert!(codex_out["max_tokens"].as_u64().unwrap() > 4096);
        assert!(codex_out.get("include").is_none());
        assert!(codex_out.get("prompt_cache_key").is_none());

        // Codex's small explicit budget cannot fit Anthropic's minimum
        // thinking budget, so reasoning is intentionally omitted. Once the
        // output budget is large enough, it is translated to thinking.
        let low_budget = json!({
            "model": "claude-sonnet-4-5",
            "input": "hi",
            "max_output_tokens": 16,
            "reasoning": {"effort": "low"},
            "include": ["reasoning.encrypted_content"]
        });
        let (low_bytes, _) = responses_request(&low_budget.to_string().into()).unwrap();
        let low_out: V = serde_json::from_slice(&low_bytes).unwrap();
        assert!(low_out.get("thinking").is_none());
        assert_eq!(low_out["max_tokens"], 16);

        let ample_budget = json!({
            "model": "claude-sonnet-4-5",
            "input": "hi",
            "max_output_tokens": 2048,
            "reasoning": {"effort": "low"},
            "include": ["reasoning.encrypted_content"]
        });
        let (ample_bytes, _) = responses_request(&ample_budget.to_string().into()).unwrap();
        let ample_out: V = serde_json::from_slice(&ample_bytes).unwrap();
        assert_eq!(
            ample_out["thinking"],
            json!({"type": "enabled", "budget_tokens": 1024})
        );

        // Unsupported / non-equivalent fields, tools, and items must still fail closed.
        for unsupported in [
            json!({"model": "m", "input": "hi", "include": ["file_search_call.results"]}),
            json!({"model": "m", "input": "hi", "text": {"format": {"type": "json_schema", "name": "x"}}}),
            json!({"model": "m", "input": "hi", "truncation": "auto"}),
            json!({"model": "m", "input": "hi", "tools": [{"type": "file_search"}]}),
            json!({"model": "m", "input": "hi", "tools": [{"type": "code_interpreter"}]}),
            json!({"model": "m", "input": [{"type": "message", "role": "user", "content": [{"type": "input_audio", "input_audio": {"data": "AA==", "format": "wav"}}]}]}),
            json!({"model": "m", "input": [{"type": "message", "role": "user", "content": [{"type": "input_file", "file_id": "file-123"}]}]}),
            json!({"model": "m", "input": [{"type": "message", "role": "user", "content": "hi"}, {"type": "message", "role": "developer", "content": "late"}]}),
            json!({"model": "m", "input": "hi", "max_output_tokens": 0}),
            json!({"model": "m", "input": ""}),
        ] {
            assert!(
                responses_request(&unsupported.to_string().into()).is_err(),
                "{unsupported}"
            );
        }
    }

    #[tokio::test]
    async fn responses_stream_maps_lifecycle_parallel_tools_incomplete_and_passes_sse_validator() {
        let mut e = ResponsesEvents::default();
        let mut all = String::new();
        for ev in [
            json!({"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude","content":[],"stop_reason":null,"usage":{"input_tokens":12,"output_tokens":1}}}),
            json!({"type":"ping"}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"weather","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"city\":"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"NYC\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t2","name":"time","input":{}}}),
            json!({"type":"content_block_stop","index":2}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":9}}),
            json!({"type":"message_stop"}),
        ] {
            all.push_str(&e.push(format!("data: {ev}").as_bytes()).unwrap());
        }
        assert!(e.done);

        // Emitted SSE must satisfy our own strict Responses SSE lifecycle validator.
        let validated: Vec<_> = sse::validated(
            futures_util::stream::iter([Ok(Bytes::from(all.clone()))]),
            sse::Mode::Responses,
            |reason| panic!("unexpected SSE validation error: {reason}"),
        )
        .collect()
        .await;
        assert!(validated.iter().all(Result::is_ok));

        let events: Vec<V> = all
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        for (i, ev) in events.iter().enumerate() {
            assert_eq!(ev["sequence_number"], i as u64);
        }
        assert_eq!(events.first().unwrap()["type"], "response.created");
        let last = events.last().unwrap();
        assert_eq!(last["type"], "response.completed");
        assert_eq!(last["response"]["status"], "completed");
        assert_eq!(last["response"]["output"].as_array().unwrap().len(), 3);
        assert_eq!(last["response"]["output"][0]["type"], "message");
        assert_eq!(last["response"]["output"][1]["call_id"], "t1");
        assert_eq!(
            last["response"]["output"][1]["arguments"],
            "{\"city\":\"NYC\"}"
        );
        assert_eq!(last["response"]["output"][2]["call_id"], "t2");
        assert_eq!(last["response"]["output"][2]["arguments"], "{}");
        assert_eq!(
            last["response"]["usage"],
            json!({"input_tokens": 12, "output_tokens": 9, "total_tokens": 21})
        );

        // max_tokens maps to response.incomplete.
        let mut inc = ResponsesEvents::default();
        let mut inc_all = String::new();
        for ev in [
            json!({"type":"message_start","message":{"id":"msg_2","type":"message","role":"assistant","model":"claude","content":[],"usage":{"input_tokens":4,"output_tokens":0}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"cut"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":"max_tokens","stop_sequence":null},"usage":{"output_tokens":2}}),
            json!({"type":"message_stop"}),
        ] {
            inc_all.push_str(&inc.push(format!("data: {ev}").as_bytes()).unwrap());
        }
        assert!(inc.done);
        let inc_last: V = serde_json::from_str(
            inc_all
                .lines()
                .filter_map(|l| l.strip_prefix("data: "))
                .next_back()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(inc_last["type"], "response.incomplete");
        assert_eq!(inc_last["response"]["status"], "incomplete");
        assert_eq!(
            inc_last["response"]["incomplete_details"]["reason"],
            "max_output_tokens"
        );
    }

    #[test]
    fn responses_answer_maps_stop_reasons_and_fails_closed() {
        let refusal = responses_answer(json!({
            "id": "msg_r",
            "type": "message",
            "role": "assistant",
            "model": "claude",
            "content": [{"type": "text", "text": "cannot"}],
            "stop_reason": "refusal",
            "usage": {"input_tokens": 3, "output_tokens": 2}
        }))
        .unwrap();
        assert_eq!(refusal["status"], "incomplete");
        assert_eq!(refusal["incomplete_details"]["reason"], "content_filter");
        assert_eq!(refusal["usage"]["total_tokens"], 5);

        for bad in [
            json!({"id":"m","type":"message","role":"assistant","model":"c","content":[],"stop_reason":"end_turn"}),
            json!({"id":"m","type":"message","role":"assistant","model":"c","content":[
                {"type":"tool_use","id":"dup","name":"a","input":{}},
                {"type":"tool_use","id":"dup","name":"b","input":{}}
            ],"stop_reason":"tool_use"}),
        ] {
            assert!(responses_answer(bad).is_none());
        }
    }

    #[test]
    fn bridges_images_pdfs_strict_schemas_web_search_and_bidirectional_reasoning() {
        // 1) Anthropic image (base64 + URL) & PDF document -> OpenAI Chat image_url + file
        let ant_media = json!({
            "model": "gpt-5.5",
            "max_tokens": 256,
            "tools": [{"type": "web_search_20250305", "name": "web_search", "user_location": {"type": "approximate", "city": "Tokyo", "country": "JP"}}],
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "Inspect these"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "iVBORw0KGgo="}},
                    {"type": "image", "source": {"type": "url", "url": "https://example.com/a.webp"}},
                    {"type": "document", "title": "spec", "source": {"type": "base64", "media_type": "application/pdf", "data": "JVBERi0xLjQ="}}
                ]
            }]
        });
        let (chat_bytes, _) = request(&ant_media.to_string().into()).unwrap();
        let chat_req: V = serde_json::from_slice(&chat_bytes).unwrap();
        assert_eq!(
            chat_req["web_search_options"]["user_location"]["approximate"]["city"],
            "Tokyo"
        );
        assert!(chat_req.get("tools").is_none());
        let parts = chat_req["messages"][0]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(
            parts[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo="
        );
        assert_eq!(parts[2]["image_url"]["url"], "https://example.com/a.webp");
        assert_eq!(parts[3]["type"], "file");
        assert_eq!(parts[3]["file"]["filename"], "spec.pdf");
        assert_eq!(
            parts[3]["file"]["file_data"],
            "data:application/pdf;base64,JVBERi0xLjQ="
        );

        // 2) Anthropic -> OpenAI Responses: image -> input_image, pdf -> input_file, web_search_20250305 -> web_search_preview
        let (m2r_bytes, _) = messages_to_responses_request(&ant_media.to_string().into()).unwrap();
        let m2r: V = serde_json::from_slice(&m2r_bytes).unwrap();
        assert_eq!(m2r["tools"][0]["type"], "web_search_preview");
        assert_eq!(m2r["input"][0]["content"][1]["type"], "input_image");
        assert_eq!(m2r["input"][0]["content"][3]["type"], "input_file");
        assert_eq!(m2r["input"][0]["content"][3]["filename"], "spec.pdf");

        // 3) OpenAI Chat image_url + file + strict=true + response_format json_schema + web_search_options -> Anthropic
        let oa_chat = json!({
            "model": "claude-opus-4-6",
            "response_format": {
                "type": "json_schema",
                "json_schema": {
                    "name": "answer_schema",
                    "strict": true,
                    "schema": {"type": "object", "properties": {"ok": {"type": "boolean"}}, "required": ["ok"]}
                }
            },
            "web_search_options": {"search_context_size": "medium"},
            "tools": [{
                "type": "function",
                "function": {"name": "lookup", "strict": true, "parameters": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"], "additionalProperties": false}}
            }],
            "messages": [{
                "role": "user",
                "content": [
                    {"type": "text", "text": "analyze"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,iVBORw0KGgo="}},
                    {"type": "image_url", "image_url": {"url": "https://example.com/pic.jpg"}},
                    {"type": "file", "file": {"filename": "report.pdf", "file_data": "data:application/pdf;base64,JVBERi0xLjQ="}}
                ]
            }]
        });
        let (ant_from_chat_bytes, _, _) = chat_request(&oa_chat.to_string().into()).unwrap();
        let ant_from_chat: V = serde_json::from_slice(&ant_from_chat_bytes).unwrap();
        let sys = ant_from_chat["system"].as_str().unwrap();
        assert!(sys.contains("Tool Schema Constraint"), "{sys}");
        assert!(sys.contains("answer_schema"), "{sys}");
        assert_eq!(ant_from_chat["tools"][0]["name"], "lookup");
        assert!(ant_from_chat["tools"][0].get("strict").is_none());
        assert_eq!(ant_from_chat["tools"][1]["type"], "web_search_20250305");
        let blocks = ant_from_chat["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["source"]["type"], "base64");
        assert_eq!(blocks[2]["source"]["type"], "url");
        assert_eq!(blocks[3]["type"], "document");
        assert_eq!(blocks[3]["source"]["media_type"], "application/pdf");

        // 4) OpenAI Responses input_image + input_file + strict=true + text.format json_schema + web_search_preview -> Anthropic
        let oa_resp = json!({
            "model": "claude-opus-4-6",
            "text": {
                "format": {
                    "type": "json_schema",
                    "name": "codex_plan",
                    "strict": true,
                    "schema": {"type": "object", "properties": {"steps": {"type": "array"}}, "required": ["steps"]}
                }
            },
            "tools": [
                {"type": "web_search_preview", "filters": {"allowed_domains": ["docs.rs"]}},
                {"type": "function", "name": "exec_command", "strict": true, "parameters": {"type": "object", "properties": {"cmd": {"type": "string"}}, "required": ["cmd"]}}
            ],
            "input": [{
                "type": "message",
                "role": "user",
                "content": [
                    {"type": "input_text", "text": "check"},
                    {"type": "input_image", "image_url": "data:image/webp;base64,UklGRg=="},
                    {"type": "input_file", "filename": "doc.pdf", "file_data": "data:application/pdf;base64,JVBERi0xLjQ="}
                ]
            }]
        });
        let (ant_from_resp_bytes, _) = responses_request(&oa_resp.to_string().into()).unwrap();
        let ant_from_resp: V = serde_json::from_slice(&ant_from_resp_bytes).unwrap();
        assert_eq!(ant_from_resp["tools"][0]["type"], "web_search_20250305");
        assert_eq!(
            ant_from_resp["tools"][0]["allowed_domains"],
            json!(["docs.rs"])
        );
        assert_eq!(ant_from_resp["tools"][1]["name"], "exec_command");
        assert!(
            ant_from_resp["system"]
                .as_str()
                .unwrap()
                .contains("codex_plan")
        );
        assert_eq!(ant_from_resp["messages"][0]["content"][1]["type"], "image");
        assert_eq!(
            ant_from_resp["messages"][0]["content"][2]["type"],
            "document"
        );

        // 5) Anthropic thinking + web_search -> Responses reasoning summary item + web_search_call (JSON)
        let resp_out = responses_answer(json!({
            "id": "msg_think",
            "type": "message",
            "role": "assistant",
            "model": "claude-opus-4-6",
            "content": [
                {"type": "thinking", "thinking": "step 1", "signature": "sig_abc"},
                {"type": "server_tool_use", "id": "srv_1", "name": "web_search", "input": {"query": "rust 1.88"}},
                {"type": "web_search_tool_result", "tool_use_id": "srv_1", "content": []},
                {"type": "text", "text": "done"}
            ],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 10, "output_tokens": 20}
        }))
        .unwrap();
        assert_eq!(resp_out["output"][0]["type"], "reasoning");
        assert_eq!(resp_out["output"][0]["summary"][0]["type"], "summary_text");
        assert_eq!(resp_out["output"][0]["summary"][0]["text"], "step 1");
        assert_eq!(resp_out["output"][0]["encrypted_content"], "sig_abc");
        assert_eq!(resp_out["output"][1]["type"], "web_search_call");
        assert_eq!(resp_out["output"][1]["action"]["query"], "rust 1.88");
        assert_eq!(resp_out["output"][2]["type"], "message");

        // 6) Reverse: OpenAI Responses reasoning summary item -> Anthropic thinking block (JSON)
        let ant_back = messages_from_responses_answer(resp_out).unwrap();
        assert_eq!(ant_back["content"][0]["type"], "thinking");
        assert_eq!(ant_back["content"][0]["thinking"], "step 1");
        assert_eq!(ant_back["content"][1]["type"], "text");
        assert_eq!(ant_back["content"][1]["text"], "done");

        // 7) Reverse: OpenAI Chat reasoning_content -> Anthropic thinking block (JSON & SSE)
        let chat_think_json = answer(json!({
            "id": "chat_r1",
            "model": "deepseek-r1",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "reasoning_content": "plan first", "content": "answer"},
                "finish_reason": "stop"
            }]
        }))
        .unwrap();
        assert_eq!(chat_think_json["content"][0]["type"], "thinking");
        assert_eq!(chat_think_json["content"][0]["thinking"], "plan first");
        assert_eq!(chat_think_json["content"][1]["type"], "text");
        assert_eq!(chat_think_json["content"][1]["text"], "answer");

        let mut evs = Events::default();
        let c1 = evs
            .push(br#"data: {"id":"c1","model":"r1","choices":[{"delta":{"reasoning_content":"think "}}]}"#)
            .unwrap();
        let c2 = evs
            .push(br#"data: {"id":"c1","model":"r1","choices":[{"delta":{"content":"hi"},"finish_reason":"stop"}]}"#)
            .unwrap();
        let c3 = evs.push(b"data: [DONE]").unwrap();
        assert!(c1.contains("\"type\":\"thinking_delta\""), "{c1}");
        assert!(
            c2.contains("\"index\":0")
                && c2.contains("\"index\":1")
                && c2.contains("\"type\":\"text_delta\""),
            "{c2}"
        );
        assert!(c3.contains("message_stop"), "{c3}");

        // 8) Audio blocks remain rejected on all bridges
        assert_eq!(
            request(&json!({"model":"m","max_tokens":16,"messages":[{"role":"user","content":[{"type":"audio","source":{"type":"base64","data":"AA=="}}]}]}).to_string().into()).unwrap_err().0,
            "unsupported_messages_content"
        );
        assert_eq!(
            messages_to_responses_request(&json!({"model":"m","max_tokens":16,"messages":[{"role":"user","content":[{"type":"audio","source":{"type":"base64","data":"AA=="}}]}]}).to_string().into()).unwrap_err().0,
            "unsupported_messages_content"
        );
    }

    #[tokio::test]
    async fn bidirectional_thinking_reasoning_sse_passes_validator() {
        // Anthropic thinking + text SSE -> OpenAI Responses reasoning summary SSE -> passes sse::Mode::Responses validator -> back to Anthropic thinking SSE!
        let mut r_ev = ResponsesEvents::default();
        let mut resp_sse = String::new();
        for ev in [
            json!({"type":"message_start","message":{"id":"msg_th","type":"message","role":"assistant","model":"claude","content":[],"usage":{"input_tokens":15,"output_tokens":1}}}),
            json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"deep "}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"thought"}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig1"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"final"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":11}}),
            json!({"type":"message_stop"}),
        ] {
            resp_sse.push_str(&r_ev.push(format!("data: {ev}").as_bytes()).unwrap());
        }
        assert!(r_ev.done);
        assert!(
            resp_sse.contains("response.reasoning_summary_part.added"),
            "{resp_sse}"
        );
        assert!(
            resp_sse.contains("response.reasoning_summary_text.delta"),
            "{resp_sse}"
        );
        assert!(
            resp_sse.contains("response.reasoning_summary_text.done"),
            "{resp_sse}"
        );
        assert!(resp_sse.contains("\"text\":\"deep thought\""), "{resp_sse}");

        // Validate against strict Responses SSE lifecycle validator!
        let validated: Vec<_> = sse::validated(
            futures_util::stream::iter([Ok(Bytes::from(resp_sse.clone()))]),
            sse::Mode::Responses,
            |reason| panic!("unexpected SSE validation error: {reason}"),
        )
        .collect()
        .await;
        assert!(validated.iter().all(Result::is_ok));

        // Now reverse-bridge those validated Responses SSE chunks back into Anthropic Messages SSE!
        let back_chunks: Vec<_> =
            messages_from_responses_stream(futures_util::stream::iter(validated))
                .collect()
                .await;
        assert!(back_chunks.iter().all(Result::is_ok));
        let ant_sse: String = back_chunks
            .into_iter()
            .flatten()
            .map(|c| String::from_utf8(c.bytes.to_vec()).unwrap())
            .collect();
        assert!(ant_sse.contains("\"type\":\"thinking\""), "{ant_sse}");
        assert!(ant_sse.contains("\"thinking\":\"deep \""), "{ant_sse}");
        assert!(ant_sse.contains("\"thinking\":\"thought\""), "{ant_sse}");
        assert!(ant_sse.contains("\"text\":\"final\""), "{ant_sse}");
        assert!(ant_sse.contains("event: message_stop"), "{ant_sse}");
    }

    #[tokio::test]
    async fn responses_stream_errors_truncation_and_bad_tool_json_never_complete() {
        let start = Bytes::from_static(
            br#"data: {"type":"message_start","message":{"id":"m1","type":"message","role":"assistant","model":"c","content":[],"usage":{"input_tokens":1,"output_tokens":0}}}"#,
        );
        let block = Bytes::from_static(
            br#"data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"f","input":{}}}"#,
        );
        let bad_json = Bytes::from_static(
            br#"data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{"}}"#,
        );
        let stop_block = Bytes::from_static(br#"data: {"type":"content_block_stop","index":0}"#);
        for suffix in [
            vec![],
            vec![Err(io::Error::other("disconnect"))],
            vec![Ok(Chunk::from(Bytes::from_static(
                br#"data: {"type":"error","error":{"type":"api_error","message":"private"}}"#,
            )))],
            vec![
                Ok(Chunk::from(block)),
                Ok(Chunk::from(bad_json)),
                Ok(Chunk::from(stop_block)),
            ],
        ] {
            let chunks = std::iter::once(Ok(Chunk::from(start.clone()))).chain(suffix);
            let result = responses_stream(futures_util::stream::iter(chunks))
                .collect::<Vec<_>>()
                .await;
            assert!(result.last().unwrap().is_err());
            let body: String = result
                .iter()
                .flatten()
                .map(|c| std::str::from_utf8(&c.bytes).unwrap())
                .collect();
            assert!(
                body.contains("upstream_stream_malformed")
                    && body.contains("Magpie-Rust: upstream event stream")
            );
            assert!(
                !body.contains("response.completed")
                    && !body.contains("response.incomplete")
                    && !body.contains("private")
            );
        }
    }

    // yetone/magpie#11939: some Responses providers (Fireworks) stream the same
    // reasoning twice, once as `reasoning_text` and once as `reasoning_summary_text`.
    // The Messages bridge must emit one thinking stream, not interleaved pairs.
    #[tokio::test]
    async fn responses_reasoning_text_and_summary_channels_do_not_duplicate_thinking() {
        let events = [
            json!({"type":"response.created","response":{"id":"resp_dup","model":"fw","status":"in_progress"}}),
            json!({"type":"response.output_item.added","output_index":0,"item":{"type":"reasoning","id":"rs_1","summary":[]}}),
            json!({"type":"response.reasoning_summary_part.added","output_index":0,"item_id":"rs_1","summary_index":0,"part":{"type":"summary_text","text":""}}),
            json!({"type":"response.reasoning_text.delta","output_index":0,"item_id":"rs_1","content_index":0,"delta":"go "}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":0,"item_id":"rs_1","summary_index":0,"delta":"go "}),
            json!({"type":"response.reasoning_text.delta","output_index":0,"item_id":"rs_1","content_index":0,"delta":"go "}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":0,"item_id":"rs_1","summary_index":0,"delta":"go "}),
            json!({"type":"response.reasoning_text.delta","output_index":0,"item_id":"rs_1","content_index":0,"delta":"now"}),
            json!({"type":"response.reasoning_summary_text.delta","output_index":0,"item_id":"rs_1","summary_index":0,"delta":"now"}),
            json!({"type":"response.reasoning_text.done","output_index":0,"item_id":"rs_1","content_index":0,"text":"go go now"}),
            json!({"type":"response.reasoning_summary_text.done","output_index":0,"item_id":"rs_1","summary_index":0,"text":"go go now"}),
            json!({"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","id":"rs_1",
                "summary":[{"type":"summary_text","text":"go go now"}],
                "content":[{"type":"reasoning_text","text":"go go now"}]}}),
            json!({"type":"response.output_item.added","output_index":1,"item":{"type":"message","id":"msg_1","role":"assistant","content":[]}}),
            json!({"type":"response.output_text.delta","output_index":1,"item_id":"msg_1","content_index":0,"delta":"48"}),
            json!({"type":"response.output_item.done","output_index":1,"item":{"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":"48"}]}}),
            json!({"type":"response.completed","response":{"id":"resp_dup","model":"fw","status":"completed",
                "usage":{"input_tokens":5,"output_tokens":7}}}),
        ];
        let sse: String = events
            .iter()
            .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
            .collect();
        let validated: Vec<_> = sse::validated(
            futures_util::stream::iter([Ok(Bytes::from(sse))]),
            sse::Mode::Responses,
            |reason| panic!("unexpected SSE validation error: {reason}"),
        )
        .collect()
        .await;
        assert!(validated.iter().all(Result::is_ok));
        let out: String = messages_from_responses_stream(futures_util::stream::iter(validated))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|c| String::from_utf8(c.unwrap().bytes.to_vec()).unwrap())
            .collect();
        let thinking: String = out
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter_map(|d| serde_json::from_str::<V>(d).ok())
            .filter(|v| v["delta"]["type"] == "thinking_delta")
            .map(|v| v["delta"]["thinking"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(thinking, "go go now", "{out}");
        assert!(out.contains("\"text\":\"48\""), "{out}");
        assert!(out.contains("event: message_stop"), "{out}");

        // Non-streaming: a reasoning item carrying both `summary` and `content`
        // becomes exactly one thinking block.
        let ant = messages_from_responses_answer(json!({
            "id": "resp_dup", "model": "fw", "status": "completed",
            "output": [
                {"type":"reasoning","id":"rs_1",
                 "summary":[{"type":"summary_text","text":"go go now"}],
                 "content":[{"type":"reasoning_text","text":"go go now"}]},
                {"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":"48"}]}
            ],
            "usage": {"input_tokens": 5, "output_tokens": 7}
        }))
        .unwrap();
        let blocks = ant["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 2, "{ant}");
        assert_eq!(blocks[0]["thinking"], "go go now");
        assert_eq!(blocks[1]["text"], "48");
    }

    fn responses_effort(model: &str, effort: &str, limit: Option<u64>) -> Result<V, BridgeReject> {
        let mut request =
            json!({"model": model, "input": "synthetic", "reasoning": {"effort": effort}});
        if let Some(limit) = limit {
            request["max_output_tokens"] = json!(limit);
        }
        let (bytes, _) = responses_request(&request.to_string().into())?;
        Ok(serde_json::from_slice(&bytes).unwrap())
    }

    fn chat_effort(model: &str, effort: &str, limit: Option<u64>) -> Result<V, BridgeReject> {
        let mut request = json!({"model": model, "messages": [{"role":"user","content":"synthetic"}], "reasoning_effort": effort});
        if let Some(limit) = limit {
            request["max_tokens"] = json!(limit);
        }
        let (bytes, _, _) = chat_request_from_value(&request)?;
        Ok(serde_json::from_slice(&bytes).unwrap())
    }

    #[test]
    fn adaptive_claude_keeps_all_five_efforts_across_spellings_and_entries() {
        for model in [
            "claude-opus-5-5",
            "lumina/claude-opus-5-5",
            "sub2/claude-sonnet-5-5",
            "claude-sonnet-5-5-20261001",
            "anthropic.claude-opus-4-7-v1:0",
            "opus-5.5",
            "claude-fable-5-2",
            "claude-haiku-5-5",
        ] {
            for effort in ["low", "medium", "high", "xhigh", "max"] {
                for limit in [None, Some(512), Some(64000)] {
                    for body in [
                        responses_effort(model, effort, limit).unwrap(),
                        chat_effort(model, effort, limit).unwrap(),
                    ] {
                        assert_eq!(body["model"], model);
                        assert_eq!(
                            body["thinking"],
                            json!({"type":"adaptive"}),
                            "{model} {effort}"
                        );
                        assert_eq!(body["output_config"], json!({"effort": effort}), "{model}");
                        // The caller's limit is never raised or lowered.
                        assert_eq!(body["max_tokens"], limit.unwrap_or(4096));
                    }
                }
            }
            // minimal is Anthropic's lowest level; none asks for nothing.
            let body = responses_effort(model, "minimal", None).unwrap();
            assert_eq!(body["output_config"], json!({"effort": "low"}));
            let body = chat_effort(model, "none", None).unwrap();
            assert!(body.get("thinking").is_none() && body.get("output_config").is_none());
        }
    }

    #[test]
    fn unsupported_efforts_name_the_reason_and_claude_46_has_no_xhigh() {
        for model in ["claude-sonnet-4-6", "vendor/claude-opus-4-6"] {
            for effort in ["low", "medium", "high", "max"] {
                let body = chat_effort(model, effort, None).unwrap();
                assert_eq!(body["output_config"], json!({"effort": effort}));
            }
            for body in [
                responses_effort(model, "xhigh", None),
                chat_effort(model, "xhigh", None),
            ] {
                let (reason, detail) = body.unwrap_err();
                assert_eq!(reason, UNSUPPORTED_EFFORT);
                assert!(
                    detail.contains("4.6") && detail.contains("xhigh"),
                    "{detail}"
                );
            }
        }
        for model in ["claude-opus-5-5", "claude-sonnet-4-5", "gpt-like"] {
            let (reason, detail) = responses_effort(model, "ultra", None).unwrap_err();
            assert_eq!(reason, UNSUPPORTED_EFFORT);
            assert!(
                detail.contains("ultra") && detail.contains("max"),
                "{detail}"
            );
            let (reason, _) = chat_effort(model, "bogus", None).unwrap_err();
            assert_eq!(reason, UNSUPPORTED_EFFORT);
        }
    }

    #[test]
    fn budget_models_keep_levels_distinct_and_within_explicit_limits() {
        let mut seen = Vec::new();
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            let body = responses_effort("claude-sonnet-4-5", effort, None).unwrap();
            let budget = body["thinking"]["budget_tokens"].as_u64().unwrap();
            assert!(body["max_tokens"].as_u64().unwrap() > budget);
            seen.push(budget);
        }
        assert_eq!(seen, [1024, 4096, 8192, 16384, 32768]);
        for limit in [1, 1024, 1025, 4096, 20000] {
            for effort in ["low", "high", "xhigh", "max"] {
                for body in [
                    responses_effort("claude-3-7-sonnet", effort, Some(limit)).unwrap(),
                    chat_effort("claude-3-7-sonnet", effort, Some(limit)).unwrap(),
                ] {
                    assert_eq!(body["max_tokens"], limit);
                    if let Some(budget) = body["thinking"]["budget_tokens"].as_u64() {
                        assert!(
                            budget >= 1024 && budget < limit,
                            "{limit} {effort} {budget}"
                        );
                    } else {
                        assert!(limit <= 1024, "{limit} {effort}");
                    }
                }
            }
        }
    }

    #[test]
    fn target_catalog_refuses_levels_of_models_the_table_does_not_know() {
        let caps: crate::model_caps::ModelCaps =
            serde_json::from_value(json!({"levels": ["low", "high"]})).unwrap();
        let request = json!({"model":"relay-model","input":"x","reasoning":{"effort":"medium"}});
        let (reason, _) =
            responses_request_with_sessions_and_caps(&request, None, Some(&caps)).unwrap_err();
        assert_eq!(reason, UNSUPPORTED_EFFORT);
        let request = json!({"model":"relay-model","messages":[{"role":"user","content":"x"}],"reasoning_effort":"high"});
        assert!(chat_request_from_value_with_caps(&request, Some(&caps)).is_ok());
        let silent: crate::model_caps::ModelCaps =
            serde_json::from_value(json!({"reasoning": false})).unwrap();
        for model in [
            "relay-model",
            "notclaude-4-7-sonnet",
            "magnum-opus-5-5",
            "claude-opus-5-5",
        ] {
            let chat_req = json!({"model":model,"messages":[{"role":"user","content":"x"}],"reasoning_effort":"xhigh"});
            let (reason, _) =
                chat_request_from_value_with_caps(&chat_req, Some(&silent)).unwrap_err();
            assert_eq!(reason, UNSUPPORTED_EFFORT, "chat {model}");
            let resp_req = json!({"model":model,"input":"x","reasoning":{"effort":"xhigh"}});
            let (reason, _) =
                responses_request_with_sessions_and_caps(&resp_req, None, Some(&silent))
                    .unwrap_err();
            assert_eq!(reason, UNSUPPORTED_EFFORT, "responses {model}");
        }
        // Explicit catalog levels narrow even a known adaptive Claude, while
        // Codex-only levels such as `ultra` are still refused on Anthropic.
        let codex_like: crate::model_caps::ModelCaps =
            serde_json::from_value(json!({"levels": ["low", "ultra"]})).unwrap();
        let low = json!({"model":"claude-opus-5-5","input":"x","reasoning":{"effort":"low"}});
        assert!(responses_request_with_sessions_and_caps(&low, None, Some(&codex_like)).is_ok());
        let xhigh = json!({"model":"claude-opus-5-5","input":"x","reasoning":{"effort":"xhigh"}});
        assert_eq!(
            responses_request_with_sessions_and_caps(&xhigh, None, Some(&codex_like))
                .unwrap_err()
                .0,
            UNSUPPORTED_EFFORT
        );
        let ultra = json!({"model":"claude-opus-5-5","input":"x","reasoning":{"effort":"ultra"}});
        assert_eq!(
            responses_request_with_sessions_and_caps(&ultra, None, Some(&codex_like))
                .unwrap_err()
                .0,
            UNSUPPORTED_EFFORT
        );
        // A `minimal`-only catalog advertises no adaptive Anthropic levels, so
        // `minimal` and `low` are both refused consistently with `/v1/models`.
        let minimal_only: crate::model_caps::ModelCaps =
            serde_json::from_value(json!({"levels": ["minimal"]})).unwrap();
        for effort in ["minimal", "low", "high"] {
            let resp = json!({"model":"claude-opus-5-5","input":"x","reasoning":{"effort":effort}});
            assert_eq!(
                responses_request_with_sessions_and_caps(&resp, None, Some(&minimal_only))
                    .unwrap_err()
                    .0,
                UNSUPPORTED_EFFORT,
                "responses {effort}"
            );
            let chat = json!({"model":"claude-opus-5-5","messages":[{"role":"user","content":"x"}],"reasoning_effort":effort});
            assert_eq!(
                chat_request_from_value_with_caps(&chat, Some(&minimal_only))
                    .unwrap_err()
                    .0,
                UNSUPPORTED_EFFORT,
                "chat {effort}"
            );
        }
        // Malformed suffixes never fall back to adaptive major-only versions.
        for model in ["opus-5.5x", "claude-opus-5-5abc", "claude-opus-4-7abc"] {
            let body = responses_effort(model, "xhigh", Some(32768)).unwrap();
            assert_eq!(body["thinking"]["type"], "enabled", "{model}");
            assert_eq!(body["thinking"]["budget_tokens"], 16384, "{model}");
            assert!(body.get("output_config").is_none(), "{model}");
        }
    }

    /// Everything Anthropic caches before the last message: tools, system
    /// and every earlier message, as bytes, without the moving tail mark.
    fn cached_prefix(body: &V) -> (String, String, Vec<String>) {
        let messages = body["messages"].as_array().unwrap();
        let earlier = messages[..messages.len() - 1]
            .iter()
            .map(V::to_string)
            .collect();
        (
            body["tools"].to_string(),
            body["system"].to_string(),
            earlier,
        )
    }

    fn codex_turn(input: V) -> V {
        json!({
            "model": "claude-opus-5-5", "instructions": "You are Codex.", "stream": true,
            "reasoning": {"effort": "high", "summary": "auto"},
            "include": ["reasoning.encrypted_content"], "prompt_cache_key": "thread",
            "tools": [
                {"type":"function","name":"exec_command","parameters":{"type":"object","properties":{"cmd":{"type":"string"}}}},
                {"type":"function","name":"apply_patch","parameters":{"type":"object"}}
            ],
            "input": input,
        })
    }

    #[test]
    fn tool_result_continuations_keep_the_cached_prefix_byte_for_byte() {
        let user = json!({"type":"message","role":"user","content":[{"type":"input_text","text":"fix it"}]});
        let call = |id: &str| json!({"type":"function_call","call_id":id,"name":"exec_command","arguments":"{\"cmd\":\"ls\"}"});
        let output = |id: &str| json!({"type":"function_call_output","call_id":id,"output":"ok"});
        let reasoning = json!({"type":"reasoning","summary":[],"encrypted_content":"sealed"});
        let turns = [
            vec![user.clone()],
            vec![user.clone(), reasoning.clone(), call("c1"), output("c1")],
            vec![
                user.clone(),
                reasoning.clone(),
                call("c1"),
                output("c1"),
                reasoning,
                call("c2"),
                output("c2"),
            ],
        ];
        let bodies: Vec<V> = turns
            .iter()
            .map(|input| {
                let (bytes, _) =
                    responses_request(&codex_turn(V::Array(input.clone())).to_string().into())
                        .unwrap();
                serde_json::from_slice(&bytes).unwrap()
            })
            .collect();
        for body in &bodies {
            // One mark on the last tool, one on the conversation's last block.
            assert_eq!(body["tools"][0].get("cache_control"), None);
            assert_eq!(
                body["tools"][1]["cache_control"],
                json!({"type":"ephemeral"})
            );
            let last = body["messages"].as_array().unwrap().last().unwrap();
            assert_eq!(
                last["content"].as_array().unwrap().last().unwrap()["cache_control"],
                json!({"type":"ephemeral"})
            );
            assert_eq!(body.to_string().matches("cache_control").count(), 2);
            assert_eq!(body["system"], "You are Codex.");
        }
        // Each turn's request starts with the bytes of the one before, the
        // tail mark aside, so Anthropic reads the earlier turn from cache.
        for pair in bodies.windows(2) {
            let (tools_a, system_a, _) = cached_prefix(&pair[0]);
            let (tools_b, system_b, earlier_b) = cached_prefix(&pair[1]);
            assert_eq!(tools_a, tools_b);
            assert_eq!(system_a, system_b);
            let mut prior = pair[0]["messages"].as_array().unwrap().clone();
            prior.last_mut().unwrap()["content"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .for_each(|b| {
                    b.as_object_mut().unwrap().remove("cache_control");
                });
            let prior: Vec<String> = prior.iter().map(V::to_string).collect();
            assert_eq!(earlier_b[..prior.len()], prior[..]);
        }
    }

    #[test]
    fn chat_tool_turns_are_marked_and_billing_line_never_reaches_other_vendors() {
        let request = json!({
            "model":"claude-sonnet-5-5","max_tokens":100,
            "messages":[
                {"role":"system","content":"rules"},
                {"role":"user","content":"hi"},
                {"role":"assistant","content":null,"tool_calls":[{"id":"t","type":"function","function":{"name":"f","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"t","content":"done"}
            ],
            "tools":[{"type":"function","function":{"name":"f","parameters":{"type":"object"}}}]
        });
        let (bytes, _, _) = chat_request_from_value(&request).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["tools"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
        assert_eq!(
            body["messages"][2]["content"][0],
            json!({"type":"tool_result","tool_use_id":"t","content":"done","cache_control":{"type":"ephemeral"}})
        );
        assert_eq!(body["system"], "rules");

        // A Claude Code request bridged to Chat or Responses drops the
        // per-request billing line that would change the prompt's first bytes.
        for cch in ["abc12", "zz999"] {
            let messages = json!({
                "model":"deepseek-flash","max_tokens":64,
                "system":[
                    {"type":"text","text":format!("x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch={cch};")},
                    {"type":"text","text":"You are Claude Code.","cache_control":{"type":"ephemeral"}}
                ],
                "messages":[{"role":"user","content":"hi"}]
            });
            let (chat, _) = request_from_value(messages.clone()).unwrap();
            let chat: V = serde_json::from_slice(&chat).unwrap();
            assert_eq!(
                chat["messages"][0],
                json!({"role":"system","content":"You are Claude Code."})
            );
            let (resp, _) = messages_to_responses_request_from_value(&messages, None).unwrap();
            let resp: V = serde_json::from_slice(&resp).unwrap();
            assert_eq!(resp["instructions"], "You are Claude Code.");
        }
        let inline =
            json!("x-anthropic-billing-header: cc_version=2.1; cch=1;\nYou are Claude Code.");
        assert_eq!(
            system_without_billing_line(&inline).unwrap(),
            json!("You are Claude Code.")
        );
        assert!(
            system_without_billing_line(&json!("x-anthropic-billing-header is a word")).is_none()
        );
        assert!(system_without_billing_line(&json!([{"type":"text","text":"plain"}])).is_none());

        // Ordinary system examples, unknown fields, bare headers, and
        // non-leading billing headers must never be stripped in either path.
        for middle in [
            "x-anthropic-billing-header: example=keep;",
            "x-anthropic-billing-header:",
            "x-anthropic-billing-header: cc_version=2.1; cc_entrypoint=cli; cch=abc12;",
        ] {
            let messages = json!({
                "model":"deepseek-flash","max_tokens":64,
                "system":[
                    {"type":"text","text":"Translate the next literal exactly."},
                    {"type":"text","text":middle},
                    {"type":"text","text":"End of sample."}
                ],
                "messages":[{"role":"user","content":"hi"}]
            });
            let expected =
                format!("Translate the next literal exactly.\n\n{middle}\n\nEnd of sample.");
            let (chat, _) = request_from_value(messages.clone()).unwrap();
            let chat: V = serde_json::from_slice(&chat).unwrap();
            assert_eq!(
                chat["messages"][0],
                json!({"role":"system","content":expected}),
                "chat middle={middle}"
            );
            let (resp, _) = messages_to_responses_request_from_value(&messages, None).unwrap();
            let resp: V = serde_json::from_slice(&resp).unwrap();
            assert_eq!(resp["instructions"], expected, "responses middle={middle}");
        }
        // Leading lines with unknown or missing billing fields stay intact.
        for bogus in [
            "x-anthropic-billing-header: example=keep;",
            "x-anthropic-billing-header:",
            "x-anthropic-billing-header: ;",
            "x-anthropic-billing-header: cch=;",
            "x-anthropic-billing-header: cc_version=2.1; example=keep;",
            "x-anthropic-billing-header: cc_entrypoint=cli;",
        ] {
            assert!(
                system_without_billing_line(&json!([
                    {"type":"text","text":bogus},
                    {"type":"text","text":"Keep me."}
                ]))
                .is_none(),
                "leading bogus={bogus}"
            );
            assert!(
                system_without_billing_line(&json!(format!("{bogus}\nKeep me."))).is_none(),
                "string bogus={bogus}"
            );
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
            let messages = json!({
                "model":"deepseek-flash","max_tokens":64,
                "system":blocks,
                "messages":[{"role":"user","content":"hi"}]
            });
            let (chat, _) = request_from_value(messages.clone()).unwrap();
            let chat: V = serde_json::from_slice(&chat).unwrap();
            assert_eq!(
                chat["messages"][0],
                json!({"role":"system","content":expected}),
                "chat"
            );
            let (resp, _) = messages_to_responses_request_from_value(&messages, None).unwrap();
            let resp: V = serde_json::from_slice(&resp).unwrap();
            assert_eq!(resp["instructions"], expected, "responses");
        }
    }

    #[test]
    fn prompt_cache_skips_whitespace_only_text_blocks() {
        // Chat -> Messages: whitespace-only string or text block gets no cache_control.
        let chat_ws_str = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[{"role":"user","content":"   \n\t"}]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_ws_str).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 0);

        let chat_ws_arr = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[{"role":"user","content":[{"type":"text","text":"   \n\t"}]}]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_ws_arr).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 0);

        // Trailing whitespace-only text block is skipped; earlier non-empty text block is marked.
        let chat_mixed = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[{"role":"user","content":[
                {"type":"text","text":"hello"},
                {"type":"text","text":"   \n\t"}
            ]}]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_mixed).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks[0]["cache_control"], json!({"type":"ephemeral"}));
        assert!(blocks[1].get("cache_control").is_none());

        // Cross-message fallback (Chat): trailing whitespace assistant falls back to user / tool_result.
        let chat_fallback_user = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[
                {"role":"user","content":"hi"},
                {"role":"assistant","content":"   \n\t"}
            ]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_fallback_user).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 1);
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
        assert!(
            body["messages"][1]["content"][0]
                .get("cache_control")
                .is_none()
        );

        let chat_fallback_tool = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[
                {"role":"user","content":"hi"},
                {"role":"assistant","content":null,"tool_calls":[{"id":"t","type":"function","function":{"name":"f","arguments":"{}"}}]},
                {"role":"tool","tool_call_id":"t","content":"done"},
                {"role":"assistant","content":"   \n\t"}
            ]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_fallback_tool).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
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

        let chat_all_ws = json!({
            "model":"claude-opus-5-5","max_tokens":64,
            "messages":[
                {"role":"user","content":"   \n\t"},
                {"role":"assistant","content":" \n "}
            ]
        });
        let (bytes, _, _) = chat_request_from_value(&chat_all_ws).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 0);

        // Responses -> Messages: whitespace-only input text gets no cache_control.
        let resp_ws_str = json!({
            "model":"claude-opus-5-5",
            "input":"   \n\t"
        });
        let (bytes, _) = responses_request(&resp_ws_str.to_string().into()).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 0);

        let resp_ws_arr = json!({
            "model":"claude-opus-5-5",
            "input":[{"type":"message","role":"user","content":[{"type":"input_text","text":"   \n\t"}]}]
        });
        let (bytes, _) = responses_request(&resp_ws_arr.to_string().into()).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 0);

        // Cross-message fallback (Responses): trailing whitespace assistant falls back to user / tool_result.
        let resp_fallback_user = json!({
            "model":"claude-opus-5-5",
            "input":[
                {"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"   \n\t"}]}
            ]
        });
        let (bytes, _) = responses_request(&resp_fallback_user.to_string().into()).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body.to_string().matches("cache_control").count(), 1);
        assert_eq!(
            body["messages"][0]["content"][0]["cache_control"],
            json!({"type":"ephemeral"})
        );
        assert!(
            body["messages"][1]["content"][0]
                .get("cache_control")
                .is_none()
        );

        let resp_fallback_tool = json!({
            "model":"claude-opus-5-5",
            "input":[
                {"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]},
                {"type":"function_call","call_id":"c1","name":"f","arguments":"{}"},
                {"type":"function_call_output","call_id":"c1","output":"done"},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"   \n\t"}]}
            ]
        });
        let (bytes, _) = responses_request(&resp_fallback_tool.to_string().into()).unwrap();
        let body: V = serde_json::from_slice(&bytes).unwrap();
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
}

#[test]
fn summary_never_echoes_provider_secrets() {
    let body = json!({"error":{"message":"access denied sk-xxx Bearer token123 secret@example.com","api_key":"sk-xxx"}});
    assert_eq!(safe_summary(body.to_string().as_bytes()), "access denied");
    assert!(safe_summary(b"sk-xxx").is_empty());
}

#[cfg(test)]
mod chat_stream_endings {
    use super::*;
    use futures_util::StreamExt;

    async fn run(frames: &[V], done: bool) -> (Vec<V>, bool) {
        let mut chunks: Vec<io::Result<Chunk>> = frames
            .iter()
            .map(|f| Ok(Chunk::from(Bytes::from(format!("data: {f}\n\n")))))
            .collect();
        if done {
            chunks.push(Ok(Chunk::from(Bytes::from_static(b"data: [DONE]\n\n"))));
        }
        let out = stream(futures_util::stream::iter(chunks))
            .collect::<Vec<_>>()
            .await;
        let failed = out.iter().any(Result::is_err);
        let events = out
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .flat_map(|c| {
                String::from_utf8_lossy(&c.bytes)
                    .lines()
                    .filter_map(|l| l.strip_prefix("data: ").map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .map(|d| serde_json::from_str::<V>(&d).unwrap())
            .collect();
        (events, failed)
    }

    fn frame(delta: V, finish: V) -> V {
        json!({"id":"c1","model":"m","choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    }

    #[tokio::test]
    async fn done_completes_the_message_once() {
        let frames = [
            frame(json!({"content":"hi"}), V::Null),
            frame(json!({}), json!("stop")),
            json!({"id":"c1","model":"m","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":1}}),
        ];
        {
            let (events, failed) = run(&frames, true).await;
            assert!(!failed);
            let delta = events
                .iter()
                .find(|e| e["type"] == "message_delta")
                .unwrap();
            assert_eq!(delta["delta"]["stop_reason"], "end_turn");
            assert_eq!(delta["usage"]["output_tokens"], 1);
            assert_eq!(events.last().unwrap()["type"], "message_stop");
            assert_eq!(
                events
                    .iter()
                    .filter(|e| e["type"] == "message_stop")
                    .count(),
                1
            );
        }
    }

    #[tokio::test]
    async fn an_unfinished_chat_stream_is_still_an_error() {
        let (events, failed) = run(&[frame(json!({"content":"hi"}), V::Null)], false).await;
        assert!(failed);
        assert!(events.iter().all(|e| e["type"] != "message_stop"));
        assert_eq!(events.last().unwrap()["type"], "error");
    }

    #[tokio::test]
    async fn content_filter_is_a_refusal_not_a_broken_stream() {
        let (events, failed) = run(
            &[
                frame(json!({"content":"partial"}), V::Null),
                frame(json!({}), json!("content_filter")),
            ],
            true,
        )
        .await;
        assert!(!failed);
        let delta = events
            .iter()
            .find(|e| e["type"] == "message_delta")
            .unwrap();
        assert_eq!(delta["delta"]["stop_reason"], "refusal");
        let (events, failed) = run(
            &[frame(json!({"role":"assistant"}), json!("content_filter"))],
            true,
        )
        .await;
        assert!(!failed);
        assert_eq!(events.last().unwrap()["type"], "message_stop");
        let whole = answer(json!({"id":"c1","model":"m","choices":[{"index":0,"message":{"role":"assistant","content":null},"finish_reason":"content_filter"}]})).unwrap();
        assert_eq!(whole["stop_reason"], "refusal");
        assert_eq!(whole["content"], json!([]));
        // A plain stop still needs content.
        assert!(answer(json!({"id":"c1","model":"m","choices":[{"index":0,"message":{"role":"assistant","content":null},"finish_reason":"stop"}]})).is_none());
    }
}
