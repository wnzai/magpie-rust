//! Gemini GenerateContent API ingress bridge (`/v1beta/models/<model>:generateContent`
//! and `:streamGenerateContent`) translating to Anthropic Messages and OpenAI Chat Completions.

use std::io;

use axum::{
    Json,
    body::Bytes,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures_util::{Stream, StreamExt, pin_mut};
use serde_json::{Map, Value as V, json};

use crate::{bridge::BridgeReject, usage};

/// Parses a Gemini GenerateContent path, returning `(model_spec, is_streaming)`.
/// Accepts `/v1beta/models/<model>:streamGenerateContent` and `:generateContent`
/// (as well as `/v1/models/...`). `<model>` may include a provider or group prefix
/// such as `lumina/claude-opus-5-5` or `group/opus`.
pub fn parse_route(path: &str) -> Option<(String, bool)> {
    let rest = path
        .strip_prefix("/v1beta/models/")
        .or_else(|| path.strip_prefix("/v1/models/"))?;
    if let Some(model) = rest.strip_suffix(":streamGenerateContent")
        && !model.is_empty()
    {
        return Some((model.to_owned(), true));
    }
    if let Some(model) = rest.strip_suffix(":generateContent")
        && !model.is_empty()
    {
        return Some((model.to_owned(), false));
    }
    None
}

pub fn error_response(status: StatusCode) -> Response {
    let status_name = match status.as_u16() {
        400 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        429 => "RESOURCE_EXHAUSTED",
        504 => "DEADLINE_EXCEEDED",
        _ => "INTERNAL",
    };
    (
        status,
        [("x-should-retry", "false")],
        Json(json!({
            "error": {
                "code": status.as_u16(),
                "message": format!("Magpie-Rust: Gemini bridge upstream error (HTTP {})", status.as_u16()),
                "status": status_name,
            }
        })),
    )
        .into_response()
}

fn normalize_schema(val: &V) -> V {
    match val {
        V::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k == "type"
                    && let Some(s) = v.as_str()
                {
                    let lower = match s {
                        "OBJECT" => "object",
                        "STRING" => "string",
                        "NUMBER" => "number",
                        "INTEGER" => "integer",
                        "BOOLEAN" => "boolean",
                        "ARRAY" => "array",
                        "NULL" => "null",
                        other => other,
                    };
                    out.insert(k.clone(), json!(lower));
                } else {
                    out.insert(k.clone(), normalize_schema(v));
                }
            }
            V::Object(out)
        }
        V::Array(arr) => V::Array(arr.iter().map(normalize_schema).collect()),
        other => other.clone(),
    }
}

fn extract_system_text(obj: &Map<String, V>) -> Option<String> {
    let sys = obj
        .get("systemInstruction")
        .or_else(|| obj.get("system_instruction"))
        .filter(|v| !v.is_null())?;
    let parts = sys.get("parts")?.as_array()?;
    let joined: Vec<&str> = parts
        .iter()
        .filter(|p| p.get("thought").and_then(V::as_bool) != Some(true))
        .filter_map(|p| p.get("text").and_then(V::as_str))
        .filter(|s| !s.is_empty())
        .collect();
    (!joined.is_empty()).then(|| joined.join("\n\n"))
}

type PendingCalls = std::collections::HashMap<String, Vec<String>>;

const INVALID_TOOL_ORDER: BridgeReject = (
    "invalid_gemini_request",
    "function responses must immediately follow matching calls before other content",
);

// agy labels results as model parts. Only the result prefix belongs to the
// caller. Moving a later result ahead of text or a new call changes history.
fn upstream_turns(contents: &[V]) -> Result<Vec<(&'static str, &[V])>, BridgeReject> {
    let mut turns = Vec::new();
    for content in contents {
        let Some(parts) = content.get("parts").and_then(V::as_array) else {
            continue;
        };
        let model = content["role"] == "model";
        let mut results = 0;
        for (i, part) in parts.iter().enumerate() {
            let call = part
                .get("functionCall")
                .or_else(|| part.get("function_call"));
            if let Some(response) = function_response(part) {
                if i != results
                    || !response.is_object()
                    || part.get("text").is_some()
                    || part.get("inlineData").is_some()
                    || part.get("inline_data").is_some()
                    || call.is_some()
                    || part["thought"] == true
                    || (part.get("functionResponse").is_some()
                        && part.get("function_response").is_some())
                {
                    return Err(INVALID_TOOL_ORDER);
                }
                results += 1;
            } else if let Some(call) = call
                && (!model
                    || !call.is_object()
                    || part.get("text").is_some()
                    || part["thought"] == true)
            {
                return Err(INVALID_TOOL_ORDER);
            }
        }
        let (responses, rest) = parts.split_at(results);
        if !responses.is_empty() {
            turns.push(("user", responses));
        }
        if !rest.is_empty() {
            turns.push((if model { "assistant" } else { "user" }, rest));
        }
    }
    Ok(turns)
}

fn function_response(part: &V) -> Option<&V> {
    part.get("functionResponse")
        .or_else(|| part.get("function_response"))
}

fn take_result_id(
    pending: &mut PendingCalls,
    response: &Map<String, V>,
) -> Result<String, BridgeReject> {
    let name = response.get("name").and_then(V::as_str).unwrap_or("tool");
    let ids = pending.get_mut(name).ok_or(INVALID_TOOL_ORDER)?;
    let index = match response
        .get("id")
        .and_then(V::as_str)
        .filter(|id| !id.is_empty())
    {
        Some(id) => ids.iter().position(|v| v == id).ok_or(INVALID_TOOL_ORDER)?,
        None if !ids.is_empty() => 0,
        None => return Err(INVALID_TOOL_ORDER),
    };
    Ok(ids.remove(index))
}

fn push_anthropic_blocks(messages: &mut Vec<V>, role: &str, blocks: Vec<V>) {
    if blocks.is_empty() {
        return;
    }
    if let Some(last) = messages.last_mut()
        && last["role"].as_str() == Some(role)
        && let Some(arr) = last["content"].as_array_mut()
    {
        arr.extend(blocks);
        return;
    }
    messages.push(json!({"role": role, "content": blocks}));
}

/// Translates a Gemini GenerateContent request body into an Anthropic `/v1/messages` body.
pub fn to_anthropic_request(
    bytes: &Bytes,
    model: &str,
    streaming: bool,
) -> Result<Bytes, BridgeReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_gemini_request",
            "invalid Gemini generateContent JSON",
        )
    })?;
    to_anthropic_request_from_value(&v, model, streaming)
}

/// Translates an already-parsed Gemini GenerateContent JSON value into an Anthropic `/v1/messages` body.
pub fn to_anthropic_request_from_value(
    v: &V,
    model: &str,
    streaming: bool,
) -> Result<Bytes, BridgeReject> {
    let invalid = || {
        (
            "invalid_gemini_request",
            "invalid Gemini generateContent JSON",
        )
    };
    let obj = v.as_object().ok_or_else(invalid)?;

    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    let gen_cfg = obj
        .get("generationConfig")
        .or_else(|| obj.get("generation_config"))
        .and_then(V::as_object);
    let max_tokens = gen_cfg
        .and_then(|c| {
            c.get("maxOutputTokens")
                .or_else(|| c.get("max_output_tokens"))
        })
        .and_then(V::as_u64)
        .filter(|&n| n > 0)
        .unwrap_or(8192);
    out.insert("max_tokens".into(), json!(max_tokens));
    if streaming {
        out.insert("stream".into(), json!(true));
    }
    if let Some(cfg) = gen_cfg {
        if let Some(t) = cfg.get("temperature").and_then(V::as_f64) {
            out.insert("temperature".into(), json!(t));
        }
        if let Some(p) = cfg
            .get("topP")
            .or_else(|| cfg.get("top_p"))
            .and_then(V::as_f64)
            && !out.contains_key("temperature")
        {
            out.insert("top_p".into(), json!(p));
        }
        if let Some(stops) = cfg
            .get("stopSequences")
            .or_else(|| cfg.get("stop_sequences"))
            .and_then(V::as_array)
        {
            let strs: Vec<V> = stops
                .iter()
                .filter_map(V::as_str)
                .map(|s| json!(s))
                .collect();
            if !strs.is_empty() {
                out.insert("stop_sequences".into(), V::Array(strs));
            }
        }
    }

    if let Some(system) = extract_system_text(obj) {
        out.insert("system".into(), json!(system));
    }

    if let Some(tools) = obj.get("tools").and_then(V::as_array) {
        let mut mapped = Vec::new();
        for group in tools {
            if let Some(decls) = group
                .get("functionDeclarations")
                .or_else(|| group.get("function_declarations"))
                .and_then(V::as_array)
            {
                for d in decls {
                    let Some(name) = d.get("name").and_then(V::as_str).filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let raw_schema = d
                        .get("parametersJsonSchema")
                        .or_else(|| d.get("parameters"))
                        .filter(|x| x.is_object());
                    let mut schema = match raw_schema {
                        Some(s) => normalize_schema(s),
                        None => json!({"type": "object", "properties": {}}),
                    };
                    if let Some(s_obj) = schema.as_object_mut()
                        && !s_obj.contains_key("type")
                    {
                        s_obj.insert("type".into(), json!("object"));
                    }
                    let mut tool = json!({"name": name, "input_schema": schema});
                    if let Some(desc) = d.get("description").and_then(V::as_str) {
                        tool["description"] = json!(desc);
                    }
                    mapped.push(tool);
                }
            }
        }
        if !mapped.is_empty() {
            out.insert("tools".into(), V::Array(mapped));
        }
    }

    let contents = obj
        .get("contents")
        .and_then(V::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    let mut messages = Vec::new();
    let mut call_seq = 0u64;
    let mut pending_call_ids = PendingCalls::new();

    for (role, parts) in upstream_turns(contents)? {
        if function_response(&parts[0]).is_none()
            && pending_call_ids.values().any(|ids| !ids.is_empty())
        {
            return Err(INVALID_TOOL_ORDER);
        }
        let mut blocks = Vec::new();
        for part in parts {
            if part.get("thought").and_then(V::as_bool) == Some(true) {
                continue;
            }
            if let Some(text) = part.get("text").and_then(V::as_str) {
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
            } else if let Some(fc) = part
                .get("functionCall")
                .or_else(|| part.get("function_call"))
                .and_then(V::as_object)
            {
                let name = fc.get("name").and_then(V::as_str).unwrap_or("tool");
                let id = fc
                    .get("id")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        call_seq += 1;
                        format!("call_{call_seq}")
                    });
                pending_call_ids
                    .entry(name.to_owned())
                    .or_default()
                    .push(id.clone());
                let args = fc
                    .get("args")
                    .filter(|v| v.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                blocks.push(json!({"type": "tool_use", "id": id, "name": name, "input": args}));
            } else if let Some(fr) = function_response(part).and_then(V::as_object) {
                let id = take_result_id(&mut pending_call_ids, fr)?;
                let resp_str = fr
                    .get("response")
                    .map(|r| {
                        if let Some(s) = r.as_str() {
                            s.to_owned()
                        } else {
                            r.to_string()
                        }
                    })
                    .unwrap_or_default();
                blocks.push(json!({
                    "type": "tool_result",
                    "tool_use_id": id,
                    "content": resp_str,
                }));
            } else if let Some(inline) = part
                .get("inlineData")
                .or_else(|| part.get("inline_data"))
                .and_then(V::as_object)
                && let (Some(mime), Some(data)) = (
                    inline
                        .get("mimeType")
                        .or_else(|| inline.get("mime_type"))
                        .and_then(V::as_str),
                    inline.get("data").and_then(V::as_str),
                )
            {
                if mime.starts_with("image/") {
                    blocks.push(json!({
                        "type": "image",
                        "source": {"type": "base64", "media_type": mime, "data": data},
                    }));
                } else if mime == "application/pdf" {
                    blocks.push(json!({
                        "type": "document",
                        "source": {"type": "base64", "media_type": mime, "data": data},
                    }));
                }
            }
        }
        push_anthropic_blocks(&mut messages, role, blocks);
    }

    if messages.is_empty() {
        return Err(invalid());
    }
    out.insert("messages".into(), V::Array(messages));
    Ok(Bytes::from(V::Object(out).to_string()))
}

/// Translates a Gemini GenerateContent request body into an OpenAI `/v1/chat/completions` body.
pub fn to_openai_chat_request(
    bytes: &Bytes,
    model: &str,
    streaming: bool,
) -> Result<Bytes, BridgeReject> {
    let v: V = serde_json::from_slice(bytes).map_err(|_| {
        (
            "invalid_gemini_request",
            "invalid Gemini generateContent JSON",
        )
    })?;
    to_openai_chat_request_from_value(&v, model, streaming)
}

/// Translates an already-parsed Gemini GenerateContent JSON value into an OpenAI `/v1/chat/completions` body.
pub fn to_openai_chat_request_from_value(
    v: &V,
    model: &str,
    streaming: bool,
) -> Result<Bytes, BridgeReject> {
    let invalid = || {
        (
            "invalid_gemini_request",
            "invalid Gemini generateContent JSON",
        )
    };
    let obj = v.as_object().ok_or_else(invalid)?;

    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    if streaming {
        out.insert("stream".into(), json!(true));
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }
    let gen_cfg = obj
        .get("generationConfig")
        .or_else(|| obj.get("generation_config"))
        .and_then(V::as_object);
    if let Some(cfg) = gen_cfg {
        if let Some(n) = cfg
            .get("maxOutputTokens")
            .or_else(|| cfg.get("max_output_tokens"))
            .and_then(V::as_u64)
            .filter(|&n| n > 0)
        {
            out.insert("max_tokens".into(), json!(n));
        }
        if let Some(t) = cfg.get("temperature").and_then(V::as_f64) {
            out.insert("temperature".into(), json!(t));
        }
        if let Some(p) = cfg
            .get("topP")
            .or_else(|| cfg.get("top_p"))
            .and_then(V::as_f64)
        {
            out.insert("top_p".into(), json!(p));
        }
    }

    let mut messages = Vec::new();
    if let Some(system) = extract_system_text(obj) {
        messages.push(json!({"role": "system", "content": system}));
    }

    let contents = obj
        .get("contents")
        .and_then(V::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    let mut call_seq = 0u64;
    let mut pending_call_ids = PendingCalls::new();

    for (role, parts) in upstream_turns(contents)? {
        if function_response(&parts[0]).is_none()
            && pending_call_ids.values().any(|ids| !ids.is_empty())
        {
            return Err(INVALID_TOOL_ORDER);
        }
        let mut texts = Vec::new();
        let mut tool_calls = Vec::new();
        let mut tool_results = Vec::new();
        for part in parts {
            if part.get("thought").and_then(V::as_bool) == Some(true) {
                continue;
            }
            if let Some(text) = part.get("text").and_then(V::as_str) {
                if !text.is_empty() {
                    // Chat serializes content before tool_calls, unlike ordered
                    // Anthropic blocks. Do not move text across a call.
                    if !tool_calls.is_empty() {
                        return Err((
                            "invalid_gemini_request",
                            "Chat cannot preserve text after a function call",
                        ));
                    }
                    texts.push(text.to_owned());
                }
            } else if let Some(fc) = part
                .get("functionCall")
                .or_else(|| part.get("function_call"))
                .and_then(V::as_object)
            {
                let name = fc.get("name").and_then(V::as_str).unwrap_or("tool");
                let id = fc
                    .get("id")
                    .and_then(V::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        call_seq += 1;
                        format!("call_{call_seq}")
                    });
                pending_call_ids
                    .entry(name.to_owned())
                    .or_default()
                    .push(id.clone());
                let args = fc
                    .get("args")
                    .map(|a| a.to_string())
                    .unwrap_or_else(|| "{}".into());
                tool_calls.push(json!({
                    "id": id,
                    "type": "function",
                    "function": {"name": name, "arguments": args},
                }));
            } else if let Some(fr) = function_response(part).and_then(V::as_object) {
                let id = take_result_id(&mut pending_call_ids, fr)?;
                let resp_str = fr
                    .get("response")
                    .map(|r| {
                        if let Some(s) = r.as_str() {
                            s.to_owned()
                        } else {
                            r.to_string()
                        }
                    })
                    .unwrap_or_default();
                tool_results.push(json!({
                    "role": "tool",
                    "tool_call_id": id,
                    "content": resp_str,
                }));
            }
        }
        if role == "assistant" {
            let mut msg = Map::new();
            msg.insert("role".into(), json!("assistant"));
            if !texts.is_empty() {
                msg.insert("content".into(), json!(texts.join("\n")));
            } else {
                msg.insert("content".into(), V::Null);
            }
            if !tool_calls.is_empty() {
                msg.insert("tool_calls".into(), V::Array(tool_calls));
            }
            if !texts.is_empty() || msg.contains_key("tool_calls") {
                messages.push(V::Object(msg));
            }
        } else {
            messages.extend(tool_results);
            if !texts.is_empty() {
                messages.push(json!({"role": "user", "content": texts.join("\n")}));
            }
        }
    }

    if let Some(tools) = obj.get("tools").and_then(V::as_array) {
        let mut mapped = Vec::new();
        for group in tools {
            if let Some(decls) = group
                .get("functionDeclarations")
                .or_else(|| group.get("function_declarations"))
                .and_then(V::as_array)
            {
                for d in decls {
                    let Some(name) = d.get("name").and_then(V::as_str).filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let raw_schema = d
                        .get("parametersJsonSchema")
                        .or_else(|| d.get("parameters"))
                        .filter(|x| x.is_object());
                    let schema = match raw_schema {
                        Some(s) => normalize_schema(s),
                        None => json!({"type": "object", "properties": {}}),
                    };
                    let mut func = json!({"name": name, "parameters": schema});
                    if let Some(desc) = d.get("description").and_then(V::as_str) {
                        func["description"] = json!(desc);
                    }
                    mapped.push(json!({"type": "function", "function": func}));
                }
            }
        }
        if !mapped.is_empty() {
            out.insert("tools".into(), V::Array(mapped));
        }
    }

    if messages.is_empty() {
        return Err(invalid());
    }
    out.insert("messages".into(), V::Array(messages));
    Ok(Bytes::from(V::Object(out).to_string()))
}

fn anthropic_stop_to_gemini(stop: Option<&str>) -> &'static str {
    match stop {
        Some("max_tokens") => "MAX_TOKENS",
        _ => "STOP",
    }
}

fn openai_finish_to_gemini(finish: Option<&str>) -> &'static str {
    match finish {
        Some("length") => "MAX_TOKENS",
        Some("content_filter") => "SAFETY",
        _ => "STOP",
    }
}

// A successful-looking payload can still carry an upstream error. Only
// missing or null error fields are compatible with a successful translation.
fn has_upstream_error(v: &V) -> bool {
    !v.is_object() || v["type"] == "error" || !v["error"].is_null()
}

/// Translates a pre-validated Anthropic Messages JSON value into Gemini GenerateContent JSON.
pub fn from_anthropic_value(v: &V) -> Option<Bytes> {
    if has_upstream_error(v) {
        return None;
    }
    let mut parts = Vec::new();
    for block in v.get("content")?.as_array()? {
        match block.get("type").and_then(V::as_str) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(V::as_str) {
                    parts.push(json!({"text": t}));
                }
            }
            Some("thinking") => {
                if let Some(t) = block.get("thinking").and_then(V::as_str) {
                    parts.push(json!({"text": t, "thought": true}));
                }
            }
            Some("tool_use") => {
                if let Some(name) = block.get("name").and_then(V::as_str) {
                    let args = block.get("input").cloned().unwrap_or_else(|| json!({}));
                    let mut fc = json!({"name": name, "args": args});
                    if let Some(id) = block.get("id").and_then(V::as_str) {
                        fc["id"] = json!(id);
                    }
                    parts.push(json!({"functionCall": fc}));
                }
            }
            _ => {}
        }
    }
    let finish = anthropic_stop_to_gemini(v.get("stop_reason").and_then(V::as_str));
    let input_toks = v["usage"]["input_tokens"].as_u64().unwrap_or(0);
    let output_toks = v["usage"]["output_tokens"].as_u64().unwrap_or(0);
    let out = json!({
        "candidates": [{
            "content": {"role": "model", "parts": parts},
            "finishReason": finish,
            "index": 0,
        }],
        "usageMetadata": {
            "promptTokenCount": input_toks,
            "candidatesTokenCount": output_toks,
            "totalTokenCount": input_toks + output_toks,
        },
    });
    Some(Bytes::from(out.to_string()))
}

/// Translates a pre-validated OpenAI Chat Completions JSON value into Gemini GenerateContent JSON.
pub fn from_openai_chat_value(v: &V) -> Option<Bytes> {
    if has_upstream_error(v) {
        return None;
    }
    let choice = v.get("choices")?.as_array()?.first()?;
    let msg = choice.get("message")?;
    let mut parts = Vec::new();
    if let Some(text) = msg.get("content").and_then(V::as_str)
        && !text.is_empty()
    {
        parts.push(json!({"text": text}));
    }
    if let Some(calls) = msg.get("tool_calls").and_then(V::as_array) {
        for call in calls {
            if let Some(func) = call.get("function")
                && let Some(name) = func.get("name").and_then(V::as_str)
            {
                let args: V = func
                    .get("arguments")
                    .and_then(V::as_str)
                    .and_then(|s| serde_json::from_str(s).ok())
                    .unwrap_or_else(|| json!({}));
                let mut fc = json!({"name": name, "args": args});
                if let Some(id) = call.get("id").and_then(V::as_str) {
                    fc["id"] = json!(id);
                }
                parts.push(json!({"functionCall": fc}));
            }
        }
    }
    let finish = openai_finish_to_gemini(choice.get("finish_reason").and_then(V::as_str));
    let input_toks = v["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
    let output_toks = v["usage"]["completion_tokens"].as_u64().unwrap_or(0);
    let out = json!({
        "candidates": [{
            "content": {"role": "model", "parts": parts},
            "finishReason": finish,
            "index": 0,
        }],
        "usageMetadata": {
            "promptTokenCount": input_toks,
            "candidatesTokenCount": output_toks,
            "totalTokenCount": input_toks + output_toks,
        },
    });
    Some(Bytes::from(out.to_string()))
}

const MAX_GEMINI_TOOL_BYTES: usize = 1_048_576;
const MAX_GEMINI_TOOLS: usize = 128;
const GEMINI_STREAM_ERROR_SSE: &[u8] = b"data: {\"error\":{\"code\":502,\"message\":\"Invalid or interrupted upstream stream\",\"status\":\"INTERNAL\"}}\n\n";

enum Frame {
    Skip,
    Done,
    Data(V),
}

fn stream_frame(chunk: usage::Chunk) -> Result<Frame, ()> {
    let text = std::str::from_utf8(&chunk.bytes)
        .map_err(|_| ())?
        .trim_start_matches('\u{feff}');
    if text.split(['\r', '\n']).any(|line| {
        line.strip_prefix("event:")
            .is_some_and(|name| name.trim() == "error")
    }) {
        return Err(());
    }
    let data = crate::bridge::extract_sse_data(&chunk.bytes).ok_or(())?;
    let data = data.trim();
    let value = match chunk.parsed {
        Some(v) => v,
        None if data.is_empty() => return Ok(Frame::Skip),
        None if data == "[DONE]" => return Ok(Frame::Done),
        None => serde_json::from_str(data).map_err(|_| ())?,
    };
    // The cached Value can lose the sticky error seen by the wire scanner.
    if has_upstream_error(&value)
        || (!data.is_empty() && crate::sse::has_shadowed_error(data.as_bytes(), &value))
    {
        return Err(());
    }
    Ok(Frame::Data(value))
}

fn parse_tool_args_object(raw: &str) -> Result<V, io::Error> {
    if raw.trim().is_empty() {
        return Ok(json!({}));
    }
    let v: V = serde_json::from_str(raw).map_err(|_| io::Error::other("invalid_tool_arguments"))?;
    if !v.is_object() {
        return Err(io::Error::other("invalid_tool_arguments"));
    }
    Ok(v)
}

/// Translates a validated Anthropic Messages SSE stream into Gemini `alt=sse` chunks.
pub fn from_anthropic_stream(
    events: impl Stream<Item = Result<usage::Chunk, io::Error>> + Send + 'static,
) -> impl Stream<Item = Result<usage::Chunk, io::Error>> + Send + 'static {
    async_stream::stream! {
        pin_mut!(events);
        let mut acc_tokens = usage::Tokens::default();
        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut stop_reason: Option<String> = None;
        let mut active_tool: Option<(String, String, String)> = None; // (id, name, json_buf)
        let mut tool_bytes = 0usize;
        let mut saw_message_stop = false;

        while let Some(item) = events.next().await {
            let chunk = match item {
                Ok(c) => c,
                Err(e) => {
                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                    yield Err(e);
                    return;
                }
            };
            acc_tokens.update(chunk.tokens);
            if let Some(i) = chunk.tokens.input() {
                input_tokens = i;
            }
            if let Some(o) = chunk.tokens.output() {
                output_tokens = o;
            }
            let v = match stream_frame(chunk) {
                Ok(Frame::Data(v)) => v,
                Ok(Frame::Skip | Frame::Done) => continue,
                Err(()) => {
                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                    yield Err(io::Error::other("upstream_anthropic_stream_error"));
                    return;
                }
            };
            match v.get("type").and_then(V::as_str) {
                Some("message_start") => {
                    if let Some(i) = v["message"]["usage"]["input_tokens"].as_u64() {
                        input_tokens = i;
                    }
                    if let Some(o) = v["message"]["usage"]["output_tokens"].as_u64() {
                        output_tokens = o;
                    }
                }
                Some("content_block_start") => {
                    let cb = &v["content_block"];
                    if cb.get("type").and_then(V::as_str) == Some("tool_use")
                        && let Some(name) = cb.get("name").and_then(V::as_str)
                    {
                        let id = cb.get("id").and_then(V::as_str).unwrap_or("").to_owned();
                        tool_bytes = tool_bytes.saturating_add(id.len() + name.len());
                        if tool_bytes > MAX_GEMINI_TOOL_BYTES {
                            yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                            yield Err(io::Error::other("tool_arguments_too_large"));
                            return;
                        }
                        active_tool = Some((id, name.to_owned(), String::new()));
                    }
                }
                Some("content_block_delta") => {
                    let delta = &v["delta"];
                    match delta.get("type").and_then(V::as_str) {
                        Some("text_delta") => {
                            if let Some(text) = delta.get("text").and_then(V::as_str)
                                && !text.is_empty()
                            {
                                let payload = json!({
                                    "candidates": [{
                                        "content": {"role": "model", "parts": [{"text": text}]},
                                        "index": 0,
                                    }]
                                });
                                yield Ok(usage::Chunk::from(Bytes::from(format!(
                                    "data: {payload}\n\n"
                                ))));
                            }
                        }
                        Some("thinking_delta") => {
                            if let Some(text) = delta.get("thinking").and_then(V::as_str)
                                && !text.is_empty()
                            {
                                let payload = json!({
                                    "candidates": [{
                                        "content": {"role": "model", "parts": [{"text": text, "thought": true}]},
                                        "index": 0,
                                    }]
                                });
                                yield Ok(usage::Chunk::from(Bytes::from(format!(
                                    "data: {payload}\n\n"
                                ))));
                            }
                        }
                        Some("input_json_delta") => {
                            if let Some((_, _, buf)) = active_tool.as_mut()
                                && let Some(part) = delta.get("partial_json").and_then(V::as_str)
                            {
                                tool_bytes = tool_bytes.saturating_add(part.len());
                                if tool_bytes > MAX_GEMINI_TOOL_BYTES {
                                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                                    yield Err(io::Error::other("tool_arguments_too_large"));
                                    return;
                                }
                                buf.push_str(part);
                            }
                        }
                        _ => {}
                    }
                }
                Some("content_block_stop") => {
                    if let Some((id, name, buf)) = active_tool.take() {
                        let args = match parse_tool_args_object(&buf) {
                            Ok(v) => v,
                            Err(err) => {
                                yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                                yield Err(err);
                                return;
                            }
                        };
                        let mut fc = json!({"name": name, "args": args});
                        if !id.is_empty() {
                            fc["id"] = json!(id);
                        }
                        let payload = json!({
                            "candidates": [{
                                "content": {"role": "model", "parts": [{"functionCall": fc}]},
                                "index": 0,
                            }]
                        });
                        yield Ok(usage::Chunk::from(Bytes::from(format!(
                            "data: {payload}\n\n"
                        ))));
                    }
                }
                Some("message_delta") => {
                    if let Some(sr) = v["delta"]["stop_reason"].as_str() {
                        stop_reason = Some(sr.to_owned());
                    }
                    if let Some(o) = v["usage"]["output_tokens"].as_u64() {
                        output_tokens = o;
                    }
                }
                Some("message_stop") => {
                    saw_message_stop = true;
                    let finish = anthropic_stop_to_gemini(stop_reason.as_deref());
                    let payload = json!({
                        "candidates": [{
                            "content": {"role": "model", "parts": []},
                            "finishReason": finish,
                            "index": 0,
                        }],
                        "usageMetadata": {
                            "promptTokenCount": input_tokens,
                            "candidatesTokenCount": output_tokens,
                            "totalTokenCount": input_tokens + output_tokens,
                        },
                    });
                    yield Ok(usage::Chunk {
                        bytes: Bytes::from(format!("data: {payload}\n\n")),
                        tokens: acc_tokens,
                        completed_response: None,
                        parsed: None,
                    });
                }
                _ => {}
            }
        }
        if !saw_message_stop {
            yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
            yield Err(io::Error::other("incomplete messages stream"));
        }
    }
}

/// Translates a validated OpenAI Chat Completions SSE stream into Gemini `alt=sse` chunks.
pub fn from_openai_chat_stream(
    events: impl Stream<Item = Result<usage::Chunk, io::Error>> + Send + 'static,
) -> impl Stream<Item = Result<usage::Chunk, io::Error>> + Send + 'static {
    async_stream::stream! {
        pin_mut!(events);
        let mut acc_tokens = usage::Tokens::default();
        let mut input_tokens = 0u64;
        let mut output_tokens = 0u64;
        let mut finish_reason: Option<String> = None;
        let mut saw_done = false;
        let mut tool_bufs: std::collections::BTreeMap<u64, (String, String, String)> =
            std::collections::BTreeMap::new();
        let mut tool_bytes = 0usize;

        while let Some(item) = events.next().await {
            let chunk = match item {
                Ok(c) => c,
                Err(e) => {
                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                    yield Err(e);
                    return;
                }
            };
            acc_tokens.update(chunk.tokens);
            if let Some(i) = chunk.tokens.input() {
                input_tokens = i;
            }
            if let Some(o) = chunk.tokens.output() {
                output_tokens = o;
            }
            let v = match stream_frame(chunk) {
                Ok(Frame::Data(v)) => v,
                Ok(Frame::Skip) => continue,
                Ok(Frame::Done) => {
                    saw_done = true;
                    continue;
                }
                Err(()) => {
                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                    yield Err(io::Error::other("upstream_openai_stream_error"));
                    return;
                }
            };
            if let Some(u) = v.get("usage").filter(|x| x.is_object()) {
                if let Some(i) = u["prompt_tokens"].as_u64() {
                    input_tokens = i;
                }
                if let Some(o) = u["completion_tokens"].as_u64() {
                    output_tokens = o;
                }
            }
            if let Some(choice) = v.get("choices").and_then(V::as_array).and_then(|a| a.first()) {
                let delta = &choice["delta"];
                if let Some(text) = delta.get("content").and_then(V::as_str)
                    && !text.is_empty()
                {
                    let payload = json!({
                        "candidates": [{
                            "content": {"role": "model", "parts": [{"text": text}]},
                            "index": 0,
                        }]
                    });
                    yield Ok(usage::Chunk::from(Bytes::from(format!(
                        "data: {payload}\n\n"
                    ))));
                }
                if let Some(tcs) = delta.get("tool_calls").and_then(V::as_array) {
                    for tc in tcs {
                        let idx = tc.get("index").and_then(V::as_u64).unwrap_or(0);
                        if !tool_bufs.contains_key(&idx) && tool_bufs.len() >= MAX_GEMINI_TOOLS {
                            yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                            yield Err(io::Error::other("too_many_tool_calls"));
                            return;
                        }
                        let entry = tool_bufs.entry(idx).or_default();
                        if let Some(id) = tc.get("id").and_then(V::as_str) {
                            tool_bytes = tool_bytes.saturating_add(id.len());
                            if tool_bytes > MAX_GEMINI_TOOL_BYTES {
                                yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                                yield Err(io::Error::other("tool_arguments_too_large"));
                                return;
                            }
                            entry.0 = id.to_owned();
                        }
                        if let Some(name) = tc["function"]["name"].as_str() {
                            tool_bytes = tool_bytes.saturating_add(name.len());
                            if tool_bytes > MAX_GEMINI_TOOL_BYTES {
                                yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                                yield Err(io::Error::other("tool_arguments_too_large"));
                                return;
                            }
                            entry.1.push_str(name);
                        }
                        if let Some(args) = tc["function"]["arguments"].as_str() {
                            tool_bytes = tool_bytes.saturating_add(args.len());
                            if tool_bytes > MAX_GEMINI_TOOL_BYTES {
                                yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                                yield Err(io::Error::other("tool_arguments_too_large"));
                                return;
                            }
                            entry.2.push_str(args);
                        }
                    }
                }
                if let Some(fr) = choice.get("finish_reason").and_then(V::as_str)
                    && !fr.trim().is_empty()
                {
                    finish_reason = Some(fr.to_owned());
                }
            }
        }

        if !saw_done && finish_reason.is_none() {
            yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
            yield Err(io::Error::other("incomplete chat stream"));
            return;
        }
        for (_, (id, name, buf)) in tool_bufs {
            if name.is_empty() {
                continue;
            }
            let args = match parse_tool_args_object(&buf) {
                Ok(v) => v,
                Err(err) => {
                    yield Ok(usage::Chunk::from(Bytes::from_static(GEMINI_STREAM_ERROR_SSE)));
                    yield Err(err);
                    return;
                }
            };
            let mut fc = json!({"name": name, "args": args});
            if !id.is_empty() {
                fc["id"] = json!(id);
            }
            let payload = json!({
                "candidates": [{
                    "content": {"role": "model", "parts": [{"functionCall": fc}]},
                    "index": 0,
                }]
            });
            yield Ok(usage::Chunk::from(Bytes::from(format!(
                "data: {payload}\n\n"
            ))));
        }
        let finish = openai_finish_to_gemini(finish_reason.as_deref());
        let payload = json!({
            "candidates": [{
                "content": {"role": "model", "parts": []},
                "finishReason": finish,
                "index": 0,
            }],
            "usageMetadata": {
                "promptTokenCount": input_tokens,
                "candidatesTokenCount": output_tokens,
                "totalTokenCount": input_tokens + output_tokens,
            },
        });
        yield Ok(usage::Chunk {
            bytes: Bytes::from(format!("data: {payload}\n\n")),
            tokens: acc_tokens,
            completed_response: None,
            parsed: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sse_data_json(event: &[u8]) -> Option<V> {
        serde_json::from_str(&crate::bridge::extract_sse_data(event)?).ok()
    }

    #[test]
    fn messages_rejects_invalid_envelopes() {
        for v in [
            json!([{"error":{"message":"boom"}}]),
            json!([]),
            json!("error"),
            json!(0),
            json!(false),
            V::Null,
            json!({}),
            json!({"status":"error"}),
            json!({"type":"error","content":[]}),
            json!({"content":null}),
            json!({"content":"oops"}),
        ] {
            assert!(from_anthropic_value(&v).is_none(), "{v}");
        }
        assert!(from_anthropic_value(&json!({"content":[]})).is_some());
    }

    #[test]
    fn raw_errors_are_sticky_only_at_top_level() {
        for error in envelopes().flatten() {
            let raw = format!(r#"{{"\u0065rror":{error},"error":null}}"#);
            let v: V = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                crate::sse::has_shadowed_error(raw.as_bytes(), &v),
                !error.is_null()
            );
        }
        let raw = r#"{"a":[{"error":1}],"text":"\"error\":true","error":null}"#;
        let v = serde_json::from_str(raw).unwrap();
        assert!(!crate::sse::has_shadowed_error(raw.as_bytes(), &v));
    }

    #[tokio::test]
    async fn invalid_frames_abort_before_stop_even_with_cached_data() {
        for raw in [
            "\u{feff}event:error\r\ndata: {\"message\":\"failed\"}\r\n\r\n",
            "event: error\n\n",
            "data: [{\"error\":true}]\n\n",
            "data: false\n\n",
            "data: null\n\n",
            "data: 0\n\n",
            "data: \"oops\"\n\n",
            "data: {\"error\":{},\ndata: \"\\u0065rror\":null}\n\n",
            "data: malformed\n\n",
        ] {
            for cached in [true, false] {
                for messages in [true, false] {
                    let mut chunk = usage::Chunk::from(Bytes::from_static(raw.as_bytes()));
                    if cached {
                        chunk.parsed = sse_data_json(&chunk.bytes);
                    }
                    let end = if messages {
                        "data: {\"type\":\"message_stop\"}\n\n"
                    } else {
                        "data: [DONE]\n\n"
                    };
                    let events = futures_util::stream::iter([
                        Ok(chunk),
                        Ok(Bytes::from_static(end.as_bytes()).into()),
                    ]);
                    let output: Vec<_> = if messages {
                        from_anthropic_stream(events).collect().await
                    } else {
                        from_openai_chat_stream(events).collect().await
                    };
                    assert_eq!(output.len(), 2, "{raw}");
                    assert_eq!(
                        output[0].as_ref().unwrap().bytes.as_ref(),
                        GEMINI_STREAM_ERROR_SSE
                    );
                    assert!(output[1].is_err());
                }
            }
        }
    }

    #[tokio::test]
    async fn chat_requires_a_terminal_signal() {
        for (wire, valid) in [
            ("data: {}\n\n", false),
            ("data: {\"choices\":[{\"finish_reason\":\" \"}]}\n\n", false),
            ("data: [DONE]\n\n", true),
            (
                "data: {\"choices\":[{\"finish_reason\":\"stop\"}]}\n\n",
                true,
            ),
        ] {
            let events =
                futures_util::stream::iter([Ok(Bytes::from_static(wire.as_bytes()).into())]);
            let output: Vec<_> = from_openai_chat_stream(events).collect().await;
            if valid {
                assert_eq!(output.len(), 1);
                assert_eq!(
                    sse_data_json(&output[0].as_ref().unwrap().bytes).unwrap()["candidates"][0]["finishReason"],
                    "STOP"
                );
            } else {
                assert_eq!(
                    output[0].as_ref().unwrap().bytes.as_ref(),
                    GEMINI_STREAM_ERROR_SSE
                );
                assert!(output[1].is_err());
            }
        }
    }

    fn envelopes() -> impl Iterator<Item = Option<V>> {
        std::iter::once(None).chain(
            [
                V::Null,
                json!({"type":"server_error","message":"broken stream"}),
                json!({}),
                json!(""),
                json!("broken"),
                json!([]),
                json!(0),
                json!(false),
            ]
            .into_iter()
            .map(Some),
        )
    }

    #[test]
    fn json_error_overrides_valid_output() {
        for error in envelopes() {
            let mut chat =
                json!({"choices":[{"message":{"content":"Hello世界"},"finish_reason":"stop"}]});
            let mut messages =
                json!({"content":[{"type":"text","text":"Hello世界"}],"stop_reason":"end_turn"});
            if let Some(e) = &error {
                chat["error"] = e.clone();
                messages["error"] = e.clone();
            }
            for result in [
                from_openai_chat_value(&chat),
                from_anthropic_value(&messages),
            ] {
                if matches!(error, None | Some(V::Null)) {
                    let body: V = serde_json::from_slice(&result.unwrap()).unwrap();
                    assert_eq!(
                        body["candidates"][0]["content"]["parts"][0]["text"],
                        "Hello世界"
                    );
                    assert_eq!(body["candidates"][0]["finishReason"], "STOP");
                } else {
                    assert!(result.is_none(), "{error:?}");
                }
            }
        }
    }

    #[tokio::test]
    async fn stream_error_overrides_delta_and_later_stop() {
        for error in envelopes() {
            for messages in [false, true] {
                let (mut delta, stop) = if messages {
                    (
                        json!({"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello世界"}}),
                        json!({"type":"message_stop"}),
                    )
                } else {
                    (
                        json!({"choices":[{"delta":{"content":"Hello世界"}}]}),
                        json!({"choices":[{"delta":{},"finish_reason":"stop"}]}),
                    )
                };
                if let Some(e) = &error {
                    delta["error"] = e.clone();
                }
                for parsed in [false, true] {
                    let events =
                        futures_util::stream::iter([delta.clone(), stop.clone()].map(|v| {
                            let mut chunk =
                                usage::Chunk::from(Bytes::from(format!("data: {v}\n\n")));
                            if parsed {
                                chunk.bytes = Bytes::new();
                                chunk.parsed = Some(v);
                            }
                            Ok(chunk)
                        }));
                    let output: Vec<_> = if messages {
                        from_anthropic_stream(events).collect().await
                    } else {
                        from_openai_chat_stream(events).collect().await
                    };
                    assert_eq!(output.len(), 2, "{error:?}");
                    let first = &output[0].as_ref().unwrap().bytes;
                    if matches!(error, None | Some(V::Null)) {
                        let candidate = &sse_data_json(first).unwrap()["candidates"][0];
                        assert_eq!(candidate["content"]["parts"][0]["text"], "Hello世界");
                        let last = sse_data_json(&output[1].as_ref().unwrap().bytes).unwrap();
                        assert_eq!(last["candidates"][0]["finishReason"], "STOP");
                    } else {
                        assert_eq!(first.as_ref(), GEMINI_STREAM_ERROR_SSE);
                        assert!(output[1].is_err());
                    }
                }
            }
        }
    }

    fn converted(contents: V) -> (V, V) {
        let request = json!({"contents":contents});
        let chat: V = serde_json::from_slice(
            &to_openai_chat_request_from_value(&request, "demo", true).unwrap(),
        )
        .unwrap();
        let ant: V = serde_json::from_slice(
            &to_anthropic_request_from_value(&request, "demo", true).unwrap(),
        )
        .unwrap();
        (chat["messages"].clone(), ant["messages"].clone())
    }

    #[test]
    fn agy_preserves_model_text_and_next_call_after_result() {
        for (call, result) in [
            ("functionCall", "functionResponse"),
            ("function_call", "function_response"),
        ] {
            let (chat, ant) = converted(json!([
                {"role":"user","parts":[{"text":"ask"}]},
                {"role":"model","parts":[{(call):{"name":"read","id":"a"}}]},
                {"role":"model","parts":[
                    {(result):{"name":"read","id":"a","response":"first"}},
                    {"text":"model text"},
                    {(call):{"name":"read","id":"b"}}
                ]},
                {"role":"user","parts":[{(result):{"name":"read","response":"second"}},{"text":"follow up"}]},
                {"role":"model","parts":[{"text":"done"}]}
            ]));
            assert_eq!(
                chat[2],
                json!({"role":"tool","tool_call_id":"a","content":"first"})
            );
            assert_eq!(chat[3]["role"], "assistant");
            assert_eq!(chat[3]["content"], "model text");
            assert_eq!(chat[3]["tool_calls"][0]["id"], "b");
            assert_eq!(
                chat[4],
                json!({"role":"tool","tool_call_id":"b","content":"second"})
            );
            assert_eq!(chat[5], json!({"role":"user","content":"follow up"}));
            assert_eq!(chat[6], json!({"role":"assistant","content":"done"}));
            assert_eq!(ant[2]["role"], "user");
            assert_eq!(ant[2]["content"][0]["tool_use_id"], "a");
            assert_eq!(ant[3]["role"], "assistant");
            assert_eq!(ant[3]["content"][0]["text"], "model text");
            assert_eq!(ant[3]["content"][1]["id"], "b");
            assert_eq!(ant[4]["role"], "user");
            assert_eq!(ant[4]["content"][0]["tool_use_id"], "b");
            assert_eq!(ant[4]["content"][1]["text"], "follow up");
            assert_eq!(ant[5]["role"], "assistant");
        }
    }

    #[test]
    fn agy_model_text_after_result_is_a_separate_assistant_turn() {
        let (chat, ant) = converted(json!([
            {"role":"user","parts":[{"text":"ask"}]},
            {"role":"model","parts":[{"functionCall":{"name":"read","id":"a"}}]},
            {"role":"model","parts":[{"functionResponse":{"name":"read","id":"a","response":"ok"}},{"text":"reply"}]}
        ]));
        assert_eq!(chat[2]["role"], "tool");
        assert_eq!(chat[3], json!({"role":"assistant","content":"reply"}));
        assert_eq!(ant[2]["role"], "user");
        assert_eq!(ant[2]["content"].as_array().unwrap().len(), 1);
        assert_eq!(ant[3]["role"], "assistant");
        assert_eq!(ant[3]["content"][0]["text"], "reply");
    }

    #[test]
    fn agy_parallel_results_keep_ids_in_response_order() {
        let (chat, ant) = converted(json!([
            {"role":"model","parts":[
                {"functionCall":{"name":"read","id":"a"}},
                {"functionCall":{"name":"read","id":"b"}}]},
            {"role":"model","parts":[
                {"functionResponse":{"name":"read","id":"b","response":"second"}},
                {"functionResponse":{"name":"read","id":"a","response":"first"}},
                {"text":"finished"}]}
        ]));
        assert_eq!(chat[1]["tool_call_id"], "b");
        assert_eq!(chat[2]["tool_call_id"], "a");
        assert_eq!(chat[3]["role"], "assistant");
        assert_eq!(chat[3]["content"], "finished");
        assert_eq!(ant[1]["content"][0]["tool_use_id"], "b");
        assert_eq!(ant[1]["content"][1]["tool_use_id"], "a");
        assert_eq!(ant[2]["role"], "assistant");
        assert_eq!(ant[2]["content"][0]["text"], "finished");
    }

    #[test]
    fn chat_rejects_text_interleaved_between_tool_calls() {
        let request = json!({"contents":[
            {"role":"model","parts":[
                {"functionCall":{"name":"read","id":"a"}},
                {"text":"between"},
                {"functionCall":{"name":"read","id":"b"}}]}
        ]});
        assert!(to_openai_chat_request_from_value(&request, "demo", true).is_err());
        let ant: V = serde_json::from_slice(
            &to_anthropic_request_from_value(&request, "demo", true).unwrap(),
        )
        .unwrap();
        let blocks = &ant["messages"][0]["content"];
        assert_eq!(blocks[0]["id"], "a");
        assert_eq!(blocks[1]["text"], "between");
        assert_eq!(blocks[2]["id"], "b");
    }

    #[test]
    fn agy_rejects_unrepresentable_result_order() {
        let call = json!({"functionCall":{"name":"read","id":"a"}});
        let result = json!({"functionResponse":{"name":"read","id":"a","response":"ok"}});
        for parts in [
            json!([{"text":"before result"},result]),
            json!([result,{"text":"between"},result]),
            json!([{"text":"ambiguous","functionResponse":{"id":"a"}}]),
        ] {
            let req = json!({"contents":[{"role":"model","parts":[call]},{"role":"model","parts":parts}]});
            assert!(to_openai_chat_request_from_value(&req, "demo", true).is_err());
            assert!(to_anthropic_request_from_value(&req, "demo", true).is_err());
        }
    }

    #[test]
    fn agy_model_role_function_response_reaches_both_upstreams() {
        for key in ["functionResponse", "function_response"] {
            let request = json!({"contents": [
                {"role":"user","parts":[{"text":"read fixture"}]},
                {"role":"model","parts":[{"functionCall":{
                    "id":"call_test","name":"read_file","args":{}
                }}]},
                {"role":"model","parts":[{(key):{
                    "id":"call_test","name":"read_file","response":{"output":"fixture_marker"}
                }}]}
            ]});
            let chat: V = serde_json::from_slice(
                &to_openai_chat_request_from_value(&request, "demo", true).unwrap(),
            )
            .unwrap();
            let messages = chat["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 3);
            assert_eq!(messages[1]["tool_calls"][0]["id"], "call_test");
            assert_eq!(messages[2]["role"], "tool");
            assert_eq!(messages[2]["tool_call_id"], "call_test");
            assert!(
                messages[2]["content"]
                    .as_str()
                    .unwrap()
                    .contains("fixture_marker")
            );

            let anthropic: V = serde_json::from_slice(
                &to_anthropic_request_from_value(&request, "demo", true).unwrap(),
            )
            .unwrap();
            let result = &anthropic["messages"][2];
            assert_eq!(result["role"], "user");
            assert_eq!(result["content"][0]["type"], "tool_result");
            assert_eq!(result["content"][0]["tool_use_id"], "call_test");
            assert!(
                result["content"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("fixture_marker")
            );
        }
    }

    #[test]
    fn extract_system_text_filters_thought_parts_for_both_targets() {
        let req = Bytes::from(
            json!({
                "systemInstruction": {
                    "parts": [
                        {"text": "TOPSECRET", "thought": true},
                        {"text": "visible system prompt"}
                    ]
                },
                "contents": [
                    {"role": "user", "parts": [{"text": "hello"}]}
                ]
            })
            .to_string(),
        );
        let ant: V = serde_json::from_slice(
            &to_anthropic_request(&req, "claude-sonnet-4-5", false).unwrap(),
        )
        .unwrap();
        assert_eq!(ant["system"], json!("visible system prompt"));

        let oa: V = serde_json::from_slice(&to_openai_chat_request(&req, "gpt-4o", false).unwrap())
            .unwrap();
        assert_eq!(oa["messages"][0]["role"], json!("system"));
        assert_eq!(oa["messages"][0]["content"], json!("visible system prompt"));

        let only_thought = Bytes::from(
            json!({
                "system_instruction": {
                    "parts": [{"text": "TOPSECRET", "thought": true}]
                },
                "contents": [{"role": "user", "parts": [{"text": "hello"}]}]
            })
            .to_string(),
        );
        let ant2: V = serde_json::from_slice(
            &to_anthropic_request(&only_thought, "claude-sonnet-4-5", false).unwrap(),
        )
        .unwrap();
        assert!(ant2.get("system").is_none());

        let oa2: V = serde_json::from_slice(
            &to_openai_chat_request(&only_thought, "gpt-4o", false).unwrap(),
        )
        .unwrap();
        assert_eq!(oa2["messages"].as_array().unwrap().len(), 1);
        assert_eq!(oa2["messages"][0]["role"], json!("user"));
    }
}
