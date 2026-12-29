use super::{
    Json, Method, Response, StatusCode, Value, block_patterns, caller_auth_error, json, share,
};
use axum::response::IntoResponse;

pub fn respond(method: &Method, body: &[u8], caller: Option<&share::CallerKey>) -> Response {
    if method != Method::POST {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let Ok((request, false)) = block_patterns::parse_json_checking_duplicates(body) else {
        return invalid();
    };
    let Some(model) = nonempty(&request["model"]) else {
        return invalid();
    };
    if caller.is_some_and(|key| !key.allows_model(None, Some(model))) {
        return caller_auth_error(
            StatusCode::FORBIDDEN,
            "caller_model_forbidden",
            "Model access denied".into(),
        );
    }
    match estimate(&request) {
        Some(tokens) => Json(json!({"input_tokens":tokens,"estimated":true})).into_response(),
        None => invalid(),
    }
}

fn invalid() -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({"type":"error","error":{
        "type":"invalid_request_error","message":"Invalid count request. Expected model, nonempty messages and supported text or tool content."
    }}))).into_response()
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn text_bytes(content: &Value) -> Option<usize> {
    if let Some(text) = content.as_str() {
        return Some(text.len());
    }
    content
        .as_array()?
        .iter()
        .map(|block| {
            (block["type"] == "text").then_some(())?;
            Some(block["text"].as_str()?.len())
        })
        .sum()
}

fn object_bytes(value: &Value) -> Option<usize> {
    value.as_object()?;
    Some(serde_json::to_vec(value).ok()?.len())
}

// Match the gateway fallback: sum UTF-8 bytes before rounding once.
pub(crate) fn estimate(request: &Value) -> Option<usize> {
    let mut bytes = request.get("system").map_or(Some(0), text_bytes)?;
    let messages = request["messages"].as_array()?;
    if messages.is_empty() {
        return None;
    }
    for message in messages {
        let role = message["role"].as_str()?;
        if !matches!(role, "user" | "assistant") {
            return None;
        }
        let content = &message["content"];
        if let Some(text) = content.as_str() {
            bytes += text.len();
            continue;
        }
        let blocks = content.as_array()?;
        if blocks.is_empty() {
            return None;
        }
        for block in blocks {
            bytes += match block["type"].as_str()? {
                "text" => block["text"].as_str()?.len(),
                "tool_use" if role == "assistant" => {
                    nonempty(&block["id"])?;
                    nonempty(&block["name"])?.len() + object_bytes(&block["input"])?
                }
                "tool_result" if role == "user" => {
                    nonempty(&block["tool_use_id"])?;
                    text_bytes(&block["content"])?
                }
                _ => return None,
            };
        }
    }
    if let Some(tools) = request.get("tools") {
        for tool in tools.as_array()? {
            bytes += nonempty(&tool["name"])?.len() + object_bytes(&tool["input_schema"])?;
            if let Some(description) = tool.get("description") {
                bytes += description.as_str()?.len();
            }
        }
    }
    Some(bytes / 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_utf8_and_compact_tool_json_once() {
        let request = json!({"system":[{"type":"text","text":"中"}],"messages":[
            {"role":"user","content":"abc"},
            {"role":"assistant","content":[{"type":"tool_use","id":"ignored","name":"f","input":{"x":1}}]},
            {"role":"user","content":[{"type":"tool_result","tool_use_id":"ignored","content":[{"type":"text","text":"done"}]}]}
        ],"tools":[{"name":"f","description":"desc","input_schema":{}}]});
        assert_eq!(
            estimate(&request),
            Some((3 + 3 + 1 + 7 + 4 + 1 + 4 + 2) / 4)
        );
    }

    #[test]
    fn rejects_invalid_or_unsupported_requests() {
        for body in [
            r#"{"model":"a","model":"b","messages":[{"role":"user","content":"ok"}]}"#,
            r#"{"model":"a","messages":[]}"#,
            r#"{"model":"a","messages":[{"role":"user","content":[{"type":"image"}]}]}"#,
            r#"{"messages":[{"role":"user","content":"ok"}]}"#,
            "bad",
        ] {
            assert_eq!(
                respond(&Method::POST, body.as_bytes(), None).status(),
                StatusCode::BAD_REQUEST
            );
        }
    }
}
