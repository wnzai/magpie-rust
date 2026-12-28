//! Scoped projection, strict output validation, and byte-preserving patching
//! for opt-in non-streaming Chat `onRequest` middleware scopes.

use super::text_messages;
use clap::ValueEnum;
use serde::de::{self, MapAccess, Visitor};
use serde_json::{Map, Value, value::RawValue};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

#[cfg(test)]
mod tests;

const INVALID_OUTPUT: &str = "invalid middleware output";
const UNSUPPORTED_INPUT: &str = "unsupported middleware request";

const MAX_TOOLS: usize = 256;
const MAX_TOOL_NAME_BYTES: usize = 128;
const MAX_SCHEMA_DEPTH: usize = 24;
const MAX_STOP_SEQUENCES: usize = 4;
const MAX_STOP_BYTES: usize = 256;
const MAX_TOKEN_PARAM: u64 = 1_000_000;
const MAX_N_PARAM: u64 = 16;

const ALLOWED_PARAMS: &[&str] = &[
    "temperature",
    "top_p",
    "max_tokens",
    "max_completion_tokens",
    "presence_penalty",
    "frequency_penalty",
    "seed",
    "n",
    "stop",
    "service_tier",
    "reasoning_effort",
    "parallel_tool_calls",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub(super) enum RequestScope {
    Tools,
    Params,
    ModelContext,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RequestScopes {
    pub(super) tools: bool,
    pub(super) params: bool,
    pub(super) model_context: bool,
}

impl RequestScopes {
    pub(super) fn from_list(list: &[RequestScope]) -> Self {
        let mut scopes = Self::default();
        for item in list {
            match item {
                RequestScope::Tools => scopes.tools = true,
                RequestScope::Params => scopes.params = true,
                RequestScope::ModelContext => scopes.model_context = true,
            }
        }
        scopes
    }

    pub(super) fn any(self) -> bool {
        self.tools || self.params || self.model_context
    }
}

#[derive(Clone)]
struct OriginalTool {
    description: Option<Value>,
    strict: Option<Value>,
}

pub(super) struct ProjectedRequest {
    pub(super) body: Value,
    scopes: RequestScopes,
    model: String,
    original_tools: Option<BTreeMap<String, OriginalTool>>,
    original_tool_choice: Option<Value>,
    original_params: BTreeMap<String, Value>,
}

/// Top-level JSON edits to apply to the original request body.
/// `Some(value)` replaces or adds a key; `None` deletes an existing key.
pub(super) type Patch = BTreeMap<String, Option<Value>>;

pub(super) fn project_request(
    body: &Value,
    model: &str,
    scopes: RequestScopes,
) -> std::result::Result<ProjectedRequest, &'static str> {
    let obj = body.as_object().ok_or(UNSUPPORTED_INPUT)?;
    let messages = obj.get("messages").ok_or(UNSUPPORTED_INPUT)?;
    if !text_messages(messages) {
        return Err(UNSUPPORTED_INPUT);
    }

    let mut projected = Map::new();
    projected.insert("messages".into(), messages.clone());

    if scopes.model_context {
        projected.insert("model".into(), Value::String(model.to_owned()));
    }

    let mut original_tools = None;
    let mut original_tool_choice = None;
    if scopes.tools {
        if let Some(raw_tools) = obj.get("tools") {
            let parsed = validate_tools_array(raw_tools)?;
            original_tools = Some(parsed);
            projected.insert("tools".into(), raw_tools.clone());
        }
        if let Some(raw_choice) = obj.get("tool_choice") {
            let tool_names = original_tools.as_ref();
            if !valid_tool_choice(raw_choice, tool_names) {
                return Err(UNSUPPORTED_INPUT);
            }
            original_tool_choice = Some(raw_choice.clone());
            projected.insert("tool_choice".into(), raw_choice.clone());
        }
    }

    let mut original_params = BTreeMap::new();
    if scopes.params {
        for &key in ALLOWED_PARAMS {
            if let Some(val) = obj.get(key) {
                if !valid_param(key, val) {
                    return Err(UNSUPPORTED_INPUT);
                }
                original_params.insert(key.to_owned(), val.clone());
                projected.insert(key.into(), val.clone());
            }
        }
    }

    Ok(ProjectedRequest {
        body: Value::Object(projected),
        scopes,
        model: model.to_owned(),
        original_tools,
        original_tool_choice,
        original_params,
    })
}

pub(super) fn validate_output(
    projected: &ProjectedRequest,
    output: &Value,
) -> std::result::Result<Patch, &'static str> {
    let out_obj = output.as_object().ok_or(INVALID_OUTPUT)?;

    // Reject any key outside the active opt-in scopes.
    for key in out_obj.keys() {
        let allowed = match key.as_str() {
            "messages" => true,
            "model" => projected.scopes.model_context,
            "tools" | "tool_choice" => projected.scopes.tools,
            other => projected.scopes.params && ALLOWED_PARAMS.contains(&other),
        };
        if !allowed {
            return Err(INVALID_OUTPUT);
        }
    }

    // `model` is strictly read-only when exposed via `model-context`: neither rewrite nor delete.
    if projected.scopes.model_context
        && out_obj.get("model").and_then(Value::as_str) != Some(projected.model.as_str())
    {
        return Err(INVALID_OUTPUT);
    }

    let mut patch = Patch::new();

    // `messages` must always stay present and conform to `text_messages`.
    let out_messages = out_obj.get("messages").ok_or(INVALID_OUTPUT)?;
    if !text_messages(out_messages) {
        return Err(INVALID_OUTPUT);
    }
    if out_messages != &projected.body["messages"] {
        patch.insert("messages".into(), Some(out_messages.clone()));
    }

    if projected.scopes.tools {
        validate_tools_output(projected, out_obj, &mut patch)?;
    }

    if projected.scopes.params {
        validate_params_output(projected, out_obj, &mut patch)?;
    }

    Ok(patch)
}

fn validate_tools_output(
    projected: &ProjectedRequest,
    out_obj: &Map<String, Value>,
    patch: &mut Patch,
) -> std::result::Result<(), &'static str> {
    let Some(orig_tools) = &projected.original_tools else {
        // Cannot invent `tools` or `tool_choice` when the request declared no tools.
        if out_obj.contains_key("tools") {
            return Err(INVALID_OUTPUT);
        }
        match (
            projected.original_tool_choice.as_ref(),
            out_obj.get("tool_choice"),
        ) {
            (Some(_), None) => {
                patch.insert("tool_choice".into(), None);
            }
            (before, after) if before == after => {}
            _ => return Err(INVALID_OUTPUT),
        }
        return Ok(());
    };

    let remaining_names: Option<BTreeSet<String>> = match out_obj.get("tools") {
        None => {
            patch.insert("tools".into(), None);
            None
        }
        Some(out_tools_val) => {
            let out_tools = out_tools_val.as_array().ok_or(INVALID_OUTPUT)?;
            if out_tools.len() > orig_tools.len() || out_tools.len() > MAX_TOOLS {
                return Err(INVALID_OUTPUT);
            }
            let mut seen = BTreeSet::new();
            for tool in out_tools {
                let (name, parsed) = validate_tool_object(tool).map_err(|_| INVALID_OUTPUT)?;
                let orig = orig_tools.get(&name).ok_or(INVALID_OUTPUT)?;
                if !seen.insert(name) {
                    return Err(INVALID_OUTPUT);
                }
                // Only schema repair / existing-tool selection is permitted:
                // tool identity, description and strictness must remain unchanged.
                if parsed.description != orig.description || parsed.strict != orig.strict {
                    return Err(INVALID_OUTPUT);
                }
            }
            if out_tools_val != &projected.body["tools"] {
                patch.insert("tools".into(), Some(out_tools_val.clone()));
            }
            Some(seen)
        }
    };

    match out_obj.get("tool_choice") {
        None => {
            if projected.original_tool_choice.is_some() {
                patch.insert("tool_choice".into(), None);
            }
        }
        Some(out_choice) => {
            if !valid_output_tool_choice(out_choice, remaining_names.as_ref()) {
                return Err(INVALID_OUTPUT);
            }
            if projected.original_tool_choice.as_ref() != Some(out_choice) {
                patch.insert("tool_choice".into(), Some(out_choice.clone()));
            }
        }
    }

    Ok(())
}

fn validate_params_output(
    projected: &ProjectedRequest,
    out_obj: &Map<String, Value>,
    patch: &mut Patch,
) -> std::result::Result<(), &'static str> {
    for &key in ALLOWED_PARAMS {
        let orig = projected.original_params.get(key);
        match out_obj.get(key) {
            None => {
                if orig.is_some() {
                    patch.insert(key.to_owned(), None);
                }
            }
            Some(val) => {
                if !valid_param(key, val) {
                    return Err(INVALID_OUTPUT);
                }
                if orig != Some(val) {
                    patch.insert(key.to_owned(), Some(val.clone()));
                }
            }
        }
    }
    Ok(())
}

fn validate_tools_array(
    raw: &Value,
) -> std::result::Result<BTreeMap<String, OriginalTool>, &'static str> {
    let arr = raw.as_array().ok_or(UNSUPPORTED_INPUT)?;
    if arr.len() > MAX_TOOLS {
        return Err(UNSUPPORTED_INPUT);
    }
    let mut map = BTreeMap::new();
    for item in arr {
        let (name, tool) = validate_tool_object(item)?;
        if map.insert(name, tool).is_some() {
            return Err(UNSUPPORTED_INPUT);
        }
    }
    Ok(map)
}

fn validate_tool_object(item: &Value) -> std::result::Result<(String, OriginalTool), &'static str> {
    let obj = item.as_object().ok_or(UNSUPPORTED_INPUT)?;
    if obj.keys().any(|k| k != "type" && k != "function") {
        return Err(UNSUPPORTED_INPUT);
    }
    if obj.get("type").and_then(Value::as_str) != Some("function") {
        return Err(UNSUPPORTED_INPUT);
    }
    let func = obj
        .get("function")
        .and_then(Value::as_object)
        .ok_or(UNSUPPORTED_INPUT)?;
    if func
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "description" | "parameters" | "strict"))
    {
        return Err(UNSUPPORTED_INPUT);
    }
    let name = func
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| valid_tool_name(s))
        .ok_or(UNSUPPORTED_INPUT)?
        .to_owned();
    let description = match func.get("description") {
        None => None,
        Some(v) if v.is_string() => Some(v.clone()),
        Some(_) => return Err(UNSUPPORTED_INPUT),
    };
    let strict = match func.get("strict") {
        None => None,
        Some(v) if v.is_boolean() => Some(v.clone()),
        Some(_) => return Err(UNSUPPORTED_INPUT),
    };
    if let Some(params) = func.get("parameters")
        && (!params.is_object() || !valid_schema_depth(params, 0))
    {
        return Err(UNSUPPORTED_INPUT);
    }
    Ok((
        name,
        OriginalTool {
            description,
            strict,
        },
    ))
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TOOL_NAME_BYTES
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn valid_schema_depth(value: &Value, depth: usize) -> bool {
    if depth > MAX_SCHEMA_DEPTH {
        return false;
    }
    match value {
        Value::Object(map) => {
            if let Some(req) = map.get("required")
                && !req
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
            {
                return false;
            }
            map.values().all(|v| valid_schema_depth(v, depth + 1))
        }
        Value::Array(arr) => arr.iter().all(|v| valid_schema_depth(v, depth + 1)),
        _ => true,
    }
}

fn valid_tool_choice(value: &Value, tools: Option<&BTreeMap<String, OriginalTool>>) -> bool {
    if let Some(mode) = value.as_str() {
        return match mode {
            "none" | "auto" => true,
            "required" => tools.is_some_and(|t| !t.is_empty()),
            _ => false,
        };
    }
    let Some(name) = named_tool_choice(value) else {
        return false;
    };
    tools.is_some_and(|t| t.contains_key(name))
}

fn valid_output_tool_choice(value: &Value, remaining: Option<&BTreeSet<String>>) -> bool {
    if let Some(mode) = value.as_str() {
        return match mode {
            "none" => true,
            "auto" => remaining.is_some(),
            "required" => remaining.is_some_and(|t| !t.is_empty()),
            _ => false,
        };
    }
    let Some(name) = named_tool_choice(value) else {
        return false;
    };
    remaining.is_some_and(|t| t.contains(name))
}

fn named_tool_choice(value: &Value) -> Option<&str> {
    let obj = value.as_object()?;
    if obj.len() != 2 || obj.get("type").and_then(Value::as_str) != Some("function") {
        return None;
    }
    let func = obj.get("function")?.as_object()?;
    if func.len() != 1 {
        return None;
    }
    func.get("name")
        .and_then(Value::as_str)
        .filter(|s| valid_tool_name(s))
}

fn valid_param(key: &str, value: &Value) -> bool {
    match key {
        "temperature" => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && (0.0..=2.0).contains(&n)),
        "top_p" => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && (0.0..=1.0).contains(&n)),
        "presence_penalty" | "frequency_penalty" => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && (-2.0..=2.0).contains(&n)),
        "max_tokens" | "max_completion_tokens" => value
            .as_u64()
            .is_some_and(|n| (1..=MAX_TOKEN_PARAM).contains(&n)),
        "n" => value
            .as_u64()
            .is_some_and(|n| (1..=MAX_N_PARAM).contains(&n)),
        "seed" => value.as_i64().is_some(),
        "parallel_tool_calls" => value.is_boolean(),
        "stop" => match value {
            Value::String(s) => s.len() <= MAX_STOP_BYTES,
            Value::Array(arr) => {
                !arr.is_empty()
                    && arr.len() <= MAX_STOP_SEQUENCES
                    && arr
                        .iter()
                        .all(|v| v.as_str().is_some_and(|s| s.len() <= MAX_STOP_BYTES))
            }
            _ => false,
        },
        "service_tier" => matches!(
            value.as_str(),
            Some("auto" | "default" | "flex" | "priority" | "scale" | "fast" | "ultrafast")
        ),
        "reasoning_effort" => matches!(
            value.as_str(),
            Some("none" | "minimal" | "low" | "medium" | "high" | "xhigh")
        ),
        _ => false,
    }
}

/// Applies top-level field replacements, additions, and deletions while copying
/// every untouched top-level value byte-for-byte from the original JSON payload.
pub(super) fn apply_patch(
    bytes: &[u8],
    patch: &Patch,
) -> std::result::Result<Vec<u8>, &'static str> {
    struct RawObject(Vec<(String, Box<RawValue>)>);

    impl<'de> serde::Deserialize<'de> for RawObject {
        fn deserialize<D: serde::Deserializer<'de>>(
            deserializer: D,
        ) -> std::result::Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = RawObject;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("a JSON object with unique keys")
                }
                fn visit_map<A: MapAccess<'de>>(
                    self,
                    mut map: A,
                ) -> std::result::Result<Self::Value, A::Error> {
                    let mut entries: Vec<(String, Box<RawValue>)> = Vec::with_capacity(8);
                    while let Some((k, v)) = map.next_entry::<String, Box<RawValue>>()? {
                        if entries.iter().any(|(prev, _)| prev == &k) {
                            return Err(de::Error::custom("duplicate key"));
                        }
                        entries.push((k, v));
                    }
                    Ok(RawObject(entries))
                }
            }
            deserializer.deserialize_map(V)
        }
    }

    let RawObject(entries) = serde_json::from_slice(bytes).map_err(|_| UNSUPPORTED_INPUT)?;
    let mut applied = BTreeSet::new();
    let mut out = Vec::with_capacity(bytes.len() + 64);
    out.push(b'{');
    let mut first = true;

    for (key, raw_val) in entries {
        match patch.get(&key) {
            Some(None) => {
                applied.insert(key);
            }
            Some(Some(new_val)) => {
                if !first {
                    out.push(b',');
                }
                first = false;
                serde_json::to_writer(&mut out, &key).map_err(|_| INVALID_OUTPUT)?;
                out.push(b':');
                serde_json::to_writer(&mut out, new_val).map_err(|_| INVALID_OUTPUT)?;
                applied.insert(key);
            }
            None => {
                if !first {
                    out.push(b',');
                }
                first = false;
                serde_json::to_writer(&mut out, &key).map_err(|_| INVALID_OUTPUT)?;
                out.push(b':');
                out.extend_from_slice(raw_val.get().as_bytes());
            }
        }
    }

    for (key, maybe_val) in patch {
        if applied.contains(key) {
            continue;
        }
        if let Some(new_val) = maybe_val {
            if !first {
                out.push(b',');
            }
            first = false;
            serde_json::to_writer(&mut out, key).map_err(|_| INVALID_OUTPUT)?;
            out.push(b':');
            serde_json::to_writer(&mut out, new_val).map_err(|_| INVALID_OUTPUT)?;
        }
    }

    out.push(b'}');
    Ok(out)
}
