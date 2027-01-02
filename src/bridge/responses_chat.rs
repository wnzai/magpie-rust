//! Conversion of an OpenAI Responses request into Chat Completions JSON.
//!
//! Reject unrepresentable input items and ambiguous tool names before dispatch.

use crate::{bridge::extract_sse_data, sessions::HistoryReader, usage::Chunk};
use bytes::Bytes;
use futures_util::{Stream, StreamExt, pin_mut};
use serde_json::{Map, Value as V, json};
use std::{
    fmt::Write as _,
    io,
    sync::atomic::{AtomicU64, Ordering},
};

use super::BridgeReject;

fn next_response_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut rand = [0u8; 16];
    if getrandom::fill(&mut rand).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        rand.copy_from_slice(&now.to_le_bytes());
    }
    let mut id = String::with_capacity(5 + 32 + 1 + 16);
    id.push_str("resp_");
    for byte in rand {
        let _ = write!(&mut id, "{byte:02x}");
    }
    let _ = write!(&mut id, "_{seq:x}");
    id
}

const INVALID: BridgeReject = (
    "invalid_responses_request",
    "request is malformed or missing required fields",
);
const UNSUPPORTED: BridgeReject = (
    "unsupported_responses_field",
    "Responses request contains a field that Chat Completions cannot represent",
);

fn invalid() -> BridgeReject {
    INVALID
}
fn non_null(v: Option<&V>) -> bool {
    v.is_some_and(|v| !v.is_null())
}

/// Reports whether a value has the Responses request shape.
pub fn responses_shaped(v: &V) -> bool {
    let Some(o) = v.as_object() else { return false };
    let Some(input) = o.get("input") else {
        return false;
    };
    if input.is_null() || input.as_array().is_some_and(Vec::is_empty) {
        return false;
    }
    match o.get("messages") {
        None | Some(V::Null) => true,
        Some(V::Array(a)) => a.is_empty(),
        _ => false,
    }
}

/// Converts a stateless Responses body to the equivalent Chat Completions body.
#[cfg(test)]
pub fn responses_to_chat_request(v: &V) -> Result<V, BridgeReject> {
    responses_to_chat_request_with_sessions(v, None)
}

/// Converts a Responses body to the equivalent Chat Completions body,
/// optionally resolving `previous_response_id`, `conversation`, and `store=true`
/// against the local gateway `SessionStore`.
pub fn responses_to_chat_request_with_sessions(
    v: &V,
    sessions: Option<&mut HistoryReader<'_>>,
) -> Result<V, BridgeReject> {
    if !responses_shaped(v) {
        return Err(invalid());
    }
    let top = v.as_object().ok_or_else(invalid)?;
    super::fields(v,"model instructions input reasoning text tools tool_choice store stream stream_options max_output_tokens temperature top_p frequency_penalty presence_penalty stop logit_bias user seed response_format reasoning_effort verbosity parallel_tool_calls include client_metadata prompt_cache_key prompt_cache_retention service_tier metadata background truncation previous_response_id conversation").ok_or(UNSUPPORTED)?;
    let model = top
        .get("model")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if top.get("stream").is_some_and(|v| !v.is_boolean())
        || top
            .get("instructions")
            .is_some_and(|v| !v.is_string() && !v.is_null())
        || top
            .get("prompt_cache_retention")
            .is_some_and(|v| !v.is_string() && !v.is_null())
    {
        return Err(invalid());
    }
    let prev_id = match top.get("previous_response_id").filter(|x| !x.is_null()) {
        Some(val) => {
            let s = val.as_str().filter(|s| !s.is_empty()).ok_or_else(invalid)?;
            Some(s)
        }
        None => None,
    };
    let conv_id = crate::sessions::extract_conversation_id(top.get("conversation"))
        .map_err(|()| invalid())?;
    if prev_id.is_some() && conv_id.is_some() {
        return Err(invalid());
    }
    if let Some(store) = top.get("store").filter(|x| !x.is_null()) {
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
    if let Some(bg) = top.get("background").filter(|x| !x.is_null()) {
        match bg.as_bool() {
            Some(true) => {
                return Err((
                    "unsupported_stateful_responses",
                    "background=true is stateful and cannot be translated to Chat Completions",
                ));
            }
            Some(false) => {}
            None => return Err(invalid()),
        }
    }
    // Codex requests sealed reasoning for use by its own API. Chat cannot
    // consume it. Keep client-only metadata local, as in the Messages bridge.
    // Omit prompt_cache_retention as well so Chat-only providers and plugins
    // do not reject a Responses-only cache hint.
    if top.get("include").is_some_and(|v| {
        !v.is_null()
            && !v
                .as_array()
                .is_some_and(|a| a.iter().all(|x| x == "reasoning.encrypted_content"))
    }) || top
        .get("truncation")
        .is_some_and(|v| !v.is_null() && v != "disabled")
    {
        return Err(UNSUPPORTED);
    }
    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    // Chat fields are retained verbatim, while Responses-only fields are
    // handled below.  Rejecting unknown values is safer than dropping them.
    for key in [
        "temperature",
        "top_p",
        "frequency_penalty",
        "presence_penalty",
        "stop",
        "stream",
        "stream_options",
        "logit_bias",
        "user",
        "seed",
        "prompt_cache_key",
        "service_tier",
        "metadata",
        "response_format",
        "reasoning_effort",
        "verbosity",
        "parallel_tool_calls",
    ] {
        if let Some(value) = top.get(key).filter(|v| !v.is_null()) {
            out.insert(key.into(), value.clone());
        }
    }
    if v["stream"] == true {
        let opts = out
            .entry("stream_options")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(invalid)?;
        opts.insert("include_usage".into(), json!(true));
    }
    if let Some(reasoning) = top.get("reasoning").filter(|v| !v.is_null()) {
        super::fields(reasoning, "effort summary generate_summary").ok_or(UNSUPPORTED)?;
        let ro = reasoning.as_object().ok_or_else(invalid)?;
        if ro
            .get("summary")
            .is_some_and(|v| !v.is_null() && v != "auto" && v != "none")
        {
            return Err(UNSUPPORTED);
        }
        if let Some(effort) = ro.get("effort").and_then(V::as_str) {
            if out.contains_key("reasoning_effort") {
                return Err((
                    "unsupported_responses_field",
                    "reasoning and reasoning_effort were both supplied",
                ));
            }
            out.insert("reasoning_effort".into(), json!(effort));
        }
        if non_null(ro.get("generate_summary"))
            && ro.get("generate_summary") != Some(&json!("auto"))
        {
            return Err(UNSUPPORTED);
        }
    }
    if let Some(text) = top.get("text").filter(|v| !v.is_null()) {
        let to = text.as_object().ok_or_else(invalid)?;
        if let Some(verbosity) = to.get("verbosity").and_then(V::as_str) {
            out.entry("verbosity").or_insert_with(|| json!(verbosity));
        }
        if let Some(format) = to.get("format").filter(|v| !v.is_null()) {
            let mapped = format_to_chat(format)?;
            if out.contains_key("response_format") {
                return Err((
                    "unsupported_responses_field",
                    "text.format and response_format were both supplied",
                ));
            }
            out.insert("response_format".into(), mapped);
        }
    }
    if let Some(max) = top.get("max_output_tokens").filter(|v| !v.is_null()) {
        if max.as_u64().is_none_or(|n| n == 0) {
            return Err(invalid());
        }
        if !out.contains_key("max_tokens") && !out.contains_key("max_completion_tokens") {
            out.insert("max_completion_tokens".into(), max.clone());
        }
    }
    if let Some(tools) = top.get("tools").filter(|v| !v.is_null()) {
        let mapped = tools_to_chat(tools)?;
        if !mapped.is_empty() {
            out.insert("tools".into(), V::Array(mapped));
        }
        if let Some(choice) = top.get("tool_choice").filter(|v| !v.is_null()) {
            out.insert("tool_choice".into(), choice_to_chat(choice)?);
        }
    } else if non_null(top.get("tool_choice")) {
        return Err(("unsupported_responses_tool", "tool_choice requires tools"));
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
    out.insert(
        "messages".into(),
        V::Array(messages(
            top.get("instructions"),
            top.get("input"),
            history_items,
        )?),
    );
    Ok(V::Object(out))
}

/// Converts a Chat Completions JSON response to a Responses response.
pub fn chat_to_responses_json(v: &V, previous_response_id: Option<&str>) -> Option<Bytes> {
    if v.get("error").is_some_and(|x| !x.is_null()) {
        return None;
    }
    let [choice] = v.get("choices")?.as_array()?.as_slice() else {
        return None;
    };
    let msg = choice.get("message")?;
    let _upstream_id = v.get("id")?.as_str().filter(|s| !s.is_empty())?;
    let id = next_response_id();
    let model = v.get("model")?.as_str()?.to_owned();
    let mut output = Vec::new();
    if let Some(r) = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
    {
        output.push(json!({"type":"reasoning","id":format!("{id}_reasoning"),"summary":[{"type":"summary_text","text":r}]}));
    }
    if let Some(text) = msg.get("content").and_then(V::as_str) {
        output.push(json!({"type":"message","id":format!("{id}_message"),"role":"assistant","content":[{"type":"output_text","text":text,"annotations":[]}]}));
    }
    if let Some(calls) = msg.get("tool_calls").and_then(V::as_array) {
        for call in calls {
            let f = call.get("function")?;
            output.push(json!({"type":"function_call","id":call.get("id")?.as_str()?,"call_id":call.get("id")?.as_str()? ,"name":f.get("name")?.as_str()?,"arguments":f.get("arguments")?.as_str()? ,"status":"completed"}));
        }
    }
    if output.is_empty() {
        return None;
    }
    let finish = choice.get("finish_reason")?.as_str()?;
    let (status, incomplete) = finish_status(finish)?;
    let mut resp = json!({"id":id,"object":"response","previous_response_id":previous_response_id,"model":model,"status":status,"output":output});
    if let Some(reason) = incomplete {
        resp["incomplete_details"] = json!({"reason":reason});
    }
    if let Some(u) = v.get("usage").filter(|x| !x.is_null()) {
        resp["usage"] = response_usage(u)?;
    }
    Some(resp.to_string().into())
}

/// The Responses status, and why it is incomplete, of a Chat finish reason.
fn finish_status(finish: &str) -> Option<(&'static str, Option<&'static str>)> {
    match finish {
        "stop" | "tool_calls" => Some(("completed", None)),
        "length" => Some(("incomplete", Some("max_output_tokens"))),
        "content_filter" => Some(("incomplete", Some("content_filter"))),
        _ => None,
    }
}

fn response_usage(usage: &V) -> Option<V> {
    let input = usage["prompt_tokens"].as_u64()?;
    let output = usage["completion_tokens"].as_u64()?;
    let mut converted = json!({"input_tokens":input, "output_tokens":output,
        "total_tokens":input.checked_add(output)?});
    if let Some(n) = usage
        .pointer("/prompt_tokens_details/cached_tokens")
        .and_then(V::as_u64)
    {
        converted["input_tokens_details"] = json!({"cached_tokens":n});
    }
    if let Some(n) = usage
        .pointer("/completion_tokens_details/reasoning_tokens")
        .and_then(V::as_u64)
    {
        converted["output_tokens_details"] = json!({"reasoning_tokens":n});
    }
    Some(converted)
}

#[derive(Default)]
struct ChatResponsesEvents {
    previous_response_id: Option<String>,
    seq: u64,
    id: String,
    model: String,
    // Keep arrival order independent of Chat tool indices, even for parallel calls.
    items: Vec<V>,
    message: Option<usize>,
    reasoning: Option<usize>,
    tools: std::collections::BTreeMap<u64, usize>,
    bytes: usize,
    usage: Option<V>,
    finish: Option<String>,
    completed_response: Option<V>,
    done: bool,
}

impl ChatResponsesEvents {
    fn event(&mut self, typ: &str, mut body: V, out: &mut String) {
        body["type"] = json!(typ);
        body["sequence_number"] = json!(self.seq);
        self.seq += 1;
        out.push_str(&format!("event: {typ}\ndata: {body}\n\n"));
    }
    fn add(&mut self, item: V, out: &mut String) -> usize {
        let index = self.items.len();
        self.event(
            "response.output_item.added",
            json!({"output_index":index,"item":item}),
            out,
        );
        self.items.push(item);
        index
    }
    fn push(&mut self, raw: &[u8]) -> Option<String> {
        if self.done {
            return None;
        }
        let data = extract_sse_data(raw)?;
        if data.is_empty() {
            return Some(String::new());
        }
        if data.trim() == "[DONE]" {
            return self.finish();
        }
        let v: V = serde_json::from_str(&data).ok()?;
        if !v["error"].is_null() {
            return None;
        }
        if !v["usage"].is_null() {
            self.usage = Some(response_usage(&v["usage"])?);
        }
        let choices = v["choices"].as_array()?;
        if choices.is_empty() {
            return Some(String::new());
        }
        if choices.len() != 1 || self.finish.is_some() {
            return None;
        }
        let choice = &choices[0];
        let delta = choice.get("delta")?;
        let mut out = String::new();
        if self.id.is_empty() {
            let _upstream_id = v["id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 512)?;
            self.id = next_response_id();
            self.model = v["model"].as_str()?.to_owned();
            self.event("response.created",json!({"response":{"id":self.id,"object":"response","previous_response_id":self.previous_response_id,"model":self.model,"status":"in_progress","output":[]}}),&mut out);
        }
        if let Some(r) = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str())
            .filter(|s| !s.is_empty())
        {
            let index = match self.reasoning {
                Some(i) => i,
                None => {
                    let i=self.add(json!({"type":"reasoning","id":format!("{}_reasoning",self.id),"summary":[]}),&mut out);
                    self.reasoning = Some(i);
                    self.items[i]["summary"] = json!([{"type":"summary_text","text":""}]);
                    self.event("response.reasoning_summary_part.added",json!({"output_index":i,"item_id":self.items[i]["id"],"summary_index":0,"part":self.items[i]["summary"][0]}),&mut out);
                    i
                }
            };
            self.append(index, "/summary/0/text", r)?;
            self.event("response.reasoning_summary_text.delta",json!({"output_index":index,"item_id":self.items[index]["id"],"summary_index":0,"delta":r}),&mut out);
        }
        if let Some(t) = delta["content"].as_str().filter(|s| !s.is_empty()) {
            let index = match self.message {
                Some(i) => i,
                None => {
                    let i=self.add(json!({"type":"message","id":format!("{}_message",self.id),"role":"assistant","status":"in_progress","content":[]}),&mut out);
                    self.message = Some(i);
                    self.items[i]["content"] =
                        json!([{"type":"output_text","text":"","annotations":[]}]);
                    self.event("response.content_part.added",json!({"output_index":i,"item_id":self.items[i]["id"],"content_index":0,"part":self.items[i]["content"][0]}),&mut out);
                    i
                }
            };
            self.append(index, "/content/0/text", t)?;
            self.event("response.output_text.delta",json!({"output_index":index,"content_index":0,"item_id":self.items[index]["id"],"delta":t}),&mut out);
        }
        if let Some(calls) = delta.get("tool_calls").filter(|v| !v.is_null()) {
            for call in calls.as_array()? {
                let idx = call["index"].as_u64().filter(|n| *n < 128)?;
                let f = call.get("function")?;
                let index = if let Some(&i) = self.tools.get(&idx) {
                    if call["id"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty() && self.items[i]["call_id"] != id)
                        || f["name"]
                            .as_str()
                            .is_some_and(|name| !name.is_empty() && self.items[i]["name"] != name)
                    {
                        return None;
                    }
                    i
                } else {
                    let id = call["id"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 512)?;
                    let name = f["name"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 512)?;
                    if self.items.iter().any(|item| item["id"] == id) {
                        return None;
                    }
                    let i=self.add(json!({"type":"function_call","id":id,"call_id":id,"name":name,"arguments":"","status":"in_progress"}),&mut out);
                    self.tools.insert(idx, i);
                    i
                };
                if let Some(args) = f["arguments"].as_str().filter(|s| !s.is_empty()) {
                    self.append(index, "/arguments", args)?;
                    self.event("response.function_call_arguments.delta",json!({"output_index":index,"item_id":self.items[index]["id"],"delta":args}),&mut out);
                }
            }
        }
        if !choice["finish_reason"].is_null() {
            self.finish = Some(choice["finish_reason"].as_str()?.to_owned());
        }
        Some(out)
    }
    fn append(&mut self, index: usize, path: &str, fragment: &str) -> Option<()> {
        self.bytes = self.bytes.checked_add(fragment.len())?;
        let V::String(text) = self.items.get_mut(index)?.pointer_mut(path)? else {
            return None;
        };
        if self.bytes > 4 * 1024 * 1024
            || (path == "/arguments" && text.len() + fragment.len() > 1024 * 1024)
        {
            return None;
        }
        text.push_str(fragment);
        Some(())
    }
    fn finish(&mut self) -> Option<String> {
        if self.done {
            return None;
        }
        let finish = self.finish.as_deref()?;
        if finish == "tool_calls" && self.tools.is_empty() {
            return None;
        }
        let (status, incomplete) = finish_status(finish)?;
        // A reasoning model can spend the whole output budget thinking, and
        // a filter can stop a turn before any text: both are real replies.
        // A turn said to be complete must have said something.
        if self.items.is_empty() && finish != "content_filter" {
            return None;
        }
        let mut out = String::new();
        for i in 0..self.items.len() {
            let id = self.items[i]["id"].clone();
            if self.message == Some(i) {
                self.items[i]["status"] = json!(status);
                self.event("response.output_text.done",json!({"output_index":i,"item_id":id,"content_index":0,"text":self.items[i]["content"][0]["text"]}),&mut out);
                self.event("response.content_part.done",json!({"output_index":i,"item_id":id,"content_index":0,"part":self.items[i]["content"][0]}),&mut out);
            } else if self.reasoning == Some(i) {
                self.event("response.reasoning_summary_text.done",json!({"output_index":i,"item_id":id,"summary_index":0,"text":self.items[i]["summary"][0]["text"]}),&mut out);
                self.event("response.reasoning_summary_part.done",json!({"output_index":i,"item_id":id,"summary_index":0,"part":self.items[i]["summary"][0]}),&mut out);
            } else {
                let args = self.items[i]["arguments"].as_str()?;
                if status == "completed" {
                    serde_json::from_str::<serde::de::IgnoredAny>(args).ok()?;
                }
                self.event(
                    "response.function_call_arguments.done",
                    json!({"output_index":i,"item_id":id,"arguments":args}),
                    &mut out,
                );
                self.items[i]["status"] = json!(status);
            }
            self.event(
                "response.output_item.done",
                json!({"output_index":i,"item":self.items[i]}),
                &mut out,
            );
        }
        let mut response = json!({"id":self.id,"object":"response","previous_response_id":self.previous_response_id,"model":self.model,"status":status,"output":self.items});
        if let Some(reason) = incomplete {
            response["incomplete_details"] = json!({"reason":reason});
        }
        if let Some(u) = self.usage.take() {
            response["usage"] = u;
        }
        self.completed_response = Some(response.clone());
        self.event(
            if status == "completed" {
                "response.completed"
            } else {
                "response.incomplete"
            },
            json!({"response":response}),
            &mut out,
        );
        self.done = true;
        Some(out)
    }
}

pub fn chat_to_responses_stream(
    input: impl Stream<Item = io::Result<Chunk>> + Send,
    previous_response_id: Option<String>,
) -> impl Stream<Item = io::Result<Chunk>> + Send {
    async_stream::stream! {
        pin_mut!(input);
        let mut state=ChatResponsesEvents{previous_response_id,..Default::default()};
        let mut upstream_err=None;
        loop {
            // A clean EOF can replace [DONE], but never an invalid frame or I/O error.
            // Use the same finalizer so trailing usage and tool checks are preserved.
            let (mut chunk, out) = match input.next().await {
                Some(Ok(chunk)) => {
                    let Some(out) = state.push(&chunk.bytes) else { break };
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
            chunk.bytes=out.into();
            if let Some(resp)=state.completed_response.take() {
                chunk.completed_response=Some(resp);
            }
            yield Ok(chunk);
            if state.done{return;}
        }
        yield Ok(Chunk::from(Bytes::from_static(b"event: error\ndata: {\"type\":\"error\",\"code\":\"upstream_stream_malformed\",\"message\":\"Magpie-Rust: incomplete Chat stream\"}\n\n")));
        yield Err(upstream_err.unwrap_or_else(||io::Error::other("incomplete Chat stream")));
    }
}

fn format_to_chat(v: &V) -> Result<V, BridgeReject> {
    let o = v.as_object().ok_or_else(invalid)?;
    match o.get("type").and_then(V::as_str) {
        Some("text") => Ok(json!({"type":"text"})),
        Some("json_object") => Ok(json!({"type":"json_object"})),
        Some("json_schema") => {
            let name = o
                .get("name")
                .and_then(V::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(invalid)?;
            let schema = o
                .get("schema")
                .filter(|v| v.is_object())
                .ok_or_else(invalid)?;
            let mut js = json!({"name":name,"schema":schema});
            for k in ["description", "strict"] {
                if let Some(x) = o.get(k).filter(|v| !v.is_null()) {
                    js[k] = x.clone();
                }
            }
            Ok(json!({"type":"json_schema", "json_schema":js}))
        }
        _ => Err(UNSUPPORTED),
    }
}

fn messages(
    instructions: Option<&V>,
    input: Option<&V>,
    history_items: Vec<V>,
) -> Result<Vec<V>, BridgeReject> {
    let mut out = Vec::new();
    if let Some(s) = instructions
        .and_then(V::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        out.push(json!({"role":"system","content":s}));
    }
    let input = input.ok_or_else(invalid)?;
    if history_items.is_empty()
        && let Some(s) = input.as_str()
    {
        if s.is_empty() {
            return Err(invalid());
        }
        out.push(json!({"role":"user","content":s}));
        return Ok(out);
    }
    let current_items = if let Some(s) = input.as_str() {
        if s.is_empty() {
            return Err(invalid());
        }
        vec![json!({"type": "message", "role": "user", "content": s})]
    } else {
        input
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(invalid)?
            .clone()
    };
    let history_len = history_items.len();
    let mut items = Vec::with_capacity(history_len + current_items.len());
    items.extend(history_items);
    items.extend(current_items);
    let mut reasoning = String::new();
    let mut assistant: Option<Map<String, V>> = None;
    let flush =
        |out: &mut Vec<V>, assistant: &mut Option<Map<String, V>>, reasoning: &mut String| {
            if let Some(mut m) = assistant.take() {
                if !reasoning.is_empty() {
                    m.insert(
                        "reasoning_content".into(),
                        V::String(std::mem::take(reasoning)),
                    );
                }
                out.push(V::Object(m));
            }
        };
    for (idx, item) in items.iter().enumerate() {
        let typ = item
            .get("type")
            .and_then(V::as_str)
            .or_else(|| item.get("role").map(|_| "message"))
            .ok_or(("unsupported_responses_field", "input item is missing type"))?;
        match typ {
            "message" => {
                let role = item.get("role").and_then(V::as_str).unwrap_or("user");
                if !matches!(role, "user" | "developer" | "system" | "assistant") {
                    return Err(invalid());
                }
                if role == "assistant" {
                    flush(&mut out, &mut assistant, &mut reasoning);
                    let mut m = Map::new();
                    m.insert("role".into(), json!(role));
                    m.insert(
                        "content".into(),
                        V::String(content_text(item.get("content")).ok_or_else(invalid)?),
                    );
                    assistant = Some(m);
                } else {
                    flush(&mut out, &mut assistant, &mut reasoning);
                    out.push(json!({"role":role,"content":content_parts(item.get("content"))?}));
                }
            }
            "reasoning" => {
                let text = reasoning_text(item);
                if !text.is_empty() {
                    if !reasoning.is_empty() {
                        reasoning.push_str("\n\n");
                    }
                    reasoning.push_str(&text);
                }
            }
            "function_call" | "custom_tool_call" => {
                let id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                let name = item
                    .get("name")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                let args = if typ == "function_call" {
                    item.get("arguments")
                        .and_then(V::as_str)
                        .ok_or_else(invalid)?
                        .to_owned()
                } else {
                    json!({"input":item.get("input").and_then(V::as_str).unwrap_or("")}).to_string()
                };
                let m = assistant.get_or_insert_with(|| {
                    let mut m = Map::new();
                    m.insert("role".into(), json!("assistant"));
                    m.insert("content".into(), json!(null));
                    m
                });
                let calls = m
                    .entry("tool_calls")
                    .or_insert_with(|| V::Array(Vec::new()))
                    .as_array_mut()
                    .ok_or_else(invalid)?;
                calls.push(
                    json!({"id":id,"type":"function","function":{"name":name,"arguments":args}}),
                );
            }
            "function_call_output" | "custom_tool_call_output" => {
                flush(&mut out, &mut assistant, &mut reasoning);
                let id = item
                    .get("call_id")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(invalid)?;
                out.push(json!({"role":"tool","tool_call_id":id,"content":content_parts(item.get("output"))?}));
            }
            "web_search_call" if idx < history_len => {
                // Prior turns recorded from native Responses or Messages may
                // contain web_search_call items; degrade safely when replaying.
            }
            "item_reference" => {
                return Err((
                    "unsupported_stateful_responses",
                    "item_reference is stateful and cannot be represented by Chat Completions",
                ));
            }
            _ => {
                return Err((
                    "unsupported_responses_field",
                    "input item cannot be represented by Chat Completions",
                ));
            }
        }
        if idx + 1 == items.len() {
            flush(&mut out, &mut assistant, &mut reasoning);
        }
    }
    Ok(out)
}

fn reasoning_text(item: &V) -> String {
    if let Some(s) = item.get("content").and_then(V::as_str) {
        return s.to_owned();
    }
    item.get("summary")
        .and_then(V::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.get("text").and_then(V::as_str))
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
}
fn content_text(v: Option<&V>) -> Option<String> {
    let parts = content_parts(v).ok()?;
    if let Some(text) = parts.as_str() {
        return Some(text.to_owned());
    }
    parts
        .as_array()?
        .iter()
        .map(|part| part.get("text")?.as_str())
        .collect::<Option<String>>()
}
fn content_parts(v: Option<&V>) -> Result<V, BridgeReject> {
    let v = v.ok_or_else(invalid)?;
    if v.is_string() {
        return Ok(v.clone());
    }
    let arr = v.as_array().ok_or_else(invalid)?;
    let mut out = Vec::new();
    for p in arr {
        match p.get("type").and_then(V::as_str) {
            Some("input_text" | "output_text" | "text") => out.push(json!({"type":"text","text":p.get("text").and_then(V::as_str).ok_or_else(invalid)?})),
            Some("input_image") => { let url = p.get("image_url").and_then(V::as_str).or_else(|| p.get("image_url").and_then(|x| x.get("url")).and_then(V::as_str)).ok_or(("unsupported_responses_content", "input_image requires a URL or data URL"))?; let mut image=json!({"url":url}); if let Some(d)=p.get("detail").filter(|v| !v.is_null()) { image["detail"]=d.clone(); } out.push(json!({"type":"image_url","image_url":image})); }
            Some("input_file") => { let data = p.get("file_data").and_then(V::as_str).ok_or(("unsupported_responses_content", "input_file requires file_data for Chat Completions"))?; out.push(json!({"type":"file","file":{"file_data":data,"filename":p.get("filename").and_then(V::as_str).unwrap_or("file")}})); }
            _ => return Err(("unsupported_responses_content", "content part cannot be represented by Chat Completions")),
        }
    }
    Ok(V::Array(out))
}

fn tools_to_chat(v: &V) -> Result<Vec<V>, BridgeReject> {
    let arr = v.as_array().ok_or_else(invalid)?;
    let mut out = Vec::new();
    let mut flat = Vec::new();
    for tool in arr {
        if tool["type"] == "namespace" {
            super::fields(tool, "type name description tools").ok_or(UNSUPPORTED)?;
            let children = tool["tools"].as_array().ok_or_else(invalid)?;
            if children.iter().any(|child| child["type"] != "function") {
                return Err(UNSUPPORTED);
            }
            flat.extend(children);
        } else {
            flat.push(tool);
        }
    }
    let mut names = std::collections::HashSet::new();
    for t in flat {
        let name = t
            .get("name")
            .or_else(|| t.pointer("/function/name"))
            .and_then(V::as_str)
            .filter(|name| !name.is_empty())
            .ok_or_else(invalid)?;
        if !names.insert(name) {
            return Err((
                "unsupported_responses_tool",
                "ambiguous tool name across namespaces",
            ));
        }
        let typ = t.get("type").and_then(V::as_str).ok_or_else(invalid)?;
        match typ {
            "custom" => out.push(t.clone()),
            "function" => {
                if t.get("function").is_some() {
                    out.push(t.clone());
                } else {
                    let mut f =
                        json!({"name":t.get("name").and_then(V::as_str).ok_or_else(invalid)?});
                    for k in ["description", "parameters", "strict"] {
                        if let Some(x) = t.get(k).filter(|v| !v.is_null()) {
                            f[k] = x.clone();
                        }
                    }
                    out.push(json!({"type":"function","function":f}));
                }
            }
            _ => {
                return Err((
                    "unsupported_responses_tool",
                    "Responses tool is executed by the Responses API and has no Chat equivalent",
                ));
            }
        }
    }
    Ok(out)
}
fn choice_to_chat(v: &V) -> Result<V, BridgeReject> {
    if v.is_string() {
        return Ok(v.clone());
    }
    let o = v.as_object().ok_or_else(invalid)?;
    match o.get("type").and_then(V::as_str) {
        Some("function") if o.get("function").is_some() => Ok(v.clone()),
        Some("function") => Ok(
            json!({"type":"function","function":{"name":o.get("name").and_then(V::as_str).ok_or_else(invalid)?}}),
        ),
        Some("custom") => Ok(v.clone()),
        _ => Err(("unsupported_responses_tool", "unsupported tool_choice mode")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(state: &mut ChatResponsesEvents, delta: V, finish: V) -> Option<String> {
        let data = json!({"id":"reply","model":"mock","choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        state.push(format!("data: {data}\n\n").as_bytes())
    }
    #[test]
    fn parallel_tool_fragments_and_late_usage_produce_one_complete_response() {
        let mut state = ChatResponsesEvents::default();
        let mut all = frame(&mut state, json!({"reasoning_content":"part"}), V::Null).unwrap();
        all += &frame(&mut state, json!({"reasoning_content":" two"}), V::Null).unwrap();
        all += &frame(
            &mut state,
            json!({"tool_calls":[
                {"index":0,"id":"first","function":{"name":"left","arguments":"{\"x\":"}},
                {"index":1,"id":"second","function":{"name":"right","arguments":"{\"y\":"}}
            ]}),
            V::Null,
        )
        .unwrap();
        all += &frame(
            &mut state,
            json!({"tool_calls":[
                {"index":1,"function":{"arguments":"2}"}},
                {"index":0,"id":"first","function":{"name":"left","arguments":"1}"}}
            ]}),
            json!("tool_calls"),
        )
        .unwrap();
        assert!(!state.done);
        let tail = json!({"choices":[],"usage":{"prompt_tokens":9,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":5}}});
        all += &state.push(format!("data: {tail}\n\n").as_bytes()).unwrap();
        all += &state.push(b"data: [DONE]\n\n").unwrap();
        assert!(state.push(b"data: [DONE]\n\n").is_none());
        let frames: Vec<V> = all
            .lines()
            .filter_map(|s| s.strip_prefix("data: "))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        for (i, e) in frames.iter().enumerate() {
            assert_eq!(e["sequence_number"], i);
        }
        assert_eq!(
            frames
                .iter()
                .filter(|f| f["type"] == "response.output_item.added")
                .count(),
            3
        );
        let response = &frames.last().unwrap()["response"];
        assert_eq!(response["usage"]["total_tokens"], 11);
        assert_eq!(
            response["usage"]["input_tokens_details"]["cached_tokens"],
            5
        );
        assert_eq!(response["output"][0]["summary"][0]["text"], "part two");
        assert_eq!(response["output"][1]["call_id"], "first");
        assert_eq!(response["output"][1]["arguments"], "{\"x\":1}");
        assert_eq!(response["output"][2]["call_id"], "second");
        assert_eq!(response["output"][2]["arguments"], "{\"y\":2}");
    }
    #[tokio::test]
    async fn truncated_chat_is_not_a_completed_response() {
        let bytes=Bytes::from_static(b"data: {\"id\":\"c\",\"model\":\"m\",\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":null}]}\n\n");
        let input = futures_util::stream::iter([Ok(Chunk::from(bytes))]);
        let result = chat_to_responses_stream(input, None)
            .collect::<Vec<_>>()
            .await;
        assert!(result.last().unwrap().is_err());
        assert!(
            result
                .iter()
                .flatten()
                .all(|c| !String::from_utf8_lossy(&c.bytes).contains("response.completed"))
        );
    }
    #[test]
    fn converts_messages_reasoning_tools_and_limits() {
        let v = json!({"model":"m","instructions":"be terse","reasoning":{"effort":"high"},"max_output_tokens":42,"tools":[{"type":"function","name":"weather","description":"d","parameters":{"type":"object"}}],"input":[{"type":"reasoning","summary":[{"text":"plan"}]},{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]},{"type":"function_call","call_id":"c","name":"weather","arguments":"{}"},{"type":"function_call_output","call_id":"c","output":"ok"}]});
        let o = responses_to_chat_request(&v).unwrap();
        assert_eq!(o["messages"][0]["role"], "system");
        assert_eq!(o["messages"][2]["reasoning_content"], "plan");
        assert_eq!(o["messages"][2]["tool_calls"][0]["id"], "c");
        assert_eq!(o["max_completion_tokens"], 42);
    }
    #[test]
    fn rejects_unrepresentable_items_and_stored_conversation() {
        assert_eq!(
            responses_to_chat_request(&json!({"model":"m","input":[{"type":"web_search_call"}]}))
                .unwrap_err()
                .0,
            "unsupported_responses_field"
        );
        assert_eq!(
            responses_to_chat_request(&json!({"model":"m","previous_response_id":"r","input":"x"}))
                .unwrap_err()
                .0,
            "unsupported_stateful_responses"
        );
        assert_eq!(
            responses_to_chat_request(&json!({"model":"m","conversation":"c1","input":"x"}))
                .unwrap_err()
                .0,
            "unsupported_stateful_responses"
        );
        assert_eq!(
            responses_to_chat_request(&json!({"model":"m","store":true,"input":"x"}))
                .unwrap_err()
                .0,
            "unsupported_stateful_responses"
        );
        assert_eq!(
            responses_to_chat_request(&json!({"model":"m","background":true,"input":"x"}))
                .unwrap_err()
                .0,
            "unsupported_stateful_responses"
        );
        assert_eq!(
            responses_to_chat_request(
                &json!({"model":"m","input":[{"type":"item_reference","id":"item_1"}]})
            )
            .unwrap_err()
            .0,
            "unsupported_stateful_responses"
        );
    }

    #[test]
    fn stateful_previous_response_id_branching_tools_and_cache_retention() {
        use crate::sessions::{SessionConfig, SessionStore, capture_request_turn_from_value};

        let store = SessionStore::open(SessionConfig::default());
        let turn1_req = json!({
            "model": "m",
            "instructions": "be concise",
            "input": "check SF weather",
            "store": true,
            "prompt_cache_key": "ck-1",
            "prompt_cache_retention": "24h"
        });
        let mut reader = store.reader();
        let chat1 = responses_to_chat_request_with_sessions(&turn1_req, Some(&mut reader)).unwrap();
        assert_eq!(chat1["prompt_cache_key"], "ck-1");
        assert!(chat1.get("prompt_cache_retention").is_none());
        assert!(chat1.get("store").is_none());
        assert_eq!(chat1["messages"][0]["role"], "system");
        assert_eq!(chat1["messages"][1]["content"], "check SF weather");

        let mut turn1 = capture_request_turn_from_value(&turn1_req).unwrap();
        reader.attach(&mut turn1);
        store.record_response(
            &turn1,
            &json!({
                "id": "resp_1",
                "object": "response",
                "status": "completed",
                "output": [
                    {"type": "reasoning", "id": "resp_1_reasoning", "summary": [{"type": "summary_text", "text": "call weather"}]},
                    {"type": "message", "id": "resp_1_message", "role": "assistant", "content": [{"type": "output_text", "text": "checking", "annotations": []}]},
                    {"type": "function_call", "id": "call_1", "call_id": "call_1", "name": "weather", "arguments": "{\"city\":\"SF\"}", "status": "completed"}
                ]
            }),
        );

        let turn2a_req = json!({
            "model": "m",
            "previous_response_id": "resp_1",
            "prompt_cache_retention": "in_memory",
            "input": [{"type": "function_call_output", "call_id": "call_1", "output": "72F sunny"}]
        });
        let mut reader = store.reader();
        let chat2a =
            responses_to_chat_request_with_sessions(&turn2a_req, Some(&mut reader)).unwrap();
        assert!(chat2a.get("prompt_cache_retention").is_none());
        assert_eq!(chat2a["messages"].as_array().unwrap().len(), 3);
        assert_eq!(chat2a["messages"][1]["role"], "assistant");
        assert_eq!(chat2a["messages"][1]["content"], "checking");
        assert_eq!(chat2a["messages"][1]["reasoning_content"], "call weather");
        assert_eq!(chat2a["messages"][1]["tool_calls"][0]["id"], "call_1");
        assert_eq!(chat2a["messages"][2]["role"], "tool");
        assert_eq!(chat2a["messages"][2]["tool_call_id"], "call_1");
        assert_eq!(chat2a["messages"][2]["content"], "72F sunny");
        let mut turn2a = capture_request_turn_from_value(&turn2a_req).unwrap();
        reader.attach(&mut turn2a);
        store.record_response(
            &turn2a,
            &json!({
                "id": "resp_2a",
                "object": "response",
                "status": "completed",
                "output": [{"type": "message", "id": "m2a", "role": "assistant", "content": [{"type": "output_text", "text": "SF is 72F", "annotations": []}]}]
            }),
        );

        let turn2b_req = json!({
            "model": "m",
            "previous_response_id": "resp_1",
            "input": "actually skip weather"
        });
        let mut reader = store.reader();
        let chat2b =
            responses_to_chat_request_with_sessions(&turn2b_req, Some(&mut reader)).unwrap();
        let serialized_2b = chat2b["messages"].to_string();
        assert!(serialized_2b.contains("check SF weather"));
        assert!(serialized_2b.contains("actually skip weather"));
        assert!(!serialized_2b.contains("72F sunny"));
        let mut turn2b = capture_request_turn_from_value(&turn2b_req).unwrap();
        reader.attach(&mut turn2b);
        store.record_response(
            &turn2b,
            &json!({
                "id": "resp_2b",
                "object": "response",
                "status": "completed",
                "output": [{"type": "message", "id": "m2b", "role": "assistant", "content": [{"type": "output_text", "text": "okay skipped", "annotations": []}]}]
            }),
        );

        let mut reader = store.reader();
        let chat3a = responses_to_chat_request_with_sessions(
            &json!({"model": "m", "previous_response_id": "resp_2a", "input": "jacket?"}),
            Some(&mut reader),
        )
        .unwrap();
        assert!(chat3a["messages"].to_string().contains("SF is 72F"));
        assert!(!chat3a["messages"].to_string().contains("okay skipped"));

        let mut reader = store.reader();
        let chat3b = responses_to_chat_request_with_sessions(
            &json!({"model": "m", "previous_response_id": "resp_2b", "input": "next?"}),
            Some(&mut reader),
        )
        .unwrap();
        assert!(chat3b["messages"].to_string().contains("okay skipped"));
        assert!(!chat3b["messages"].to_string().contains("SF is 72F"));
    }

    #[test]
    fn stateful_conversation_and_error_contracts() {
        use crate::sessions::{SessionConfig, SessionStore, capture_request_turn_from_value};

        let store = SessionStore::open(SessionConfig {
            max_entry_bytes: 512,
            max_bytes: 12_000,
            ..SessionConfig::default()
        });

        let c1_req = json!({"model": "m", "conversation": "conv_1", "input": "hello"});
        let mut reader = store.reader();
        let c1 = responses_to_chat_request_with_sessions(&c1_req, Some(&mut reader)).unwrap();
        assert_eq!(c1["messages"].as_array().unwrap().len(), 1);
        let mut t1 = capture_request_turn_from_value(&c1_req).unwrap();
        reader.attach(&mut t1);
        store.record_response(
            &t1,
            &json!({"id": "rc1", "object": "response", "status": "completed", "output": [{"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "world"}]}]}),
        );

        let mut reader = store.reader();
        let c2 = responses_to_chat_request_with_sessions(
            &json!({"model": "m", "conversation": {"id": "conv_1"}, "input": "again"}),
            Some(&mut reader),
        )
        .unwrap();
        assert!(c2["messages"].to_string().contains("world"));
        assert!(c2["messages"].to_string().contains("again"));

        let mut reader = store.reader();
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "previous_response_id": "rc1", "conversation": "conv_1", "input": "x"}),
                Some(&mut reader),
            )
            .unwrap_err()
            .0,
            "invalid_responses_request"
        );
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "prompt_cache_retention": 123, "input": "x"}),
                Some(&mut store.reader()),
            )
            .unwrap_err()
            .0,
            "invalid_responses_request"
        );
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "previous_response_id": "missing", "input": "x"}),
                Some(&mut store.reader()),
            )
            .unwrap_err()
            .0,
            "unsupported_stateful_responses"
        );

        let nostore_req = json!({"model": "m", "store": false, "input": "ephemeral"});
        let nostore_turn = capture_request_turn_from_value(&nostore_req).unwrap();
        store.record_response(
            &nostore_turn,
            &json!({"id": "r_nostore", "object": "response", "status": "completed", "output": []}),
        );
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "previous_response_id": "r_nostore", "input": "x"}),
                Some(&mut store.reader()),
            )
            .unwrap_err()
            .0,
            "unsupported_stateful_responses"
        );

        let big_req = json!({"model": "m", "input": "a".repeat(600)});
        let big_turn = capture_request_turn_from_value(&big_req).unwrap();
        store.record_response(
            &big_turn,
            &json!({"id": "r_big", "object": "response", "status": "completed", "output": []}),
        );
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "previous_response_id": "r_big", "input": "x"}),
                Some(&mut store.reader()),
            )
            .unwrap_err()
            .0,
            "session_history_too_large"
        );

        for id in ["r_ev1", "r_ev2", "r_ev3", "r_ev4", "r_ev5"] {
            let req = json!({"model": "m", "input": "b".repeat(120)});
            let turn = capture_request_turn_from_value(&req).unwrap();
            store.record_response(
                &turn,
                &json!({"id": id, "object": "response", "status": "completed", "output": []}),
            );
        }
        assert_eq!(
            responses_to_chat_request_with_sessions(
                &json!({"model": "m", "previous_response_id": "r_ev1", "input": "x"}),
                Some(&mut store.reader()),
            )
            .unwrap_err()
            .0,
            "session_history_evicted"
        );
    }

    #[tokio::test]
    async fn chat_to_responses_stream_attaches_completed_response() {
        let make_chunks = || {
            let frames = [
                json!({"id":"chat_s1","model":"m","choices":[{"index":0,"delta":{"content":"hello"},"finish_reason":null}]}),
                json!({"id":"chat_s1","model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
                json!({"id":"chat_s1","model":"m","choices":[],"usage":{"prompt_tokens":4,"completion_tokens":1}}),
            ];
            let mut chunks: Vec<io::Result<Chunk>> = frames
                .into_iter()
                .map(|f| Ok(Chunk::from(Bytes::from(format!("data: {f}\n\n")))))
                .collect();
            chunks.push(Ok(Chunk::from(Bytes::from_static(b"data: [DONE]\n\n"))));
            chunks
        };
        let out1 = chat_to_responses_stream(futures_util::stream::iter(make_chunks()), None)
            .collect::<Vec<_>>()
            .await;
        let mut eof = make_chunks();
        eof.pop(); // Usage follows the last choice, without [DONE].
        let out2 = chat_to_responses_stream(futures_util::stream::iter(eof), None)
            .collect::<Vec<_>>()
            .await;
        assert!(out1.iter().all(Result::is_ok));
        assert!(out2.iter().all(Result::is_ok));
        let all_sse: String = out1
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .map(|c| String::from_utf8_lossy(&c.bytes))
            .collect();
        let created = all_sse
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .map(|s| serde_json::from_str::<V>(s).unwrap())
            .find(|e| e["type"] == "response.created")
            .unwrap();
        let completed1 = out1
            .iter()
            .filter_map(|r| r.as_ref().ok()?.completed_response.as_ref())
            .collect::<Vec<_>>();
        let completed2 = out2
            .iter()
            .filter_map(|r| r.as_ref().ok()?.completed_response.as_ref())
            .collect::<Vec<_>>();
        assert_eq!(completed1.len(), 1);
        assert_eq!(completed2.len(), 1);
        let id1 = completed1[0]["id"].as_str().unwrap();
        let id2 = completed2[0]["id"].as_str().unwrap();
        assert!(id1.starts_with("resp_"));
        assert!(id2.starts_with("resp_"));
        assert_ne!(id1, "chat_s1");
        assert_ne!(id1, id2);
        assert_eq!(created["response"]["id"], id1);
        assert_eq!(completed1[0]["object"], "response");
        assert_eq!(completed1[0]["status"], "completed");
        assert_eq!(completed1[0]["output"][0]["content"][0]["text"], "hello");
    }
    #[test]
    fn rejects_ambiguous_namespace_tools_and_unknown_options() {
        let function = json!({"type":"function","name":"lookup"});
        let namespace = json!({"type":"namespace","name":"local","tools":[function]});
        for request in [
            json!({"model":"m","input":"ask","tools":[function,namespace]}),
            json!({"model":"m","input":"ask","unknown_setting":true}),
            json!({"model":"m","input":"ask","include":["other"]}),
        ] {
            assert!(responses_to_chat_request(&request).is_err());
        }
    }

    #[test]
    fn converts_schema_and_media() {
        let o=responses_to_chat_request(&json!({"model":"m","text":{"format":{"type":"json_schema","name":"x","schema":{}}},"input":[{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,AA=="},{"type":"input_file","file_data":"data:text/plain;base64,AA==","filename":"a.txt"}]}]})).unwrap();
        assert_eq!(o["response_format"]["type"], "json_schema");
        assert_eq!(o["messages"][0]["content"][0]["type"], "image_url");
    }
    #[test]
    fn converts_chat_receipt_with_usage_and_tool() {
        let chat = json!({"id":"c","model":"m","choices":[{"message":{"role":"assistant","content":"ok","tool_calls":[{"id":"call","type":"function","function":{"name":"f","arguments":"{}"}}]},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":3,"completion_tokens":2}});
        let out: V = serde_json::from_slice(&chat_to_responses_json(&chat, None).unwrap()).unwrap();
        let out2: V =
            serde_json::from_slice(&chat_to_responses_json(&chat, None).unwrap()).unwrap();
        assert!(out["id"].as_str().unwrap().starts_with("resp_"));
        assert_ne!(out["id"], "c");
        assert_ne!(out["id"], out2["id"]);
        assert_eq!(out["status"], "completed");
        assert_eq!(out["usage"]["input_tokens"], 3);
        assert_eq!(out["output"][1]["type"], "function_call");
        assert_eq!(out["output"][1]["call_id"], "call");
    }
}

#[cfg(test)]
mod chat_stream_endings {
    use super::*;
    use futures_util::StreamExt;

    async fn run(frames: &[V], done: bool) -> (Vec<V>, Option<V>, bool) {
        let mut chunks: Vec<io::Result<Chunk>> = frames
            .iter()
            .map(|f| Ok(Chunk::from(Bytes::from(format!("data: {f}\n\n")))))
            .collect();
        if done {
            chunks.push(Ok(Chunk::from(Bytes::from_static(b"data: [DONE]\n\n"))));
        }
        let out = chat_to_responses_stream(futures_util::stream::iter(chunks), None)
            .collect::<Vec<_>>()
            .await;
        let failed = out.iter().any(Result::is_err);
        let completed = out
            .iter()
            .filter_map(|r| r.as_ref().ok()?.completed_response.clone())
            .next();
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
        (events, completed, failed)
    }

    fn frame(delta: V, finish: V) -> V {
        json!({"id":"c1","model":"m","choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    }

    #[tokio::test]
    async fn done_completes_and_is_stored() {
        let frames = [
            frame(json!({"content":"hi"}), V::Null),
            frame(json!({}), json!("stop")),
            json!({"id":"c1","model":"m","choices":[],"usage":{"prompt_tokens":3,"completion_tokens":1}}),
        ];
        {
            let (events, completed, failed) = run(&frames, true).await;
            assert!(!failed);
            assert_eq!(events.last().unwrap()["type"], "response.completed");
            let completed = completed.expect("session capture gets the response");
            assert_eq!(completed["status"], "completed");
            assert_eq!(completed["usage"]["output_tokens"], 1);
        }
    }

    #[tokio::test]
    async fn an_unfinished_chat_stream_is_still_an_error() {
        let (events, completed, failed) =
            run(&[frame(json!({"content":"hi"}), V::Null)], false).await;
        assert!(failed && completed.is_none());
        assert_eq!(events.last().unwrap()["type"], "error");
    }

    #[tokio::test]
    async fn reasoning_only_and_filtered_turns_end_incomplete() {
        let (events, completed, failed) = run(
            &[
                frame(json!({"reasoning_content":"thinking"}), V::Null),
                frame(json!({}), json!("length")),
            ],
            true,
        )
        .await;
        assert!(!failed);
        assert_eq!(events.last().unwrap()["type"], "response.incomplete");
        let completed = completed.unwrap();
        assert_eq!(
            completed["incomplete_details"]["reason"],
            "max_output_tokens"
        );
        assert_eq!(completed["output"][0]["type"], "reasoning");

        let (events, completed, failed) = run(
            &[frame(json!({"role":"assistant"}), json!("content_filter"))],
            true,
        )
        .await;
        assert!(!failed);
        assert_eq!(events.last().unwrap()["type"], "response.incomplete");
        assert_eq!(
            completed.unwrap()["incomplete_details"]["reason"],
            "content_filter"
        );

        let whole = chat_to_responses_json(
            &json!({"id":"c1","model":"m","choices":[{"index":0,"message":{"content":"part"},"finish_reason":"content_filter"}]}),
            None,
        )
        .unwrap();
        let whole: V = serde_json::from_slice(&whole).unwrap();
        assert_eq!(whole["status"], "incomplete");
        assert_eq!(whole["incomplete_details"]["reason"], "content_filter");

        // A reasoning-only stop completes, as the Chat-to-Messages bridge does.
        let (_, completed, failed) = run(
            &[
                frame(json!({"reasoning_content":"thinking"}), V::Null),
                frame(json!({}), json!("stop")),
            ],
            true,
        )
        .await;
        assert!(!failed && completed.is_some());
    }
}
