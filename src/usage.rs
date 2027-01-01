use std::{
    sync::Arc,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use axum::{body::Bytes, http::StatusCode};
use serde_json::{Value, json};

use crate::{
    ledger::{RecordContext, UsageLedger},
    sessions::{PendingTurn, SessionStore},
    status::{InFlightGuard, Recent, TraceCompletion},
    task::{Ledger, Ticket},
};

const MAX_JSON_SAMPLE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default, serde::Deserialize)]
pub(crate) struct RawUsageDetails {
    #[serde(default)]
    pub cached_tokens: Option<u64>,
    #[serde(skip)]
    pub ephemeral_5m_input_tokens: Option<u64>,
    #[serde(skip)]
    pub ephemeral_1h_input_tokens: Option<u64>,
}

#[derive(Default, serde::Deserialize)]
pub(crate) struct RawUsage {
    #[serde(default)]
    pub input_tokens: Option<u64>,
    #[serde(default)]
    pub prompt_tokens: Option<u64>,
    #[serde(default)]
    pub output_tokens: Option<u64>,
    #[serde(default)]
    pub completion_tokens: Option<u64>,
    #[serde(default)]
    pub total_tokens: Option<u64>,
    #[serde(default)]
    pub cache_creation_input_tokens: Option<u64>,
    #[serde(default, deserialize_with = "crate::sse::deserialize_cache_creation")]
    pub cache_creation: Option<RawUsageDetails>,
    #[serde(default)]
    pub cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    pub prompt_tokens_details: Option<RawUsageDetails>,
    #[serde(default)]
    pub input_tokens_details: Option<RawUsageDetails>,
}

impl RawUsage {
    pub(crate) fn into_tokens(self) -> Tokens {
        let base_input = self.input_tokens.or(self.prompt_tokens);
        let details = self.cache_creation.unwrap_or_default();
        let cache_write_5m = details.ephemeral_5m_input_tokens;
        let cache_write_1h = details.ephemeral_1h_input_tokens;
        let cache_write = write_total(
            self.cache_creation_input_tokens,
            cache_write_5m,
            cache_write_1h,
        );
        let anthropic_cache_read = self.cache_read_input_tokens;
        let openai_cached = self
            .prompt_tokens_details
            .and_then(|d| d.cached_tokens)
            .or_else(|| self.input_tokens_details.and_then(|d| d.cached_tokens));
        let cache_read = anthropic_cache_read.or(openai_cached);

        let input = normalized_input(base_input, cache_write, anthropic_cache_read);
        let output = self.output_tokens.or(self.completion_tokens);
        let total = self.total_tokens;
        let (input, output) = match (input, output, total) {
            (Some(i), None, Some(t)) => (Some(i), Some(t.saturating_sub(i))),
            (None, Some(o), Some(t)) => (Some(t.saturating_sub(o)), Some(o)),
            (i, o, _) => (i, o),
        };
        Tokens {
            input,
            output,
            total,
            cache_read,
            cache_write,
            cache_write_5m,
            cache_write_1h,
            base_input,
            anthropic_cache_read,
            unknown_reason: None,
            header_input: None,
            reported_write: self.cache_creation_input_tokens,
        }
    }
}

#[derive(Default, serde::Deserialize)]
pub(crate) struct RawGeminiUsage {
    #[serde(default, rename = "promptTokenCount")]
    pub prompt_token_count: Option<u64>,
    #[serde(default, rename = "candidatesTokenCount")]
    pub candidates_token_count: Option<u64>,
    #[serde(default, rename = "totalTokenCount")]
    pub total_token_count: Option<u64>,
    #[serde(default, rename = "cachedContentTokenCount")]
    pub cached_content_token_count: Option<u64>,
}

impl RawGeminiUsage {
    pub(crate) fn into_tokens(self) -> Tokens {
        Tokens {
            input: self.prompt_token_count,
            output: self.candidates_token_count,
            total: self.total_token_count,
            cache_read: self.cached_content_token_count,
            ..Default::default()
        }
    }
}

#[derive(Clone, Copy, Default)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub struct Tokens {
    pub(crate) unknown_reason: Option<&'static str>,
    input: Option<u64>,
    output: Option<u64>,
    total: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    // Preserve independent cumulative counters across partial message_delta updates.
    base_input: Option<u64>,
    anthropic_cache_read: Option<u64>,
    header_input: Option<u64>,
    reported_write: Option<u64>,
    cache_write_5m: Option<u64>,
    cache_write_1h: Option<u64>,
}

// Only Anthropic reports reads outside the base. OpenAI cached_tokens are
// already included in prompt_tokens / input_tokens.
fn normalized_input(
    base: Option<u64>,
    writes: Option<u64>,
    anthropic_reads: Option<u64>,
) -> Option<u64> {
    base.or(writes).or(anthropic_reads).map(|_| {
        base.unwrap_or(0)
            .saturating_add(writes.unwrap_or(0))
            .saturating_add(anthropic_reads.unwrap_or(0))
    })
}

fn write_total(reported: Option<u64>, short: Option<u64>, hour: Option<u64>) -> Option<u64> {
    let split = short
        .or(hour)
        .map(|_| short.unwrap_or(0).saturating_add(hour.unwrap_or(0)));
    reported.max(split)
}

impl Tokens {
    pub(crate) fn merged(mut self, newer: Self) -> Self {
        self.update(newer);
        self
    }

    pub(crate) fn incomplete(self) -> Self {
        self.incomplete_because("unreadable_error_body")
    }

    pub(crate) fn incomplete_because(mut self, reason: &'static str) -> Self {
        self.unknown_reason = Some(reason);
        self
    }

    pub(crate) fn usage_complete(self) -> bool {
        self.unknown_reason.is_none()
            && ((self.input.is_some() && self.output.is_some())
                || (self.total == Some(0)
                    && self.input.unwrap_or(0) == 0
                    && self.output.unwrap_or(0) == 0))
    }

    /// Discard an unterminated last event. A frame may span transport chunks
    /// or use several data lines. Counters are cumulative, never additive.
    /// Transport EOF alone does not establish a final stream counter.
    pub(crate) fn observe_failed_sse(&mut self, path: &str, bytes: &[u8]) -> bool {
        #[derive(serde::Deserialize)]
        struct Event<'a> {
            #[serde(rename = "type")]
            kind: &'a str,
        }
        let mut terminal = false;
        let Ok(text) =
            std::str::from_utf8(bytes).or_else(|e| std::str::from_utf8(&bytes[..e.valid_up_to()]))
        else {
            return false;
        };
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut data = String::new();
        for line in normalized.split_terminator('\n') {
            if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.trim_start_matches(' '));
                data.push('\n');
            } else if line.is_empty() && !data.is_empty() {
                terminal = data.trim() == "[DONE]"
                    || serde_json::from_str::<Event>(&data).is_ok_and(|event| {
                        matches!(
                            event.kind,
                            "message_stop"
                                | "response.completed"
                                | "response.failed"
                                | "response.incomplete"
                                | "error"
                        )
                    });
                if let Some(tokens) = Self::from_failed_json(path, data.as_bytes()) {
                    self.update(tokens);
                }
                data.clear();
            }
        }
        terminal && data.is_empty()
    }

    // Only accept counters belonging to the outbound API. In particular,
    // total_tokens alone cannot establish the input/output price split.
    pub(crate) fn from_failed_json(path: &str, body: &[u8]) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct Envelope {
            usage: Option<RawUsage>,
        }
        #[derive(serde::Deserialize)]
        struct ErrorBody<'a> {
            usage: Option<RawUsage>,
            #[serde(borrow)]
            message: Option<&'a serde_json::value::RawValue>,
            #[serde(borrow)]
            response: Option<&'a serde_json::value::RawValue>,
        }
        let path = path.split('?').next()?;
        let error = serde_json::from_slice::<ErrorBody>(body).ok()?;
        let usage = error.usage.or_else(|| {
            let nested = match path {
                "/v1/messages" => error.message?,
                "/v1/responses" | "/responses" | "/v1/responses/compact" => error.response?,
                _ => return None,
            };
            serde_json::from_str::<Envelope>(nested.get()).ok()?.usage
        })?;
        let mut reported = match path {
            "/v1/messages" => RawUsage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_read_input_tokens: usage.cache_read_input_tokens,
                cache_creation_input_tokens: usage.cache_creation_input_tokens,
                cache_creation: usage.cache_creation,
                ..Default::default()
            },
            "/v1/chat/completions" => RawUsage {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                prompt_tokens_details: usage.prompt_tokens_details,
                ..Default::default()
            },
            "/v1/responses" | "/responses" | "/v1/responses/compact" => RawUsage {
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                input_tokens_details: usage.input_tokens_details,
                ..Default::default()
            },
            _ => return None,
        }
        .into_tokens();
        if !path.starts_with("/v1/messages") {
            reported.total = usage.total_tokens;
        }
        Some(reported)
    }

    pub fn from_json(body: &Value) -> Self {
        // OpenAI puts usage at the top level, the Responses API under
        // `response`, Anthropic's `message_start` event under `message`,
        // and Gemini under `usageMetadata`.
        let usage = [
            &body["usage"],
            &body["response"]["usage"],
            &body["message"]["usage"],
        ]
        .into_iter()
        .find(|usage| !usage.is_null())
        .unwrap_or(&Value::Null);

        if usage.is_null()
            && let Some(gm) = body.get("usageMetadata").filter(|v| v.is_object())
        {
            let input = gm["promptTokenCount"].as_u64();
            let output = gm["candidatesTokenCount"].as_u64();
            let total = gm["totalTokenCount"].as_u64();
            let cache_read = gm["cachedContentTokenCount"].as_u64();
            return Self {
                input,
                output,
                total,
                cache_read,
                ..Default::default()
            };
        }

        let creation = &usage["cache_creation"];
        RawUsage {
            input_tokens: usage["input_tokens"].as_u64(),
            prompt_tokens: usage["prompt_tokens"].as_u64(),
            output_tokens: usage["output_tokens"].as_u64(),
            completion_tokens: usage["completion_tokens"].as_u64(),
            total_tokens: usage["total_tokens"].as_u64(),
            cache_creation_input_tokens: usage["cache_creation_input_tokens"].as_u64(),
            cache_creation: Some(RawUsageDetails {
                ephemeral_5m_input_tokens: creation["ephemeral_5m_input_tokens"].as_u64(),
                ephemeral_1h_input_tokens: creation["ephemeral_1h_input_tokens"].as_u64(),
                ..Default::default()
            }),
            cache_read_input_tokens: usage["cache_read_input_tokens"].as_u64(),
            prompt_tokens_details: Some(RawUsageDetails {
                cached_tokens: usage["prompt_tokens_details"]["cached_tokens"]
                    .as_u64()
                    .or_else(|| usage["input_tokens_details"]["cached_tokens"].as_u64()),
                ..Default::default()
            }),
            ..Default::default()
        }
        .into_tokens()
    }

    pub(crate) fn update(&mut self, newer: Self) {
        if self.is_empty() {
            *self = newer;
            return;
        }
        // Anthropic reports uncached input separately. Merge the raw counters
        // before normalizing so a delta containing only a TTL keeps the base.
        self.base_input = newer.base_input.or(self.base_input);
        self.anthropic_cache_read = newer.anthropic_cache_read.or(self.anthropic_cache_read);
        self.header_input = newer.header_input.or(self.header_input);
        self.reported_write = newer.reported_write.or(self.reported_write);
        self.cache_write_5m = newer.cache_write_5m.or(self.cache_write_5m);
        self.cache_write_1h = newer.cache_write_1h.or(self.cache_write_1h);
        self.cache_read = newer.cache_read.or(self.cache_read);
        if self.cache_write_5m.is_some() || self.cache_write_1h.is_some() {
            self.cache_write = write_total(
                self.reported_write,
                self.cache_write_5m,
                self.cache_write_1h,
            );
            // A header is an inclusive total, not a base to add TTLs to.
            self.input = if self.base_input.is_none() && self.header_input.is_some() {
                self.header_input
            } else {
                normalized_input(self.base_input, self.cache_write, self.anthropic_cache_read)
            };
        } else {
            self.input = newer.input.or(self.input);
            self.cache_write = newer.cache_write.or(self.cache_write);
        }
        self.output = newer.output.or(self.output);
        self.total = newer.total.or(self.total);
    }

    pub fn add(&mut self, other: Self) {
        for (total, reported) in [
            (&mut self.input, other.input),
            (&mut self.output, other.output),
            (&mut self.total, other.total),
            (&mut self.cache_read, other.cache_read),
            (&mut self.cache_write, other.cache_write),
            (&mut self.cache_write_1h, other.cache_write_1h),
        ] {
            if let Some(reported) = reported {
                *total = Some(total.unwrap_or(0).saturating_add(reported));
            }
        }
    }

    pub fn json(self) -> Value {
        json!({"input": self.input, "output": self.output, "total": self.total})
    }

    pub(crate) fn from_counts(
        input: Option<u64>,
        output: Option<u64>,
        cache_read: Option<u64>,
        cache_write: Option<u64>,
    ) -> Self {
        Self {
            input,
            output,
            cache_read,
            cache_write,
            ..Default::default()
        }
    }

    pub fn from_headers(headers: &axum::http::HeaderMap) -> Self {
        let header_u64 = |names: &[&str]| {
            names.iter().find_map(|name| {
                headers
                    .get(*name)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
            })
        };
        let input = header_u64(&["x-usage-input-tokens", "x-ratelimit-tokens-input"]);
        Self {
            input,
            header_input: input,
            output: header_u64(&["x-usage-output-tokens", "x-ratelimit-tokens-output"]),
            total: header_u64(&["x-usage-total-tokens"]),
            cache_read: header_u64(&["x-usage-cache-read-tokens"]),
            cache_write: header_u64(&["x-usage-cache-write-tokens"]),
            ..Default::default()
        }
    }

    pub fn input(self) -> Option<u64> {
        self.input
    }

    pub fn output(self) -> Option<u64> {
        self.output
    }

    pub(crate) fn total(self) -> Option<u64> {
        self.total
    }

    pub fn cache_read(self) -> Option<u64> {
        self.cache_read
    }

    pub fn cache_write(self) -> Option<u64> {
        self.cache_write
    }

    pub(crate) fn cache_write_1h(self) -> u64 {
        self.cache_write_1h
            .unwrap_or(0)
            .min(self.cache_write.unwrap_or(0))
    }

    pub(crate) fn is_empty(self) -> bool {
        self.input.is_none()
            && self.output.is_none()
            && self.total.is_none()
            && self.cache_read.is_none()
            && self.cache_write.is_none()
    }
}

pub struct Chunk {
    pub bytes: Bytes,
    pub tokens: Tokens,
    pub completed_response: Option<Value>,
    pub parsed: Option<Value>,
}

impl From<Bytes> for Chunk {
    fn from(bytes: Bytes) -> Self {
        Self {
            bytes,
            tokens: Tokens::default(),
            completed_response: None,
            parsed: None,
        }
    }
}

pub struct Report {
    route: String,
    status: StatusCode,
    started: Instant,
    task: Option<(Arc<Ledger>, Ticket)>,
    usage_ledger: Option<(Arc<UsageLedger>, RecordContext)>,
    trace: Option<(Arc<Recent>, u64)>,
    in_flight: Option<InFlightGuard>,
    session_capture: Option<(Arc<SessionStore>, PendingTurn)>,
    completed_response: Option<Value>,
    expected_bytes: Option<u64>,
    output_bytes: u64,
    tokens: Tokens,
    json_sample: Option<crate::decompress::Buffer>,
    wrapped_error: bool,
    eof: bool,
    failed: bool,
}

// ---------- Zero-DOM content-delta scanner ----------
//
// `inspect_content_delta` runs for every streamed chunk. Building a
// `serde_json::Value` for each `data:` payload allocated a map, a key string,
// and a value string for every field only to read a few string lengths. This
// scanner reads the same fields straight from the payload and gives up
// (`Scan::Dom`) on any shape where it could disagree with
// `content_chars_from_value`, so callers fall back to the DOM path.

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

use crate::sse::{Key, StrictIgnored};

/// Result of scanning one JSON payload without building a DOM.
#[derive(Debug, PartialEq, Eq)]
enum Scan {
    /// Same meaning as `content_chars_from_value` on the parsed value.
    Chars(Option<usize>),
    /// Valid JSON whose shape the scanner does not reproduce exactly.
    Dom,
}

/// Any JSON value. Records the byte length of a string, consumes anything else
/// with the same strict validation as `serde_json::Value`.
struct StrLen(Option<usize>);

impl<'de> de::Deserialize<'de> for StrLen {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrLen;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_unit<E>(self) -> Result<StrLen, E> {
                Ok(StrLen(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<StrLen, E> {
                Ok(StrLen(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<StrLen, E> {
                Ok(StrLen(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<StrLen, E> {
                Ok(StrLen(None))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<StrLen, E> {
                if v.is_finite() {
                    Ok(StrLen(None))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, v: &str) -> Result<StrLen, E> {
                Ok(StrLen(Some(v.len())))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<StrLen, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(StrLen(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StrLen, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(StrLen(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Sums the string lengths of `fields` inside a JSON object. `None` means the
/// value was not an object. `dup` is set when a summed key repeats, because
/// `serde_json::Map` keeps only the last duplicate.
#[derive(Clone, Copy)]
struct FieldSum<'a> {
    fields: &'a [&'a str],
}

#[derive(Default)]
struct Summed {
    object: bool,
    chars: usize,
    dup: bool,
}

impl<'de> DeserializeSeed<'de> for FieldSum<'_> {
    type Value = Summed;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Summed, D::Error> {
        struct V<'a>(&'a [&'a str]);
        impl<'de> Visitor<'de> for V<'_> {
            type Value = Summed;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Summed, A::Error> {
                let mut out = Summed {
                    object: true,
                    ..Summed::default()
                };
                let mut seen = 0u32;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match self.0.iter().position(|f| *f == key.as_ref()) {
                        Some(i) => {
                            out.dup |= seen & (1 << i) != 0;
                            seen |= 1 << i;
                            let len = map.next_value::<StrLen>()?.0.unwrap_or(0);
                            out.chars = out.chars.saturating_add(len);
                        }
                        None => {
                            map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(out)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Summed, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(Summed::default())
            }
            fn visit_unit<E>(self) -> Result<Summed, E> {
                Ok(Summed::default())
            }
            fn visit_bool<E>(self, _: bool) -> Result<Summed, E> {
                Ok(Summed::default())
            }
            fn visit_i64<E>(self, _: i64) -> Result<Summed, E> {
                Ok(Summed::default())
            }
            fn visit_u64<E>(self, _: u64) -> Result<Summed, E> {
                Ok(Summed::default())
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Summed, E> {
                if v.is_finite() {
                    Ok(Summed::default())
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Summed, E> {
                Ok(Summed::default())
            }
        }
        deserializer.deserialize_any(V(self.fields))
    }
}

const FUNCTION_FIELDS: &[&str] = &["name", "arguments"];
const CHAT_DELTA_FIELDS: &[&str] = &["content", "reasoning_content", "reasoning", "refusal"];
const BLOCK_DELTA_FIELDS: &[&str] = &["text", "thinking", "partial_json"];

/// Object whose `function` member is summed over `name`/`arguments`.
struct ToolCall(usize, bool);

impl<'de> de::Deserialize<'de> for ToolCall {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Nested(s) = Nested::deserialize(deserializer, "function", FUNCTION_FIELDS)?;
        Ok(ToolCall(s.chars, s.dup))
    }
}

/// `{ <outer>: { fields... } }`, tolerating any other shape as zero.
struct Nested(Summed);

impl Nested {
    fn deserialize<'de, D: de::Deserializer<'de>>(
        deserializer: D,
        outer: &'static str,
        fields: &'static [&'static str],
    ) -> Result<Self, D::Error> {
        struct V {
            outer: &'static str,
            fields: &'static [&'static str],
        }
        impl<'de> Visitor<'de> for V {
            type Value = Nested;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Nested, A::Error> {
                let mut out = Summed::default();
                let mut seen = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    if key.as_ref() == self.outer {
                        let s = map.next_value_seed(FieldSum {
                            fields: self.fields,
                        })?;
                        out.dup |= seen || s.dup;
                        seen = true;
                        out.chars = if s.object { s.chars } else { 0 };
                    } else {
                        map.next_value::<StrictIgnored>()?;
                    }
                }
                Ok(Nested(out))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Nested, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(Nested(Summed::default()))
            }
            fn visit_unit<E>(self) -> Result<Nested, E> {
                Ok(Nested(Summed::default()))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Nested, E> {
                Ok(Nested(Summed::default()))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Nested, E> {
                Ok(Nested(Summed::default()))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Nested, E> {
                Ok(Nested(Summed::default()))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Nested, E> {
                if v.is_finite() {
                    Ok(Nested(Summed::default()))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Nested, E> {
                Ok(Nested(Summed::default()))
            }
        }
        deserializer.deserialize_any(V { outer, fields })
    }
}

/// Sums an array of elements; non-arrays count as zero.
struct SumArray<T>(usize, bool, std::marker::PhantomData<T>);

trait Summable {
    fn parts(&self) -> (usize, bool);
}

impl Summable for ToolCall {
    fn parts(&self) -> (usize, bool) {
        (self.0, self.1)
    }
}

impl<'de, T: de::Deserialize<'de> + Summable> de::Deserialize<'de> for SumArray<T> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: de::Deserialize<'de> + Summable> Visitor<'de> for V<T> {
            type Value = SumArray<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let (mut chars, mut dom) = (0usize, false);
                while let Some(item) = seq.next_element::<T>()? {
                    let (c, d) = item.parts();
                    chars = chars.saturating_add(c);
                    dom |= d;
                }
                Ok(SumArray(chars, dom, std::marker::PhantomData))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                if v.is_finite() {
                    Ok(SumArray(0, false, std::marker::PhantomData))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(SumArray(0, false, std::marker::PhantomData))
            }
        }
        deserializer.deserialize_any(V(std::marker::PhantomData))
    }
}

/// A Chat `delta` (streaming) or `message` (non-streaming) object. `chars`
/// covers the text fields and `tool_calls`; `function_call` is kept apart in
/// `fc` because only the `delta` shape counts it.
struct ChatDelta {
    object: bool,
    chars: usize,
    fc: usize,
    dom: bool,
}

impl<'de> de::Deserialize<'de> for ChatDelta {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ChatDelta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<ChatDelta, A::Error> {
                let mut out = ChatDelta {
                    object: true,
                    chars: 0,
                    fc: 0,
                    dom: false,
                };
                let mut seen = 0u32;
                let mut mark = |bit: u32, dom: &mut bool| {
                    *dom |= seen & bit != 0;
                    seen |= bit;
                };
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    let key = key.as_ref();
                    if let Some(i) = CHAT_DELTA_FIELDS.iter().position(|f| *f == key) {
                        mark(1 << i, &mut out.dom);
                        let len = map.next_value::<StrLen>()?.0.unwrap_or(0);
                        out.chars = out.chars.saturating_add(len);
                    } else if key == "tool_calls" {
                        mark(1 << 8, &mut out.dom);
                        let s = map.next_value::<SumArray<ToolCall>>()?;
                        out.chars = out.chars.saturating_add(s.0);
                        out.dom |= s.1;
                    } else if key == "function_call" {
                        mark(1 << 9, &mut out.dom);
                        let s = map.next_value_seed(FieldSum {
                            fields: FUNCTION_FIELDS,
                        })?;
                        out.fc = s.chars;
                        out.dom |= s.dup;
                    } else {
                        map.next_value::<StrictIgnored>()?;
                    }
                }
                Ok(out)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<ChatDelta, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(ChatDelta::none())
            }
            fn visit_unit<E>(self) -> Result<ChatDelta, E> {
                Ok(ChatDelta::none())
            }
            fn visit_bool<E>(self, _: bool) -> Result<ChatDelta, E> {
                Ok(ChatDelta::none())
            }
            fn visit_i64<E>(self, _: i64) -> Result<ChatDelta, E> {
                Ok(ChatDelta::none())
            }
            fn visit_u64<E>(self, _: u64) -> Result<ChatDelta, E> {
                Ok(ChatDelta::none())
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<ChatDelta, E> {
                if v.is_finite() {
                    Ok(ChatDelta::none())
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<ChatDelta, E> {
                Ok(ChatDelta::none())
            }
        }
        deserializer.deserialize_any(V)
    }
}

impl ChatDelta {
    fn none() -> Self {
        Self {
            object: false,
            chars: 0,
            fc: 0,
            dom: false,
        }
    }
}

/// One `choices[]` element. An object `delta` wins over `message`, as in
/// `content_chars_from_value`; a repeated member defers to the DOM path.
struct Choice(usize, bool);

impl<'de> de::Deserialize<'de> for Choice {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Choice;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Choice, A::Error> {
                let (mut delta, mut message) = (None::<ChatDelta>, None::<ChatDelta>);
                let mut dup = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    let slot = match key.as_ref() {
                        "delta" => &mut delta,
                        "message" => &mut message,
                        _ => {
                            map.next_value::<StrictIgnored>()?;
                            continue;
                        }
                    };
                    dup |= slot.is_some();
                    *slot = Some(map.next_value::<ChatDelta>()?);
                }
                if dup {
                    return Ok(Choice(0, true));
                }
                Ok(match (delta, message) {
                    (Some(d), _) if d.object => Choice(d.chars.saturating_add(d.fc), d.dom),
                    (_, Some(m)) if m.object => Choice(m.chars, m.dom),
                    _ => Choice(0, false),
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Choice, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(Choice(0, false))
            }
            fn visit_unit<E>(self) -> Result<Choice, E> {
                Ok(Choice(0, false))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Choice, E> {
                Ok(Choice(0, false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Choice, E> {
                Ok(Choice(0, false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Choice, E> {
                Ok(Choice(0, false))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Choice, E> {
                if v.is_finite() {
                    Ok(Choice(0, false))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Choice, E> {
                Ok(Choice(0, false))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Top-level `choices`: `Some` only when it is an array.
struct Choices(Option<(usize, bool)>);

impl<'de> de::Deserialize<'de> for Choices {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Choices;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Choices, A::Error> {
                let (mut chars, mut dom) = (0usize, false);
                while let Some(c) = seq.next_element::<Choice>()? {
                    chars = chars.saturating_add(c.0);
                    dom |= c.1;
                }
                Ok(Choices(Some((chars, dom))))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Choices, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(Choices(None))
            }
            fn visit_unit<E>(self) -> Result<Choices, E> {
                Ok(Choices(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Choices, E> {
                Ok(Choices(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Choices, E> {
                Ok(Choices(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Choices, E> {
                Ok(Choices(None))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Choices, E> {
                if v.is_finite() {
                    Ok(Choices(None))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Choices, E> {
                Ok(Choices(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Top-level `delta`: a string (Responses) or an object (Anthropic blocks).
enum TopDelta {
    Str(usize),
    Obj(usize, bool),
    Other,
}

impl<'de> de::Deserialize<'de> for TopDelta {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = TopDelta;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<TopDelta, E> {
                Ok(TopDelta::Str(v.len()))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TopDelta, A::Error> {
                let mut chars = 0usize;
                let mut seen = 0u32;
                let mut dup = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match BLOCK_DELTA_FIELDS.iter().position(|f| *f == key.as_ref()) {
                        Some(i) => {
                            dup |= seen & (1 << i) != 0;
                            seen |= 1 << i;
                            let len = map.next_value::<StrLen>()?.0.unwrap_or(0);
                            chars = chars.saturating_add(len);
                        }
                        None => {
                            map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                Ok(TopDelta::Obj(chars, dup))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TopDelta, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(TopDelta::Other)
            }
            fn visit_unit<E>(self) -> Result<TopDelta, E> {
                Ok(TopDelta::Other)
            }
            fn visit_bool<E>(self, _: bool) -> Result<TopDelta, E> {
                Ok(TopDelta::Other)
            }
            fn visit_i64<E>(self, _: i64) -> Result<TopDelta, E> {
                Ok(TopDelta::Other)
            }
            fn visit_u64<E>(self, _: u64) -> Result<TopDelta, E> {
                Ok(TopDelta::Other)
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<TopDelta, E> {
                if v.is_finite() {
                    Ok(TopDelta::Other)
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// Top-level `type`, borrowed when unescaped.
struct TypeStr<'de>(Option<std::borrow::Cow<'de, str>>);

impl<'de> de::Deserialize<'de> for TypeStr<'de> {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = TypeStr<'de>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_borrowed_str<E>(self, v: &'de str) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(Some(std::borrow::Cow::Borrowed(v))))
            }
            fn visit_str<E>(self, v: &str) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(Some(std::borrow::Cow::Owned(v.to_owned()))))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<TypeStr<'de>, A::Error> {
                while map.next_entry::<StrictIgnored, StrictIgnored>()?.is_some() {}
                Ok(TypeStr(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<TypeStr<'de>, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(TypeStr(None))
            }
            fn visit_unit<E>(self) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<TypeStr<'de>, E> {
                Ok(TypeStr(None))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<TypeStr<'de>, E> {
                if v.is_finite() {
                    Ok(TypeStr(None))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
        }
        deserializer.deserialize_any(V)
    }
}

impl<'de> de::Deserialize<'de> for Scan {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Scan;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Scan, A::Error> {
                let mut choices: Option<(usize, bool)> = None;
                let mut kind: Option<std::borrow::Cow<'de, str>> = None;
                let mut delta = TopDelta::Other;
                let (mut seen_choices, mut seen_type, mut seen_delta) = (false, false, false);
                let mut dup = false;
                let mut other_shape = false;
                while let Some(key) = map.next_key::<Key<'de>>()? {
                    match key.as_ref() {
                        "choices" => {
                            dup |= seen_choices;
                            seen_choices = true;
                            choices = map.next_value::<Choices>()?.0;
                        }
                        "type" => {
                            dup |= seen_type;
                            seen_type = true;
                            kind = map.next_value::<TypeStr<'de>>()?.0;
                        }
                        "delta" => {
                            dup |= seen_delta;
                            seen_delta = true;
                            delta = map.next_value::<TopDelta>()?;
                        }
                        "object" | "candidates" => {
                            other_shape = true;
                            map.next_value::<StrictIgnored>()?;
                        }
                        _ => {
                            map.next_value::<StrictIgnored>()?;
                        }
                    }
                }
                if dup {
                    return Ok(Scan::Dom);
                }
                if let Some((chars, dom)) = choices {
                    return Ok(if dom {
                        Scan::Dom
                    } else {
                        Scan::Chars(Some(chars))
                    });
                }
                if let Some(ty) = kind.as_deref() {
                    match ty {
                        "content_block_delta" => {
                            return Ok(match delta {
                                TopDelta::Obj(_, true) => Scan::Dom,
                                TopDelta::Obj(chars, false) => Scan::Chars(Some(chars)),
                                _ => Scan::Chars(Some(0)),
                            });
                        }
                        "message_start"
                        | "content_block_start"
                        | "content_block_stop"
                        | "message_delta"
                        | "message_stop"
                        | "ping" => {
                            return Ok(Scan::Chars(Some(0)));
                        }
                        "response.output_text.delta"
                        | "response.reasoning_summary_text.delta"
                        | "response.reasoning_text.delta"
                        | "response.function_call_arguments.delta"
                        | "response.refusal.delta" => {
                            return Ok(Scan::Chars(Some(match delta {
                                TopDelta::Str(n) => n,
                                _ => 0,
                            })));
                        }
                        t if t.starts_with("response.") => return Ok(Scan::Chars(Some(0))),
                        "message" => return Ok(Scan::Dom),
                        _ => {}
                    }
                }
                Ok(if other_shape {
                    Scan::Dom
                } else {
                    Scan::Chars(None)
                })
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Scan, A::Error> {
                while seq.next_element::<StrictIgnored>()?.is_some() {}
                Ok(Scan::Chars(None))
            }
            fn visit_unit<E>(self) -> Result<Scan, E> {
                Ok(Scan::Chars(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Scan, E> {
                Ok(Scan::Chars(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Scan, E> {
                Ok(Scan::Chars(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Scan, E> {
                Ok(Scan::Chars(None))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Scan, E> {
                if v.is_finite() {
                    Ok(Scan::Chars(None))
                } else {
                    Err(E::custom("non-finite JSON number"))
                }
            }
            fn visit_str<E>(self, _: &str) -> Result<Scan, E> {
                Ok(Scan::Chars(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// `Err(())` when the payload is not valid JSON (the DOM parse would fail);
/// otherwise exactly `content_chars_from_value(&serde_json::from_str(payload)?)`.
fn payload_content_chars(payload: &str) -> Result<Option<usize>, ()> {
    match serde_json::from_str::<Scan>(payload) {
        Ok(Scan::Chars(chars)) => Ok(chars),
        Ok(Scan::Dom) => serde_json::from_str::<Value>(payload)
            .map(|v| content_chars_from_value(&v))
            .map_err(|_| ()),
        Err(_) => Err(()),
    }
}

/// Extracts real content delta character count from a parsed LLM response/SSE JSON object.
/// Returns `Some(chars)` when the JSON matches a known LLM protocol shape (`Some(0)` for
/// metadata-only frames such as OpenAI `delta: {"role":"assistant"}`, Anthropic
/// `message_start`/`content_block_start`/`ping`, or Responses lifecycle events),
/// or `None` for unrecognized JSON shapes.
fn content_chars_from_value(val: &Value) -> Option<usize> {
    let obj = val.as_object()?;

    // 1. OpenAI Chat Completions (streaming `choices[].delta` or non-streaming `choices[].message`)
    if let Some(choices) = obj.get("choices").and_then(Value::as_array) {
        let mut chars = 0usize;
        for choice in choices {
            if let Some(delta) = choice.get("delta").and_then(Value::as_object) {
                for key in ["content", "reasoning_content", "reasoning", "refusal"] {
                    if let Some(s) = delta.get(key).and_then(Value::as_str) {
                        chars = chars.saturating_add(s.len());
                    }
                }
                if let Some(tcs) = delta.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        if let Some(func) = tc.get("function").and_then(Value::as_object) {
                            for key in ["name", "arguments"] {
                                if let Some(s) = func.get(key).and_then(Value::as_str) {
                                    chars = chars.saturating_add(s.len());
                                }
                            }
                        }
                    }
                }
                if let Some(func) = delta.get("function_call").and_then(Value::as_object) {
                    for key in ["name", "arguments"] {
                        if let Some(s) = func.get(key).and_then(Value::as_str) {
                            chars = chars.saturating_add(s.len());
                        }
                    }
                }
            } else if let Some(msg) = choice.get("message").and_then(Value::as_object) {
                for key in ["content", "reasoning_content", "reasoning", "refusal"] {
                    if let Some(s) = msg.get(key).and_then(Value::as_str) {
                        chars = chars.saturating_add(s.len());
                    }
                }
                if let Some(tcs) = msg.get("tool_calls").and_then(Value::as_array) {
                    for tc in tcs {
                        if let Some(func) = tc.get("function").and_then(Value::as_object) {
                            for key in ["name", "arguments"] {
                                if let Some(s) = func.get(key).and_then(Value::as_str) {
                                    chars = chars.saturating_add(s.len());
                                }
                            }
                        }
                    }
                }
            }
        }
        return Some(chars);
    }

    // 2. Typed SSE events (Anthropic Messages & OpenAI Responses)
    if let Some(ty) = obj.get("type").and_then(Value::as_str) {
        match ty {
            "content_block_delta" => {
                let mut chars = 0usize;
                if let Some(delta) = obj.get("delta").and_then(Value::as_object) {
                    for key in ["text", "thinking", "partial_json"] {
                        if let Some(s) = delta.get(key).and_then(Value::as_str) {
                            chars = chars.saturating_add(s.len());
                        }
                    }
                }
                return Some(chars);
            }
            "message_start"
            | "content_block_start"
            | "content_block_stop"
            | "message_delta"
            | "message_stop"
            | "ping" => return Some(0),
            "response.output_text.delta"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_text.delta"
            | "response.function_call_arguments.delta"
            | "response.refusal.delta" => {
                let chars = obj.get("delta").and_then(Value::as_str).map_or(0, str::len);
                return Some(chars);
            }
            t if t.starts_with("response.") => return Some(0),
            "message" => {
                if let Some(content) = obj.get("content").and_then(Value::as_array) {
                    let mut chars = 0usize;
                    for block in content {
                        for key in ["text", "thinking"] {
                            if let Some(s) = block.get(key).and_then(Value::as_str) {
                                chars = chars.saturating_add(s.len());
                            }
                        }
                        if let Some(input) = block.get("input")
                            && !input.is_null()
                            && let Ok(s) = serde_json::to_string(input)
                        {
                            chars = chars.saturating_add(s.len());
                        }
                    }
                    return Some(chars);
                }
            }
            _ => {}
        }
    }

    // 3. Non-streaming OpenAI Responses object (`object: "response"`)
    if obj.get("object").and_then(Value::as_str) == Some("response") {
        let mut chars = 0usize;
        if let Some(output) = obj.get("output").and_then(Value::as_array) {
            for item in output {
                if let Some(content) = item.get("content").and_then(Value::as_array) {
                    for part in content {
                        if let Some(s) = part.get("text").and_then(Value::as_str) {
                            chars = chars.saturating_add(s.len());
                        }
                    }
                }
                if let Some(s) = item.get("arguments").and_then(Value::as_str) {
                    chars = chars.saturating_add(s.len());
                }
            }
        }
        return Some(chars);
    }

    // 4. Gemini (`candidates[].content.parts[]`)
    if let Some(candidates) = obj.get("candidates").and_then(Value::as_array) {
        let mut chars = 0usize;
        for cand in candidates {
            if let Some(parts) = cand
                .get("content")
                .and_then(|c| c.get("parts"))
                .and_then(Value::as_array)
            {
                for part in parts {
                    if let Some(s) = part.get("text").and_then(Value::as_str) {
                        chars = chars.saturating_add(s.len());
                    }
                    if let Some(fc) = part.get("functionCall")
                        && let Ok(s) = serde_json::to_string(fc)
                    {
                        chars = chars.saturating_add(s.len());
                    }
                }
            }
        }
        return Some(chars);
    }

    None
}

/// Inspects a response chunk and returns `(has_content_delta, estimated_tokens_delta)`.
/// Metadata-only SSE frames (e.g. `delta: {"role":"assistant"}`, `message_start`, `ping`,
/// `[DONE]`, SSE comments) return `(false, 0)` so TTFT and TPS are never falsely triggered.
pub(crate) fn inspect_content_delta(chunk: &Chunk) -> (bool, u64) {
    if chunk.bytes.is_empty() && chunk.parsed.is_none() {
        return (false, 0);
    }
    if let Some(parsed) = chunk.parsed.as_ref()
        && let Some(chars) = content_chars_from_value(parsed)
    {
        return if chars > 0 {
            (true, (chars as u64).div_ceil(4).max(1))
        } else {
            (false, 0)
        };
    }

    if let Ok(text) = std::str::from_utf8(&chunk.bytes) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return (false, 0);
        }
        // Check SSE framing (`data:`, `event:`, `:comment`, `id:`, `retry:`)
        let looks_like_sse = trimmed.lines().any(|line| {
            let l = line.trim_start();
            l.starts_with("data:")
                || l.starts_with("event:")
                || l.starts_with(':')
                || l.starts_with("id:")
                || l.starts_with("retry:")
        });
        if looks_like_sse {
            let mut total_chars = 0usize;
            let mut saw_unrecognized_data = false;
            for line in text.lines() {
                let Some(rest) = line.trim_start().strip_prefix("data:") else {
                    continue;
                };
                let payload = rest.trim();
                if payload.is_empty() || payload == "[DONE]" {
                    continue;
                }
                if let Ok(chars) = payload_content_chars(payload) {
                    if let Some(chars) = chars {
                        total_chars = total_chars.saturating_add(chars);
                    } else {
                        saw_unrecognized_data = true;
                        total_chars = total_chars.saturating_add(payload.len());
                    }
                }
            }
            if total_chars > 0 {
                return (true, (total_chars as u64).div_ceil(4).max(1));
            }
            if !saw_unrecognized_data {
                return (false, 0);
            }
        }
        // Direct non-streaming JSON body
        if trimmed.starts_with('{')
            && let Ok(Some(chars)) = payload_content_chars(trimmed)
        {
            return if chars > 0 {
                (true, (chars as u64).div_ceil(4).max(1))
            } else {
                (false, 0)
            };
        }
    }

    let len = chunk.bytes.len() as u64;
    if len == 0 {
        (false, 0)
    } else {
        (true, (len / 4).max(1))
    }
}

impl Report {
    pub fn new(
        route: &str,
        status: StatusCode,
        task: Option<(Arc<Ledger>, Ticket)>,
        expected_bytes: Option<u64>,
        inspect_json: bool,
    ) -> Self {
        Self {
            route: crate::public_path(route).to_owned(),
            status,
            started: Instant::now(),
            task,
            usage_ledger: None,
            trace: None,
            in_flight: None,
            session_capture: None,
            completed_response: None,
            expected_bytes,
            output_bytes: 0,
            tokens: Tokens::default(),
            json_sample: if inspect_json {
                crate::decompress::Buffer::new().ok()
            } else {
                None
            },
            wrapped_error: false,
            eof: false,
            failed: false,
        }
    }

    pub fn with_started(mut self, started: Instant) -> Self {
        self.started = started;
        self
    }

    pub fn with_usage_ledger(
        mut self,
        ledger: Arc<UsageLedger>,
        ctx: RecordContext,
        header_tokens: Tokens,
    ) -> Self {
        self.tokens.update(header_tokens);
        self.usage_ledger = Some((ledger, ctx));
        self
    }

    pub fn with_trace(mut self, recent: Arc<Recent>, seq: u64) -> Self {
        self.trace = Some((recent, seq));
        self
    }

    pub fn with_inflight_guard(mut self, guard: Option<InFlightGuard>) -> Self {
        self.in_flight = guard;
        self
    }

    pub fn with_session_capture(mut self, store: Arc<SessionStore>, turn: PendingTurn) -> Self {
        self.session_capture = Some((store, turn));
        self
    }

    // A complete upstream error is billable and is not a broken transport.
    pub(crate) fn mark_wrapped_error(&mut self) {
        self.wrapped_error = true;
    }

    pub fn observe(&mut self, chunk: &Chunk) {
        if self.status == StatusCode::OK
            && chunk
                .parsed
                .as_ref()
                .and_then(crate::routes::wrapped_error_status)
                .is_some()
        {
            self.mark_wrapped_error();
        }
        let chunk_bytes = chunk.bytes.len() as u64;
        self.output_bytes = self.output_bytes.saturating_add(chunk_bytes);
        self.tokens.update(chunk.tokens);
        if let Some(guard) = &self.in_flight
            && chunk_bytes > 0
        {
            let (has_content, est_delta) = inspect_content_delta(chunk);
            let elapsed_ms = self.started.elapsed().as_secs_f64() * 1000.0;
            guard.record_output(
                chunk_bytes,
                self.tokens.output(),
                est_delta,
                has_content,
                elapsed_ms,
            );
        }
        if let Some(resp) = &chunk.completed_response {
            self.completed_response = Some(resp.clone());
        }
        // Streaming error responses share the JSON budget. Skip optional
        // inspection if the sample would exceed either limit.
        let limit = if self.status.is_success() {
            MAX_JSON_SAMPLE_BYTES
        } else {
            crate::routes::MAX_ERROR_PEEK_BYTES
        };
        if let Some(sample) = &mut self.json_sample
            && sample.extend(&chunk.bytes, limit).is_err()
        {
            self.json_sample = None;
        }
    }

    pub fn eof(&mut self) {
        self.eof = true;
    }

    pub fn failed(&mut self) {
        self.failed = true;
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        let http_error = self.status.is_client_error() || self.status.is_server_error();
        let complete = !self.failed
            && match self.expected_bytes {
                Some(n) if http_error => n == self.output_bytes,
                _ => self.eof || self.expected_bytes == Some(self.output_bytes),
            };
        let complete_error = complete && http_error;
        let duration_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        let mut parsed_json: Option<Value> = None;
        if complete
            && let Some(sample) = self.json_sample.take()
            && let Ok(bytes) = sample.finish()
        {
            if complete_error {
                // Merge each counter once. The body takes precedence over headers.
                if let Some(tokens) = Tokens::from_failed_json(&self.route, &bytes) {
                    self.tokens.update(tokens);
                }
            } else if self.status.is_success()
                && let Ok(body) = serde_json::from_slice::<Value>(&bytes)
            {
                self.tokens.update(Tokens::from_json(&body));
                parsed_json = Some(body);
            }
        }

        if complete
            && self.status.is_success()
            && !self.wrapped_error
            && let Some((store, turn)) = &self.session_capture
        {
            if let Some(resp) = &self.completed_response {
                store.record_response(turn, resp);
            } else if let Some(body) = &parsed_json
                && body.get("object").and_then(Value::as_str) == Some("response")
            {
                store.record_response(turn, body);
            }
        }

        let recorded = self.usage_ledger.as_ref().map(|(usage_ledger, ctx)| {
            if complete && self.wrapped_error {
                usage_ledger.record_wrapped_error(ctx, self.output_bytes, self.tokens, duration_ms)
            } else if complete_error {
                usage_ledger.record_reported_completion(
                    ctx,
                    self.status.as_u16(),
                    true,
                    self.output_bytes,
                    self.tokens,
                    duration_ms,
                )
            } else {
                usage_ledger.record_token_completion(
                    ctx,
                    self.status.as_u16(),
                    !complete,
                    self.output_bytes,
                    if complete {
                        self.tokens
                    } else {
                        self.tokens.incomplete_because("truncated_stream")
                    },
                    Some(duration_ms),
                )
            }
        });

        if let Some((recent, seq)) = &self.trace {
            recent.complete_trace(
                *seq,
                TraceCompletion {
                    duration_ms,
                    input_tokens: recorded
                        .as_ref()
                        .map(|r| r.input_tokens)
                        .unwrap_or_else(|| self.tokens.input().unwrap_or(0)),
                    output_tokens: recorded
                        .as_ref()
                        .map(|r| r.output_tokens)
                        .unwrap_or_else(|| self.tokens.output().unwrap_or(0)),
                    cache_read_tokens: recorded
                        .as_ref()
                        .map(|r| r.cache_read_tokens)
                        .unwrap_or_else(|| self.tokens.cache_read().unwrap_or(0)),
                    cache_write_tokens: recorded
                        .as_ref()
                        .map(|r| r.cache_write_tokens)
                        .unwrap_or_else(|| self.tokens.cache_write().unwrap_or(0)),
                    priced: recorded.as_ref().is_none_or(|r| r.priced),
                    cost_usd: recorded.as_ref().map(|r| r.cost_usd).unwrap_or(0.0),
                    cache_saved_usd: recorded.as_ref().map(|r| r.cache_saved_usd).unwrap_or(0.0),
                    wrapped_error: self.wrapped_error,
                    incomplete_stream: !complete,
                },
            );
        }

        #[derive(serde::Serialize)]
        struct TokensLog {
            input: Option<u64>,
            output: Option<u64>,
            total: Option<u64>,
        }
        #[derive(serde::Serialize)]
        struct TaskUsageLog {
            number: usize,
            output_bytes: u64,
            model_tokens: TokensLog,
        }
        #[derive(serde::Serialize)]
        struct ResponseUsageLog<'a> {
            event: &'static str,
            time_unix_ms: u128,
            route: &'a str,
            status: u16,
            output_bytes: u64,
            model_tokens: TokensLog,
            complete: bool,
            task: Option<TaskUsageLog>,
        }

        let task = self.task.as_ref().map(|(ledger, ticket)| {
            let recorded_tokens = if complete {
                self.tokens
            } else {
                Tokens::default()
            };
            let (cost_usd, cache_saved_usd, unpriced) = if complete
                && (http_error || self.status.is_success())
                && let Some(rec) = recorded.as_ref()
            {
                let has_tok = rec.input_tokens > 0 || rec.output_tokens > 0;
                (rec.cost_usd, rec.cache_saved_usd, !rec.priced && has_tok)
            } else {
                (0.0, 0.0, false)
            };
            let (bytes, tokens) = ledger.record_usage(
                *ticket,
                self.output_bytes,
                recorded_tokens,
                cost_usd,
                cache_saved_usd,
                unpriced,
            );
            TaskUsageLog {
                number: ticket.number,
                output_bytes: bytes,
                model_tokens: TokensLog {
                    input: tokens.input,
                    output: tokens.output,
                    total: tokens.total,
                },
            }
        });
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        crate::paths::write_stderr_json(&ResponseUsageLog {
            event: "response_usage",
            time_unix_ms: time.as_millis(),
            route: &self.route,
            status: self.status.as_u16(),
            output_bytes: self.output_bytes,
            model_tokens: TokensLog {
                input: self.tokens.input,
                output: self.tokens.output,
                total: self.tokens.total,
            },
            complete,
            task,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::Tokens;
    use serde_json::json;

    fn assert_update_identity(tokens: Tokens) {
        let mut merged = Tokens::default();
        merged.update(tokens);
        assert_eq!(merged, tokens);
    }

    #[test]
    fn cache_update_distinguishes_inclusive_and_additive_reads() {
        let zero = json!({"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":0});
        for usage in [
            json!({"prompt_tokens":1_000_000,"prompt_tokens_details":{"cached_tokens":500_000}}),
            json!({"input_tokens":1_000_000,"input_tokens_details":{"cached_tokens":500_000}}),
        ] {
            let mut body = json!({"usage":usage});
            let mut split = Tokens::from_json(&body);
            assert_update_identity(split);
            body["usage"]["cache_creation"] = zero.clone();
            let mixed = Tokens::from_json(&body);
            assert_update_identity(mixed);
            split.update(Tokens::from_json(&json!({"usage":{"cache_creation":zero}})));
            assert_eq!(split, mixed);
            assert_eq!(split.input(), Some(1_000_000));
        }
        let mut claude =
            Tokens::from_json(&json!({"usage":{"input_tokens":10,"cache_read_input_tokens":7}}));
        assert_update_identity(claude);
        claude.update(Tokens::from_json(
            &json!({"usage":{"cache_creation":{"ephemeral_1h_input_tokens":30}}}),
        ));
        assert_eq!(claude.input(), Some(47));
        assert_update_identity(claude);
    }

    #[test]
    fn cache_update_preserves_header_input_until_body_reports_base() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("x-usage-input-tokens", "100".parse().unwrap());
        let mut tokens = Tokens::from_headers(&headers);
        assert_update_identity(tokens);
        for hour in [0, 30] {
            tokens.update(Tokens::from_json(
                &json!({"usage":{"cache_creation":{"ephemeral_1h_input_tokens":hour}}}),
            ));
            assert_eq!(tokens.input(), Some(100));
            assert_eq!(tokens.cache_write(), Some(hour));
            assert_update_identity(tokens);
        }
        tokens.update(Tokens::from_json(&json!({"usage":{"input_tokens":10}})));
        assert_eq!(tokens.input(), Some(40));
    }

    #[test]
    fn cache_creation_normalizes_once_and_saturates() {
        for total in [None, Some(2), Some(50), Some(80)] {
            let mut body = json!({"usage":{"input_tokens":10,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":30}}});
            if let Some(n) = total {
                body["usage"]["cache_creation_input_tokens"] = json!(n);
            }
            let writes = total.unwrap_or(0).max(50);
            for t in [
                Tokens::from_json(&body),
                Tokens::from_failed_json("/v1/messages", &serde_json::to_vec(&body).unwrap())
                    .unwrap(),
            ] {
                assert_eq!(
                    (t.input(), t.cache_write(), t.cache_write_1h()),
                    (Some(10 + writes), Some(writes), 30)
                );
            }
        }
        let t = Tokens::from_json(
            &json!({"usage":{"input_tokens":10,"cache_read_input_tokens":4,"cache_creation":{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":u64::MAX}}}),
        );
        assert_eq!(
            (t.input(), t.cache_write(), t.cache_write_1h()),
            (Some(u64::MAX), Some(u64::MAX), u64::MAX)
        );
        let bad = json!({"usage":{"input_tokens":10,"cache_creation":{"ephemeral_5m_input_tokens":-9,"ephemeral_1h_input_tokens":"12","nested":{"ephemeral_1h_input_tokens":23}},"input_tokens_details":{"ephemeral_1h_input_tokens":45}}});
        let failed =
            Tokens::from_failed_json("/v1/messages", &serde_json::to_vec(&bad).unwrap()).unwrap();
        assert_eq!((failed.input(), failed.cache_write()), (Some(10), None));
        let t = Tokens::from_json(&bad);
        assert_eq!(
            (t.input(), t.cache_write(), t.cache_write_1h()),
            (Some(10), None, 0)
        );
    }

    #[test]
    fn reads_usage_from_openai_responses_and_anthropic_shapes() {
        for (body, input, output) in [
            (
                json!({"usage": {"prompt_tokens": 3, "completion_tokens": 2}}),
                3,
                2,
            ),
            (
                json!({"response": {"usage": {"input_tokens": 4, "output_tokens": 1}}}),
                4,
                1,
            ),
            // Anthropic message_start: input tokens live under `message`.
            (
                json!({"type": "message_start", "message": {"usage": {"input_tokens": 9, "output_tokens": 1}}}),
                9,
                1,
            ),
        ] {
            let tokens = Tokens::from_json(&body);
            assert_eq!(
                (tokens.input, tokens.output),
                (Some(input), Some(output)),
                "{body}"
            );
        }
    }

    #[test]
    fn reads_cache_tokens_across_anthropic_openai_and_gemini() {
        let ant = Tokens::from_json(&json!({
            "usage": {
                "input_tokens": 100,
                "cache_read_input_tokens": 800,
                "cache_creation_input_tokens": 200,
                "output_tokens": 50
            }
        }));
        assert_eq!(ant.input(), Some(1100));
        assert_eq!(ant.output(), Some(50));
        assert_eq!(ant.cache_read(), Some(800));
        assert_eq!(ant.cache_write(), Some(200));

        let oai = Tokens::from_json(&json!({
            "usage": {
                "prompt_tokens": 1000,
                "completion_tokens": 40,
                "prompt_tokens_details": { "cached_tokens": 750 }
            }
        }));
        assert_eq!(oai.input(), Some(1000));
        assert_eq!(oai.output(), Some(40));
        assert_eq!(oai.cache_read(), Some(750));
        assert_eq!(oai.cache_write(), None);

        let gem = Tokens::from_json(&json!({
            "usageMetadata": {
                "promptTokenCount": 500,
                "candidatesTokenCount": 60,
                "cachedContentTokenCount": 400
            }
        }));
        assert_eq!(gem.input(), Some(500));
        assert_eq!(gem.output(), Some(60));
        assert_eq!(gem.cache_read(), Some(400));
    }

    #[test]
    fn zero_dom_content_scan_matches_dom_path_on_every_shape() {
        use super::{content_chars_from_value, payload_content_chars};
        let cases = [
            r#"{"choices":[{"index":0,"delta":{"content":"Hello world!"}}]}"#,
            r#"{"choices":[{"index":0,"delta":{"role":"assistant"}}]}"#,
            r#"{"choices":[]}"#,
            r#"{"choices":{"a":1}}"#,
            r#"{"choices":[1,"x",null,{"delta":"str"}]}"#,
            r#"{"choices":[{"delta":{"content":null,"reasoning":5}}]}"#,
            r#"{"choices":[{"delta":{"content":"a","reasoning_content":"bb","reasoning":"ccc","refusal":"dddd"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":"read","arguments":"{\"p\":1}"}},{"function":"x"},7]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":{"function":{"name":"n"}}}}]}"#,
            r#"{"choices":[{"delta":{"function_call":{"name":"f","arguments":"xy"}}}]}"#,
            r#"{"choices":[{"delta":{"function_call":"nope"}}]}"#,
            r#"{"choices":[{"message":{"content":"full"}}]}"#,
            r#"{"id":"j","object":"chat.completion","choices":[{"index":0,"message":{"role":"assistant","content":"Grüße","reasoning_content":"r","tool_calls":[{"function":{"name":"f","arguments":"{}"}}],"function_call":{"name":"ignored"}},"finish_reason":"stop"}],"usage":{"prompt_tokens":3}}"#,
            r#"{"choices":[{"message":"text","delta":null}]}"#,
            r#"{"choices":[{"message":{"content":"m"},"delta":{"content":"dd"}}]}"#,
            r#"{"choices":[{"delta":[],"message":{"content":"m"}}]}"#,
            r#"{"choices":[{"message":{"content":"a"},"message":{"content":"bb"}}]}"#,
            r#"{"choices":[{"message":{"content":"a","content":"bb"}}]}"#,
            r#"{"choices":[{"delta":1,"message":{"content":"full"}}]}"#,
            r#"{"choices":[{"delta":{"content":"a"},"delta":{"content":"bbbb"}}]}"#,
            r#"{"choices":[{"delta":{"content":"a","content":"bbbb"}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"function":{"name":"a","name":"bbb"}}]}}]}"#,
            r#"{"choices":[{"delta":{"tool_calls":[{"function":{"name":"a"},"function":{"name":"bbb"}}]}}]}"#,
            r#"{"choices":[],"choices":[{"delta":{"content":"late"}}]}"#,
            r#"{"choices":[{"delta":{"content":"café 😀"}}]}"#,
            r#"{"choices":[{"delta":{"content":"escaped keys"}}]}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Answer"}}"#,
            r#"{"type":"content_block_delta","delta":{"thinking":"Plan","partial_json":"{}"}}"#,
            r#"{"type":"content_block_delta","delta":"string"}"#,
            r#"{"type":"content_block_delta"}"#,
            r#"{"type":"content_block_delta","delta":{"text":"a","text":"bb"}}"#,
            r#"{"type":"content_block_delta","delta":{"text":"a"},"delta":{"text":"bb"}}"#,
            r#"{"type":"message_start","message":{"id":"m","usage":{"input_tokens":1}}}"#,
            r#"{"type":"ping"}"#,
            r#"{"type":"response.output_text.delta","delta":"Streamed"}"#,
            r#"{"type":"response.function_call_arguments.delta","delta":{"x":1}}"#,
            r#"{"type":"response.created","response":{"id":"r"}}"#,
            r#"{"type":"response.completed","response":{"output":[]}}"#,
            r#"{"type":"message","content":[{"type":"text","text":"hi"},{"type":"tool_use","input":{"a":1}}]}"#,
            r#"{"type":"message","content":"not array","object":"response","output":[]}"#,
            r#"{"type":"error","error":{"message":"x"}}"#,
            r#"{"type":7,"choices":[{"delta":{"content":"x"}}]}"#,
            r#"{"type":"ping","type":"content_block_delta","delta":{"text":"abc"}}"#,
            r#"{"object":"response","output":[{"content":[{"text":"abc"}],"arguments":"de"}]}"#,
            r#"{"object":"chat.completion.chunk","id":"x"}"#,
            r#"{"candidates":[{"content":{"parts":[{"text":"gem"},{"functionCall":{"name":"f"}}]}}]}"#,
            r#"{"unknown":true}"#,
            r#"{}"#,
            r#"[1,2]"#,
            r#""bare""#,
            r#"42"#,
            r#"{"choices":[{"delta":{"content":"x"}}],"extra":[1.5,-2,true,null,{"k":"v"}]}"#,
            // Invalid JSON that both paths must reject.
            r#"{"choices":[{"delta":{"content":"truncated"#,
            r#"{"choices":[{"delta":{"content":"\ud800"}}]}"#,
            r#"{"choices":[],"n":1e999}"#,
            r#"{"choices":[]} trailing"#,
            r#"{"choices":[{"delta":{"content":"a"}}],}"#,
        ];
        for payload in cases {
            let dom = serde_json::from_str::<serde_json::Value>(payload)
                .map(|v| content_chars_from_value(&v))
                .map_err(|_| ());
            assert_eq!(payload_content_chars(payload), dom, "payload: {payload}");
        }
    }

    /// Release micro-benchmark of the per-chunk content scan versus the DOM parse it replaced:
    /// `cargo test --release --lib usage::tests::content_scan_microbench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn content_scan_microbench() {
        use super::{content_chars_from_value, payload_content_chars};
        use std::time::Instant;
        let frames = [
            r#"{"id":"chatcmpl-bench","object":"chat.completion.chunk","created":1,"model":"gpt-bench","choices":[{"index":0,"delta":{"content":"token chunk text "},"finish_reason":null}]}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"token chunk text "}}"#,
            r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"token chunk text ","sequence_number":7}"#,
        ];
        const N: usize = 300_000;
        for frame in frames {
            let mut sink = 0usize;
            let t = Instant::now();
            for _ in 0..N {
                let v: serde_json::Value =
                    serde_json::from_str(std::hint::black_box(frame)).unwrap();
                sink += content_chars_from_value(&v).unwrap();
            }
            let dom = t.elapsed().as_nanos() as f64 / N as f64;
            let t = Instant::now();
            for _ in 0..N {
                sink += payload_content_chars(std::hint::black_box(frame))
                    .unwrap()
                    .unwrap();
            }
            let scan = t.elapsed().as_nanos() as f64 / N as f64;
            println!(
                "CONTENT_SCAN bytes={} dom_ns={dom:.1} scan_ns={scan:.1} speedup={:.2}x sink={sink}",
                frame.len(),
                dom / scan
            );
        }
    }

    #[test]
    fn metadata_only_sse_frames_do_not_trigger_content_delta_or_est_tokens() {
        use super::{Chunk, inspect_content_delta};
        use axum::body::Bytes;

        // OpenAI role-only first chunk
        let role_json = json!({
            "id": "chatcmpl-1",
            "object": "chat.completion.chunk",
            "choices": [{"index": 0, "delta": {"role": "assistant"}}]
        });
        let role_sse = format!("data: {role_json}\n\n");
        assert_eq!(
            inspect_content_delta(&Chunk::from(Bytes::from(role_sse.clone()))),
            (false, 0)
        );
        assert_eq!(
            inspect_content_delta(&Chunk {
                bytes: Bytes::from(role_sse),
                tokens: Tokens::default(),
                completed_response: None,
                parsed: Some(role_json),
            }),
            (false, 0)
        );

        // Anthropic message_start / content_block_start / ping
        for ev in [
            json!({"type": "message_start", "message": {"id": "m1", "usage": {"input_tokens": 50, "output_tokens": 1}}}),
            json!({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}),
            json!({"type": "ping"}),
            json!({"type": "response.created", "response": {"id": "r1"}}),
        ] {
            let wire = format!("data: {ev}\n\n");
            assert_eq!(
                inspect_content_delta(&Chunk::from(Bytes::from(wire))),
                (false, 0),
                "metadata frame should not count as content: {ev}"
            );
        }

        // Real content deltas MUST trigger has_content = true and positive est tokens
        for ev in [
            json!({"object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"content": "Hello world!"}}]}),
            json!({"object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"reasoning_content": "Let me think..."}}]}),
            json!({"object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "function": {"name": "read_file", "arguments": "{\"p\":\"a\"}"}}]}}]}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Answer"}}),
            json!({"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "Plan"}}),
            json!({"type": "response.output_text.delta", "delta": "Streamed text"}),
        ] {
            let wire = format!("data: {ev}\n\n");
            let (has, est) = inspect_content_delta(&Chunk::from(Bytes::from(wire)));
            assert!(has && est > 0, "real content frame should count: {ev}");
        }
    }
}
