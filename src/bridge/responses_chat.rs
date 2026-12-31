//! Conversion of an OpenAI Responses request into Chat Completions JSON.
//!
//! This is deliberately a request-only, pure JSON module.  Items which Chat
//! cannot represent are rejected so a caller never gets a plausible but
//! incomplete request.
#![allow(dead_code)]

use bytes::Bytes;
use serde_json::{Map, Value as V, json};

use super::BridgeReject;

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

/// Converts a Responses body to the equivalent Chat Completions body.
pub fn responses_to_chat_request(v: &V) -> Result<V, BridgeReject> {
    let top = v.as_object().ok_or_else(invalid)?;
    let model = top
        .get("model")
        .and_then(V::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)?;
    if non_null(top.get("previous_response_id")) || non_null(top.get("conversation")) {
        return Err((
            "unsupported_responses_field",
            "stored conversations require the complete input and store=false",
        ));
    }
    for key in [
        "include",
        "truncation",
        "prompt_cache_retention",
        "background",
        "max_tool_calls",
        "context_management",
    ] {
        if non_null(top.get(key)) {
            return Err(UNSUPPORTED);
        }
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
        "n",
        "response_format",
        "reasoning_effort",
        "verbosity",
        "parallel_tool_calls",
    ] {
        if let Some(value) = top.get(key).filter(|v| !v.is_null()) {
            out.insert(key.into(), value.clone());
        }
    }
    if let Some(reasoning) = top.get("reasoning").filter(|v| !v.is_null()) {
        let ro = reasoning.as_object().ok_or_else(invalid)?;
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
    if non_null(top.get("store")) && top["store"] != json!(false) {
        return Err(UNSUPPORTED);
    }
    out.insert(
        "messages".into(),
        V::Array(messages(top.get("instructions"), top.get("input"))?),
    );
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
    Ok(V::Object(out))
}

/// Parses and converts a JSON request, returning wire-ready bytes.
pub fn responses_to_chat_json(bytes: &[u8]) -> Result<Bytes, BridgeReject> {
    let value: V = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    Ok(responses_to_chat_request(&value)?.to_string().into())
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

fn messages(instructions: Option<&V>, input: Option<&V>) -> Result<Vec<V>, BridgeReject> {
    let mut out = Vec::new();
    if let Some(s) = instructions
        .and_then(V::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        out.push(json!({"role":"system","content":s}));
    }
    let input = input.ok_or_else(invalid)?;
    if let Some(s) = input.as_str() {
        out.push(json!({"role":"user","content":s}));
        return Ok(out);
    }
    let items = input
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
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
            .ok_or_else(|| ("unsupported_responses_field", "input item is missing type"))?;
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
    Some(content_parts(v).ok()?.as_str()?.to_owned())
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
    for t in arr {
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
        assert!(
            responses_to_chat_request(&json!({"model":"m","input":[{"type":"web_search_call"}]}))
                .is_err()
        );
        assert!(
            responses_to_chat_request(&json!({"model":"m","previous_response_id":"r","input":"x"}))
                .is_err()
        );
    }
    #[test]
    fn converts_schema_and_media() {
        let o=responses_to_chat_request(&json!({"model":"m","text":{"format":{"type":"json_schema","name":"x","schema":{}}},"input":[{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,AA=="},{"type":"input_file","file_data":"data:text/plain;base64,AA==","filename":"a.txt"}]}]})).unwrap();
        assert_eq!(o["response_format"]["type"], "json_schema");
        assert_eq!(o["messages"][0]["content"][0]["type"], "image_url");
    }
}
