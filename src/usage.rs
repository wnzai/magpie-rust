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

/// Anthropic initial counts are numbers. A null delta does not replace a
/// previous count, except for output_tokens which is required on every delta.
pub(crate) fn number_message_usage(message: &mut Value, delta: bool) -> bool {
    let Some(usage) = message.get_mut("usage").and_then(Value::as_object_mut) else {
        return false;
    };
    let mut changed = false;
    for key in [
        "input_tokens",
        "output_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
    ] {
        if usage.get(key).is_some_and(Value::is_null) {
            changed = true;
            if delta && key != "output_tokens" {
                usage.remove(key);
            } else {
                usage.insert(key.to_owned(), Value::from(0));
            }
        }
    }
    changed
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
// `serde_json::Value` for each `data:` payload allocated a map entry and a
// string for every field only to read a few string lengths. This scanner
// computes `content_chars_from_value` for every shape it handles (Chat,
// Anthropic events and `message` objects, Responses events and bodies,
// Gemini `candidates`) in one pass over the bytes:
//
// - Every member is resolved last-wins, like `serde_json::Map`, so repeated
//   keys give the same answer without a DOM.
// - `input` / `functionCall` lengths are those of `serde_json::to_string` on
//   the parsed value, counted without allocating the string.
// - Strings and numbers go through serde_json's normal strict decoding.
//
// The only fallback is serde_json's private RawValue marker key, which the
// DOM parser treats specially: seeing it aborts the scan at once and the DOM
// path parses the payload, so no payload is parsed twice.
// One runtime-dispatched visitor keeps the release binary small.

use std::{borrow::Cow, cell::Cell, collections::HashMap};

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

use crate::sse::Key;

/// Map key serde_json's `Value` parser reinterprets (feature `raw_value`).
const RAW_VALUE_TOKEN: &str = "$serde_json::private::RawValue";

/// `input` / `functionCall` objects dedupe keys in a small Vec up to this many
/// distinct keys, then move to a HashMap.
const SER_VEC_KEYS: usize = 16;

/// Where a JSON value sits, which decides which members are read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Top,
    /// Top-level `type` string.
    Type,
    /// Top-level `object` string.
    ObjTag,
    /// String leaf whose byte length is counted.
    Str,
    Choices,
    Choice,
    /// `choices[].delta` or `choices[].message`.
    ChatObj,
    ToolCalls,
    ToolCall,
    /// `function` / `function_call`: `name` + `arguments`.
    Function,
    /// Top-level `delta`: a string (Responses) or an object (Anthropic).
    BlockDelta,
    /// Top-level `content` of an Anthropic `message`.
    MsgContent,
    MsgBlock,
    /// Top-level `output` of a Responses body.
    Output,
    OutItem,
    TextParts,
    TextPart,
    Candidates,
    Cand,
    CandContent,
    GemParts,
    GemPart,
    /// Any value whose compact serialized length is counted.
    Ser,
    Skip,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Class {
    #[default]
    None,
    BlockDelta,
    Meta,
    ResponsesDelta,
    ResponsesOther,
    Message,
    Other,
}

fn classify(ty: &str) -> Class {
    match ty {
        "content_block_delta" => Class::BlockDelta,
        "message_start"
        | "content_block_start"
        | "content_block_stop"
        | "message_delta"
        | "message_stop"
        | "ping" => Class::Meta,
        "response.output_text.delta"
        | "response.reasoning_summary_text.delta"
        | "response.reasoning_text.delta"
        | "response.function_call_arguments.delta"
        | "response.refusal.delta" => Class::ResponsesDelta,
        t if t.starts_with("response.") => Class::ResponsesOther,
        "message" => Class::Message,
        _ => Class::Other,
    }
}

/// Member slot and context of a key `content_chars_from_value` reads.
fn child(ctx: Ctx, key: &str) -> Option<(usize, Ctx)> {
    Some(match (ctx, key) {
        (Ctx::Top, "choices") => (0, Ctx::Choices),
        (Ctx::Top, "type") => (1, Ctx::Type),
        (Ctx::Top, "delta") => (2, Ctx::BlockDelta),
        (Ctx::Top, "content") => (3, Ctx::MsgContent),
        (Ctx::Top, "object") => (4, Ctx::ObjTag),
        (Ctx::Top, "output") => (5, Ctx::Output),
        (Ctx::Top, "candidates") => (6, Ctx::Candidates),
        (Ctx::Choice, "delta") => (0, Ctx::ChatObj),
        (Ctx::Choice, "message") => (1, Ctx::ChatObj),
        (Ctx::ChatObj, "content") => (0, Ctx::Str),
        (Ctx::ChatObj, "reasoning_content") => (1, Ctx::Str),
        (Ctx::ChatObj, "reasoning") => (2, Ctx::Str),
        (Ctx::ChatObj, "refusal") => (3, Ctx::Str),
        (Ctx::ChatObj, "tool_calls") => (4, Ctx::ToolCalls),
        (Ctx::ChatObj, "function_call") => (5, Ctx::Function),
        (Ctx::ToolCall, "function") => (0, Ctx::Function),
        (Ctx::Function, "name") => (0, Ctx::Str),
        (Ctx::Function, "arguments") => (1, Ctx::Str),
        (Ctx::BlockDelta, "text") => (0, Ctx::Str),
        (Ctx::BlockDelta, "thinking") => (1, Ctx::Str),
        (Ctx::BlockDelta, "partial_json") => (2, Ctx::Str),
        (Ctx::MsgBlock, "text") => (0, Ctx::Str),
        (Ctx::MsgBlock, "thinking") => (1, Ctx::Str),
        (Ctx::MsgBlock, "input") => (2, Ctx::Ser),
        (Ctx::OutItem, "content") => (0, Ctx::TextParts),
        (Ctx::OutItem, "arguments") => (1, Ctx::Str),
        (Ctx::TextPart, "text") => (0, Ctx::Str),
        (Ctx::Cand, "content") => (0, Ctx::CandContent),
        (Ctx::CandContent, "parts") => (0, Ctx::GemParts),
        (Ctx::GemPart, "text") => (0, Ctx::Str),
        (Ctx::GemPart, "functionCall") => (1, Ctx::Ser),
        _ => return None,
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Other,
    Null,
    Str,
    Array,
    Object,
}

/// Summary of one scanned value. Field meaning depends on its `Ctx`.
#[derive(Clone, Copy, Default)]
struct Node {
    kind: Kind,
    str_len: usize,
    /// Content bytes counted for this value.
    chars: usize,
    /// ChatObj: `function_call` bytes, counted only for `delta`.
    fc: usize,
    /// Choice: `delta` object total. Top: the final answer.
    first: Option<usize>,
    /// Choice: `message` object total.
    second: Option<usize>,
    class: Class,
    /// ObjTag: the string is `"response"`.
    response: bool,
    /// Ser: `serde_json::to_string(value).len()`.
    ser: usize,
}

impl Node {
    fn of(kind: Kind) -> Self {
        Self {
            kind,
            ..Self::default()
        }
    }

    fn array_chars(self) -> Option<usize> {
        (self.kind == Kind::Array).then_some(self.chars)
    }
}

/// Top-level members, each resolved last-wins. `has` marks which `val`
/// slots are present (bit per slot) so the struct stays small on the hot path.
#[derive(Default)]
struct TopAcc {
    /// 0 choices, 1 delta string, 2 delta object, 3 content, 4 output, 5 candidates.
    val: [usize; 6],
    has: u8,
    class: Class,
    response: bool,
}

const CHOICES: usize = 0;
const DELTA_STR: usize = 1;
const DELTA_OBJ: usize = 2;
const CONTENT: usize = 3;
const OUTPUT: usize = 4;
const CANDIDATES: usize = 5;

impl TopAcc {
    fn put(&mut self, i: usize, v: Option<usize>) {
        match v {
            Some(v) => {
                self.val[i] = v;
                self.has |= 1 << i;
            }
            None => self.has &= !(1 << i),
        }
    }

    fn get(&self, i: usize) -> Option<usize> {
        (self.has & (1 << i) != 0).then_some(self.val[i])
    }

    fn set(&mut self, slot: usize, n: Node) {
        match slot {
            0 => self.put(CHOICES, n.array_chars()),
            1 => {
                self.class = if n.kind == Kind::Str {
                    n.class
                } else {
                    Class::None
                }
            }
            2 => {
                self.put(DELTA_STR, (n.kind == Kind::Str).then_some(n.str_len));
                self.put(DELTA_OBJ, (n.kind == Kind::Object).then_some(n.chars));
            }
            3 => self.put(CONTENT, n.array_chars()),
            4 => self.response = n.kind == Kind::Str && n.response,
            5 => self.put(OUTPUT, n.array_chars()),
            _ => self.put(CANDIDATES, n.array_chars()),
        }
    }

    /// Same decision order as `content_chars_from_value`.
    fn result(&self) -> Option<usize> {
        if let Some(chars) = self.get(CHOICES) {
            return Some(chars);
        }
        match self.class {
            Class::BlockDelta => return Some(self.get(DELTA_OBJ).unwrap_or(0)),
            Class::Meta | Class::ResponsesOther => return Some(0),
            Class::ResponsesDelta => return Some(self.get(DELTA_STR).unwrap_or(0)),
            Class::Message if self.get(CONTENT).is_some() => return self.get(CONTENT),
            _ => {}
        }
        if self.response {
            return Some(self.get(OUTPUT).unwrap_or(0));
        }
        self.get(CANDIDATES)
    }
}

/// Bytes a value would take in `serde_json::to_string`, without the string.
fn ser_len<T: serde::Serialize + ?Sized>(value: &T) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

#[derive(Clone, Copy)]
struct Seed<'a> {
    ctx: Ctx,
    abort: &'a Cell<bool>,
}

impl<'a> Seed<'a> {
    fn at(self, ctx: Ctx) -> Seed<'a> {
        Seed { ctx, ..self }
    }

    fn abort<E: de::Error>(self) -> E {
        self.abort.set(true);
        E::custom("content scan needs the DOM path")
    }

    fn number<T: serde::Serialize>(self, v: T) -> Node {
        Node {
            ser: if self.ctx == Ctx::Ser { ser_len(&v) } else { 0 },
            ..Node::default()
        }
    }
}

impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = Node;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Node, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Seed<'_> {
    type Value = Node;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_unit<E>(self) -> Result<Node, E> {
        Ok(Node {
            ser: 4,
            ..Node::of(Kind::Null)
        })
    }
    fn visit_bool<E>(self, v: bool) -> Result<Node, E> {
        Ok(Node {
            ser: if v { 4 } else { 5 },
            ..Node::default()
        })
    }
    fn visit_i64<E>(self, v: i64) -> Result<Node, E> {
        Ok(self.number(v))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Node, E> {
        Ok(self.number(v))
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Node, E> {
        if v.is_finite() {
            Ok(self.number(v))
        } else {
            Err(E::custom("non-finite JSON number"))
        }
    }
    fn visit_str<E>(self, v: &str) -> Result<Node, E> {
        let mut n = Node {
            str_len: v.len(),
            ..Node::of(Kind::Str)
        };
        match self.ctx {
            Ctx::Type => n.class = classify(v),
            Ctx::ObjTag => n.response = v == "response",
            Ctx::Ser => n.ser = ser_len(v),
            _ => {}
        }
        Ok(n)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Node, A::Error> {
        let mut out = Node::of(Kind::Array);
        let element = match self.ctx {
            Ctx::Choices => Ctx::Choice,
            Ctx::ToolCalls => Ctx::ToolCall,
            Ctx::MsgContent => Ctx::MsgBlock,
            Ctx::Output => Ctx::OutItem,
            Ctx::TextParts => Ctx::TextPart,
            Ctx::Candidates => Ctx::Cand,
            Ctx::GemParts => Ctx::GemPart,
            Ctx::Ser => Ctx::Ser,
            _ => Ctx::Skip,
        };
        let mut count = 0usize;
        while let Some(n) = seq.next_element_seed(self.at(element))? {
            let chars = match element {
                Ctx::Choice => n.first.or(n.second).unwrap_or(0),
                _ => n.chars,
            };
            out.chars = out.chars.saturating_add(chars);
            out.ser = out.ser.saturating_add(n.ser);
            count += 1;
        }
        if self.ctx == Ctx::Ser {
            out.ser = out.ser.saturating_add(2 + count.saturating_sub(1));
        }
        Ok(out)
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        let mut out = Node::of(Kind::Object);
        if self.ctx == Ctx::Ser {
            return self.ser_map(map);
        }
        let mut top = TopAcc::default();
        // Per-slot contributions, overwritten on repeated keys (last wins).
        let mut vals = [0usize; 6];
        while let Some(key) = map.next_key::<Key<'de>>()? {
            let key = key.as_ref();
            if key == RAW_VALUE_TOKEN {
                return Err(self.abort());
            }
            let Some((slot, ctx)) = child(self.ctx, key) else {
                map.next_value_seed(self.at(Ctx::Skip))?;
                continue;
            };
            let n = map.next_value_seed(self.at(ctx))?;
            match self.ctx {
                Ctx::Top => top.set(slot, n),
                Ctx::Choice if slot == 0 => {
                    out.first = (n.kind == Kind::Object).then(|| n.chars.saturating_add(n.fc))
                }
                Ctx::Choice => out.second = (n.kind == Kind::Object).then_some(n.chars),
                _ => {
                    vals[slot] = match ctx {
                        Ctx::Str => {
                            if n.kind == Kind::Str {
                                n.str_len
                            } else {
                                0
                            }
                        }
                        // `input: null` is skipped; `functionCall: null` counts.
                        Ctx::Ser if self.ctx == Ctx::MsgBlock && n.kind == Kind::Null => 0,
                        Ctx::Ser => n.ser,
                        _ => n.chars,
                    }
                }
            }
        }
        match self.ctx {
            Ctx::Top => out.first = top.result(),
            Ctx::ChatObj => {
                out.chars = vals[..5].iter().fold(0, |a, &b| a.saturating_add(b));
                out.fc = vals[5];
            }
            _ => out.chars = vals.iter().fold(0, |a, &b| a.saturating_add(b)),
        }
        Ok(out)
    }
}

impl Seed<'_> {
    /// Compact serialized length of an object; repeated keys keep the last value,
    /// as `serde_json::Map` does, so the result equals `to_string(&Value).len()`.
    fn ser_map<'de, A: MapAccess<'de>>(self, mut map: A) -> Result<Node, A::Error> {
        // Each entry stores the `"key":value` byte length; `body` is their sum.
        // Keys stay borrowed from the payload unless they contain escapes.
        let mut small: Vec<(Cow<'de, str>, usize)> = Vec::new();
        let mut large: Option<HashMap<Cow<'de, str>, usize>> = None;
        let mut body = 0usize;
        while let Some(key) = map.next_key::<Key<'de>>()? {
            if key.as_ref() == RAW_VALUE_TOKEN {
                return Err(self.abort());
            }
            let value = map.next_value_seed(self.at(Ctx::Ser))?.ser;
            let len = ser_len(key.as_ref())
                .saturating_add(1)
                .saturating_add(value);
            let old = match &mut large {
                Some(entries) => entries.insert(key.0, len),
                None => match small.iter_mut().find(|(k, _)| *k == key.0) {
                    Some(entry) => Some(std::mem::replace(&mut entry.1, len)),
                    None => {
                        small.push((key.0, len));
                        if small.len() > SER_VEC_KEYS {
                            large = Some(small.drain(..).collect());
                        }
                        None
                    }
                },
            };
            body = body.saturating_sub(old.unwrap_or(0)).saturating_add(len);
        }
        let keys = large.as_ref().map_or(small.len(), HashMap::len);
        Ok(Node {
            ser: body.saturating_add(2 + keys.saturating_sub(1)),
            ..Node::of(Kind::Object)
        })
    }
}

/// `Err(())` when the payload is not valid JSON (the DOM parse would fail);
/// otherwise exactly `content_chars_from_value(&serde_json::from_str(payload)?)`.
fn payload_content_chars(payload: &str) -> Result<Option<usize>, ()> {
    let abort = Cell::new(false);
    let mut de = serde_json::Deserializer::from_str(payload);
    let scanned = Seed {
        ctx: Ctx::Top,
        abort: &abort,
    }
    .deserialize(&mut de)
    .and_then(|n| de.end().map(|()| n));
    match scanned {
        Ok(n) if n.kind == Kind::Object => Ok(n.first),
        Ok(_) => Ok(None),
        Err(_) if abort.get() => serde_json::from_str::<Value>(payload)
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
            // Anthropic `message` objects (non-streaming bodies).
            r#"{"id":"m","type":"message","role":"assistant","content":[{"type":"text","text":"héllo"},{"type":"thinking","thinking":"plan","signature":"s"},{"type":"tool_use","id":"t","name":"f","input":{"city":"Kyōto","n":[1,-2.5,1e3,true,null],"o":{}}}],"usage":{"input_tokens":1}}"#,
            r#"{"content":[{"text":"key order first"}],"type":"message"}"#,
            r#"{"type":"message","content":[]}"#,
            r#"{"type":"message","content":"str"}"#,
            r#"{"type":"message"}"#,
            r#"{"type":"message","content":[{"input":null},{"input":"s\"\u0001é😀"},{"input":[]},{"input":{}},{"input":0.1},{"input":-0},{"input":12345678901234567890},{"input":-9223372036854775808}]}"#,
            r#"{"type":"message","content":[{"input":{"a":1,"a":{"b":[2,3]}}}]}"#,
            r#"{"type":"message","content":[{"input":{"a":1,"b":2,"a":3}}]}"#,
            r#"{"type":"message","content":[{"text":1,"thinking":["x"]},7,"s",null,[{"text":"nested"}]]}"#,
            r#"{"type":"message","content":[{"text":"a","text":"bbb"}]}"#,
            r#"{"type":"message","content":[{"text":"a"}],"content":[{"text":"bbbb"}]}"#,
            r#"{"type":"message","content":[{"text":"a"}],"content":"later string"}"#,
            r#"{"type":"message","content":[{"text":"a"}],"object":"response","output":[{"arguments":"xyz"}]}"#,
            r#"{"type":"message","content":"s","object":"response","output":[{"arguments":"xyz"}]}"#,
            r#"{"type":"message","content":[{"text":"a"}],"choices":[]}"#,
            r#"{"type":"message","type":"ping","content":[{"text":"a"}]}"#,
            r#"{"type":"ping","type":"message","content":[{"text":"a"}]}"#,
            // Responses bodies.
            r#"{"object":"response","output":[{"type":"message","content":[{"type":"output_text","text":"done"},{"text":5}]},{"type":"function_call","arguments":"{\"q\":1}"},3,{"content":"x"}]}"#,
            r#"{"output":[{"arguments":"ab"}],"object":"response"}"#,
            r#"{"object":"response"}"#,
            r#"{"object":"response","output":{}}"#,
            r#"{"object":"response","object":"chat.completion","output":[{"arguments":"ab"}]}"#,
            r#"{"object":"chat.completion","object":"response","output":[{"arguments":"ab"}]}"#,
            r#"{"object":"response","output":[{"arguments":"a"}],"output":[{"arguments":"bbbb"}]}"#,
            r#"{"object":"response","candidates":[{"content":{"parts":[{"text":"gem"}]}}]}"#,
            r#"{"object":5,"candidates":[{"content":{"parts":[{"text":"gem"}]}}]}"#,
            // Gemini candidates.
            r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"gem"},{"functionCall":{"name":"f","args":{"x":[1,2,{"y":"é"}]}}},{"functionCall":null},{"functionCall":"s"},{"functionCall":1.5},{"text":null}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":3}}"#,
            r#"{"candidates":[]}"#,
            r#"{"candidates":{"content":{}}}"#,
            r#"{"candidates":[{"content":[]},{"content":{"parts":{}}},{},1]}"#,
            r#"{"candidates":[{"content":{"parts":[{"text":"a"}],"parts":[{"text":"bbb"}]}}]}"#,
            r#"{"candidates":[{"content":{"parts":[{"text":"a"}]},"content":{"parts":[]}}]}"#,
            r#"{"candidates":[{"content":{"parts":[{"functionCall":{"a":1},"functionCall":{"bb":22}}]}}]}"#,
            r#"{"candidates":[{"content":{"parts":[{"text":"a"}]}}],"candidates":"gone"}"#,
            // Repeated keys followed by invalid JSON must still be rejected.
            r#"{"choices":[],"choices":[{"delta":{"content":"late"}}],"x":"#,
            r#"{"choices":[],"choices":[]} trailing"#,
            r#"{"content":"a","content":"b","bad":"\ud800"}"#,
            r#"{"type":"message","type":"message","n":1e999}"#,
            r#"{"candidates":[],"candidates":[],"x":[1,]}"#,
            r#"{"type":"message","content":[{"input":{"a":1,"a":2,"z":1e999}}]}"#,
            // serde_json's private RawValue marker key takes the DOM path.
            r#"{"$serde_json::private::RawValue":"{\"choices\":[{\"delta\":{\"content\":\"abc\"}}]}"}"#,
            r#"{"$serde_json::private::RawValue":"not json"}"#,
            r#"{"a":1,"$serde_json::private::RawValue":"[1]"}"#,
            r#"{"type":"message","content":[{"input":{"$serde_json::private::RawValue":"[1, 2]"}}]}"#,
            r#"{"choices":[{"delta":{"$serde_json::private::RawValue":"{}"}}]}"#,
        ];
        for payload in cases {
            let dom = serde_json::from_str::<serde_json::Value>(payload)
                .map(|v| content_chars_from_value(&v))
                .map_err(|_| ());
            assert_eq!(payload_content_chars(payload), dom, "payload: {payload}");
        }
        let wide = format!(
            r#"{{"type":"message","content":[{{"input":{{{}}}}}]}}"#,
            (0..100)
                .map(|i| format!(r#""k{i}":{i}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        let big = format!(
            r#"{{"type":"message","content":[{{"type":"text","text":"{}"}}]}}"#,
            "8 KiB text ".repeat(745)
        );
        let mut wide_cases = vec![wide.clone(), big.clone()];
        let keys = |n: usize, tag: &str| {
            (0..n)
                .map(|i| {
                    format!(
                        r#""{tag}{i}":{}"#,
                        ["1", "\"v\"", "[1,{\"x\":2}]", "null", "-2.5e-3"][i % 5]
                    )
                })
                .collect::<Vec<_>>()
        };
        for n in [15, 16, 17, 33, 64, 65, 100, 300] {
            let k = keys(n, "k").join(",");
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k}}}}}]}}"#
            ));
            // Repeat every key after the Vec-to-HashMap switch, and the first key at the end.
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k},{k},"k0":"last"}}}}]}}"#
            ));
            wide_cases.push(format!(r#"{{"candidates":[{{"content":{{"parts":[{{"functionCall":{{{k},"k0":[true]}}}}]}}}}]}}"#));
            // Escaped keys: "k\u0030" decodes to "k0" and must dedupe with it.
            let esc = keys(n, "k\\u00e9\\\"").join(",");
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{esc},"k\u0030":1,"k0":22}}}}]}}"#
            ));
            // Nested wide objects.
            wide_cases.push(format!(r#"{{"type":"message","content":[{{"input":{{"outer":{{{k}}},{k},"outer":{{{k},"z":0}}}}}}]}}"#));
            // Invalid tails after a wide object must still be rejected.
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k},"k0":1e999}}}}]}}"#
            ));
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k}}}}}]}} trailing"#
            ));
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k},"bad":"\ud800"}}}}]}}"#
            ));
            wide_cases.push(format!(
                r#"{{"type":"message","content":[{{"input":{{{k},"k0":"#
            ));
            wide_cases.push(format!(r#"{{"type":"message","content":[{{"input":{{{k},"$serde_json::private::RawValue":"[1]"}}}}]}}"#));
        }
        for payload in wide_cases.iter().map(String::as_str) {
            let dom = serde_json::from_str::<serde_json::Value>(payload)
                .map(|v| content_chars_from_value(&v))
                .map_err(|_| ());
            assert_eq!(payload_content_chars(payload), dom, "payload: {payload}");
        }
    }

    /// Seeded random JSON over the keys the scanner reads, with repeated keys,
    /// shuffled order, mixed types and corrupted tails, checked against the DOM.
    #[test]
    fn zero_dom_content_scan_matches_dom_path_on_random_shapes() {
        use super::{content_chars_from_value, payload_content_chars};
        const KEYS: &[&str] = &[
            "choices",
            "type",
            "delta",
            "content",
            "object",
            "output",
            "candidates",
            "message",
            "text",
            "thinking",
            "input",
            "parts",
            "functionCall",
            "arguments",
            "name",
            "function",
            "tool_calls",
            "function_call",
            "reasoning",
            "reasoning_content",
            "refusal",
            "partial_json",
            "x",
        ];
        const STRS: &[&str] = &[
            "message",
            "response",
            "content_block_delta",
            "ping",
            "response.output_text.delta",
            "response.created",
            "chat.completion",
            "",
            "é😀",
            "a\\\"b",
            "\\u00e9",
        ];
        struct Rng(u64);
        impl Rng {
            fn next(&mut self, n: usize) -> usize {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                (self.0 % n as u64) as usize
            }
        }
        /// Protocol-shaped fragments so most payloads reach the counting paths.
        const SHAPES: &[&str] = &[
            r#"[{"delta":{"content":"ab","tool_calls":[{"function":{"name":"n","arguments":"{}"}}],"function_call":{"name":"f"}}}]"#,
            r#"[{"message":{"content":"abc","reasoning":"r","tool_calls":[{"function":{"arguments":"xy"}}]}}]"#,
            r#"[{"type":"text","text":"hé"},{"type":"tool_use","input":{"a":[1,2.5,"s"],"b":null}}]"#,
            r#"[{"content":[{"text":"out"}],"arguments":"ar"}]"#,
            r#"[{"content":{"parts":[{"text":"g"},{"functionCall":{"name":"f","args":{"k":true}}}]}}]"#,
            r#"{"text":"tx","thinking":"th","partial_json":"{"}"#,
        ];
        fn value(r: &mut Rng, depth: usize, out: &mut String) {
            if r.next(3) == 0 {
                out.push_str(SHAPES[r.next(SHAPES.len())]);
                return;
            }
            match if depth > 4 { r.next(4) } else { r.next(7) } {
                0 => out.push_str(["null", "true", "false"][r.next(3)]),
                1 => out
                    .push_str(["0", "-1", "2.5", "1e3", "18446744073709551615", "-0.0"][r.next(6)]),
                2 | 3 => {
                    out.push('"');
                    out.push_str(STRS[r.next(STRS.len())]);
                    out.push('"');
                }
                4 => {
                    out.push('[');
                    for i in 0..r.next(4) {
                        if i > 0 {
                            out.push(',');
                        }
                        value(r, depth + 1, out);
                    }
                    out.push(']');
                }
                _ => {
                    out.push('{');
                    for i in 0..r.next(5) {
                        if i > 0 {
                            out.push(',');
                        }
                        out.push('"');
                        out.push_str(KEYS[r.next(KEYS.len())]);
                        out.push_str("\":");
                        value(r, depth + 1, out);
                    }
                    out.push('}');
                }
            }
        }
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut checked = 0;
        // invalid, unrecognized, zero, positive
        let mut dist = [0usize; 4];
        for _ in 0..40_000 {
            let mut s = String::from("{");
            for i in 0..1 + rng.next(6) {
                if i > 0 {
                    s.push(',');
                }
                s.push('"');
                let key = rng.next(7);
                s.push_str(KEYS[key]);
                s.push_str("\":");
                // Pair each top-level key with a value of its usual shape most of the time.
                match (key, rng.next(3)) {
                    (0, 0 | 1) => s.push_str(SHAPES[rng.next(2)]),
                    (1, 0 | 1) => {
                        let ty = [
                            "\"message\"",
                            "\"content_block_delta\"",
                            "\"response.output_text.delta\"",
                        ];
                        s.push_str(ty[rng.next(ty.len())]);
                    }
                    (2, 0 | 1) => s.push_str(["\"dd\"", SHAPES[5]][rng.next(2)]),
                    (3, 0 | 1) => s.push_str(SHAPES[2]),
                    (4, 0 | 1) => s.push_str("\"response\""),
                    (5, 0 | 1) => s.push_str(SHAPES[3]),
                    (6, 0 | 1) => s.push_str(SHAPES[4]),
                    _ => value(&mut rng, 0, &mut s),
                }
            }
            s.push('}');
            match rng.next(12) {
                0 => {
                    let mut cut = rng.next(s.len());
                    while !s.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    s.truncate(cut);
                }
                1 => s.push_str(" x"),
                2 => s.insert_str(s.len() - 1, r#","z":1e999"#),
                3 => s.insert_str(s.len() - 1, r#","z":"\ud800""#),
                _ => {}
            }
            let dom = serde_json::from_str::<serde_json::Value>(&s)
                .map(|v| content_chars_from_value(&v))
                .map_err(|_| ());
            assert_eq!(payload_content_chars(&s), dom, "payload: {s}");
            match dom {
                Err(()) => dist[0] += 1,
                Ok(None) => dist[1] += 1,
                Ok(Some(0)) => dist[2] += 1,
                Ok(Some(_)) => dist[3] += 1,
            }
            checked += 1;
        }
        assert_eq!(checked, 40_000);
        println!("CONTENT_SCAN_RANDOM invalid/none/zero/positive = {dist:?}");
        assert!(dist.iter().all(|&n| n > 2_000), "{dist:?}");
    }

    /// Release micro-benchmark of `inspect_content_delta` on SSE frames versus the
    /// DOM-per-payload version it replaced (kept here as `dom_inspect`):
    /// `cargo test --release --lib usage::tests::content_scan_microbench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn content_scan_microbench() {
        use super::{Chunk, content_chars_from_value, inspect_content_delta};
        use axum::body::Bytes;
        use std::time::Instant;

        /// origin/main `inspect_content_delta` for SSE frames: one DOM per `data:` line.
        fn dom_inspect(bytes: &[u8]) -> (bool, u64) {
            let text = std::str::from_utf8(bytes).unwrap();
            let mut total = 0usize;
            for line in text.lines() {
                let Some(rest) = line.trim_start().strip_prefix("data:") else {
                    continue;
                };
                let payload = rest.trim();
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) {
                    total += content_chars_from_value(&v).unwrap_or(payload.len());
                }
            }
            (total > 0, (total as u64).div_ceil(4).max(1))
        }

        let big = "8 KiB message text ".repeat(432);
        let wide_input = |n: usize, repeat_first: bool| {
            let mut keys: Vec<String> = (0..n).map(|i| format!(r#""k{i}":{i}"#)).collect();
            if repeat_first {
                keys.push(r#""k0":"again""#.to_owned());
            }
            format!(
                r#"{{"id":"msg_w","type":"message","role":"assistant","content":[{{"type":"tool_use","id":"t","name":"f","input":{{{}}}}}],"stop_reason":"tool_use"}}"#,
                keys.join(",")
            )
        };
        let frames: Vec<(&str, String)> = vec![
            ("chat_content", r#"{"id":"chatcmpl-bench","object":"chat.completion.chunk","created":1,"model":"gpt-bench","choices":[{"index":0,"delta":{"content":"token chunk text "},"finish_reason":null}]}"#.into()),
            ("anthropic_delta", r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"token chunk text "}}"#.into()),
            ("responses_delta", r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"token chunk text ","sequence_number":7}"#.into()),
            ("message", r#"{"id":"msg_1","type":"message","role":"assistant","model":"claude-bench","content":[{"type":"text","text":"token chunk text "},{"type":"tool_use","id":"toolu_1","name":"lookup","input":{"city":"Kyoto","days":3}}],"stop_reason":"end_turn","usage":{"input_tokens":12,"output_tokens":7}}"#.into()),
            ("message_8k", format!(r#"{{"id":"msg_2","type":"message","role":"assistant","model":"claude-bench","content":[{{"type":"text","text":"{big}"}}],"stop_reason":"end_turn","usage":{{"input_tokens":12,"output_tokens":7}}}}"#)),
            ("candidates", r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"token chunk text "},{"functionCall":{"name":"lookup","args":{"city":"Kyoto"}}}]},"finishReason":"STOP","index":0}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":7},"modelVersion":"gemini-bench"}"#.into()),
            ("input_64_keys", wide_input(64, false)),
            ("input_65_keys", wide_input(65, false)),
            ("input_64_then_k0", wide_input(64, true)),
            ("input_100_keys", wide_input(100, false)),
            ("function_call_100", format!(r#"{{"candidates":[{{"content":{{"parts":[{{"functionCall":{{"name":"f","args":{{{}}}}}}}]}}}}]}}"#, (0..100).map(|i| format!(r#""a\u00e9{i}":{{"n":{i}}}"#)).collect::<Vec<_>>().join(","))),
            ("duplicate_keys", r#"{"id":"chatcmpl-bench","object":"chat.completion.chunk","choices":[{"index":0,"delta":{"content":"first ","content":"token chunk text "},"finish_reason":null}],"choices":[{"index":0,"delta":{"content":"token chunk text "}}],"model":"gpt-bench"}"#.into()),
        ];
        const N: usize = 100_000;
        const ROUNDS: usize = 5;
        for (name, payload) in &frames {
            let chunk = Chunk::from(Bytes::from(format!("data: {payload}\n\n")));
            assert_eq!(
                inspect_content_delta(&chunk),
                dom_inspect(&chunk.bytes),
                "{name}"
            );
            let (mut dom, mut scan) = (Vec::new(), Vec::new());
            let mut sink = 0u64;
            for _ in 0..ROUNDS {
                let t = Instant::now();
                for _ in 0..N {
                    sink += dom_inspect(std::hint::black_box(&chunk.bytes)).1;
                }
                dom.push(t.elapsed().as_nanos() as f64 / N as f64);
                let t = Instant::now();
                for _ in 0..N {
                    sink += inspect_content_delta(std::hint::black_box(&chunk)).1;
                }
                scan.push(t.elapsed().as_nanos() as f64 / N as f64);
            }
            dom.sort_by(f64::total_cmp);
            scan.sort_by(f64::total_cmp);
            let (dom, scan) = (dom[ROUNDS / 2], scan[ROUNDS / 2]);
            println!(
                "CONTENT_SCAN {name:<16} bytes={:>5} dom_ns={dom:>7.1} scan_ns={scan:>7.1} delta={:+.1}% sink={sink}",
                chunk.bytes.len(),
                (scan - dom) / dom * 100.0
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
