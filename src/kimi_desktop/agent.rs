//! Stateless bridge for Agent tools in agent-kimi-desktop 0.1.8.
//! The host owns task execution, native profiles and existing bindings.
use super::{Role, Roles};
use crate::block_patterns::parse_json_checking_duplicates;
use serde_json::{Value, json};
use std::io::Read;
const MENU: &str = "primary or secondary replaces subagent_type. Omit both fields for secondary. Use native or omit model to keep a supplied subagent_type. Resume and fork preserve the original binding.";

enum Selection {
    Worker(Role),
    Native,
    Existing,
    Unchanged,
}

fn select(args: &Value) -> Selection {
    if !args["prompt"].is_string() || !args["description"].is_string() {
        return Selection::Unchanged;
    }
    let selection = match args.get("model") {
        None if args.get("subagent_type").is_some() => Selection::Native,
        None => Selection::Worker(Role::Secondary),
        Some(model) => match model.as_str() {
            Some("primary") => Selection::Worker(Role::Primary),
            Some("secondary") => Selection::Worker(Role::Secondary),
            Some("native") => Selection::Native,
            _ => return Selection::Unchanged,
        },
    };
    if args["resume"].as_str().is_some_and(|id| !id.is_empty()) || args["fork"] == true {
        return Selection::Existing;
    }
    selection
}

fn prepare(tool: &mut Value) -> bool {
    let schema = &tool["function"]["parameters"];
    let Some(required) = schema["required"].as_array() else {
        return false;
    };
    if tool["type"] != "function"
        || tool["function"]["name"] != "Agent"
        || schema["type"] != "object"
        || !["prompt", "description"].iter().all(|key| {
            schema["properties"][*key]["type"] == "string" && required.iter().any(|v| v == key)
        })
    {
        return false;
    }
    let f = &mut tool["function"];
    let desc = f["description"].as_str().unwrap_or_default();
    let mut lines = Vec::new();
    let mut skip = false;
    for line in desc.lines() {
        if line.trim_end() == "Available models (pass via model):" {
            skip = true;
            continue;
        }
        if skip && line.starts_with('-') {
            continue;
        }
        skip = false;
        lines.push(line);
    }
    let mut text = lines.join("\n");
    if !text.is_empty() {
        text.push('\n')
    }
    text.push_str("Available models (pass via model):\n- ");
    text.push_str(MENU);
    f["description"] = Value::String(text);
    let schema = &mut tool["function"]["parameters"];
    schema["properties"]["model"] =
        json!({"type":"string","enum":["primary","secondary","native"],"description":MENU});
    schema["required"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "model");
    true
}

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    /// Add the optional role selector to matching Agent tools in a Chat request.
    Prepare,
    /// Resolve an assistant message's complete tool calls without running any tool.
    Route {
        /// Read a complete Chat Completions event stream from stdin.
        #[arg(long)]
        sse: bool,
    },
}

#[derive(Default)]
struct Call {
    id: Option<String>,
    name: String,
    arguments: String,
    function: bool,
}

fn stream_message(bytes: &[u8]) -> Result<Value, &'static str> {
    const INVALID: &str = "Invalid or incomplete Chat SSE";
    let raw = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let normalized;
    let mut rest = if raw.contains('\r') {
        normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        raw
    };
    let mut calls = std::collections::BTreeMap::<u64, Call>::new();
    let mut finished = false;
    let mut done = false;
    let mut response_id = None;
    // Only dispatch complete events. A final unframed [DONE] is truncated.
    while let Some((event, tail)) = rest.split_once("\n\n") {
        rest = tail;
        if event.lines().any(|line| {
            line.strip_prefix("event:")
                .is_some_and(|v| v.trim() == "error")
        }) {
            return Err(INVALID);
        }
        let Some((event_name, data)) = crate::privacy::parse_sse_event(event) else {
            if event
                .lines()
                .all(|line| line.is_empty() || line.starts_with(':'))
            {
                continue;
            }
            return Err(INVALID);
        };
        if done || event_name == Some("error") {
            return Err(INVALID);
        }
        if data == "[DONE]" {
            if !finished {
                return Err(INVALID);
            }
            done = true;
            continue;
        }
        let Ok((chunk, false)) = parse_json_checking_duplicates(data.as_bytes()) else {
            return Err(INVALID);
        };
        if !chunk["error"].is_null() || chunk["type"] == "error" {
            return Err(INVALID);
        }
        if let Some(id) = chunk.get("id") {
            let id = id.as_str().ok_or(INVALID)?;
            if response_id.as_deref().is_some_and(|prev| prev != id) {
                return Err(INVALID);
            }
            response_id.get_or_insert_with(|| id.to_owned());
        }
        let choices = chunk["choices"].as_array().ok_or(INVALID)?;
        if choices.is_empty() && chunk["usage"].is_object() {
            continue;
        }
        let [choice] = choices.as_slice() else {
            return Err(INVALID);
        };
        let delta = &choice["delta"];
        if finished
            || choice["index"] != 0
            || !delta.is_object()
            || (!delta["role"].is_null() && delta["role"] != "assistant")
        {
            return Err(INVALID);
        }
        if !delta["tool_calls"].is_null() {
            for part in delta["tool_calls"].as_array().ok_or(INVALID)? {
                let index = part["index"].as_u64().ok_or(INVALID)?;
                let call = calls.entry(index).or_default();
                if !part["id"].is_null() {
                    let id = part["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or(INVALID)?;
                    if call.id.replace(id.to_owned()).is_some() {
                        return Err(INVALID);
                    }
                }
                if !part["type"].is_null() {
                    if part["type"] != "function" {
                        return Err(INVALID);
                    }
                    call.function = true;
                }
                let f = &part["function"];
                if !f.is_null() && !f.is_object() {
                    return Err(INVALID);
                }
                for (key, target) in [("name", &mut call.name), ("arguments", &mut call.arguments)]
                {
                    if !f[key].is_null() {
                        target.push_str(f[key].as_str().ok_or(INVALID)?)
                    }
                }
            }
        }
        if !choice["finish_reason"].is_null() {
            let expected = if calls.is_empty() {
                "stop"
            } else {
                "tool_calls"
            };
            if choice["finish_reason"] != expected {
                return Err(INVALID);
            }
            finished = true;
        }
    }
    if !done
        || !rest
            .lines()
            .all(|line| line.is_empty() || line.starts_with(':'))
    {
        return Err(INVALID);
    }
    let mut ids = std::collections::HashSet::new();
    let mut tools = Vec::new();
    for (expected, (index, call)) in calls.into_iter().enumerate() {
        let id = call.id.ok_or(INVALID)?;
        if index != expected as u64
            || !call.function
            || call.name.is_empty()
            || !ids.insert(id.clone())
            || !matches!(
                parse_json_checking_duplicates(call.arguments.as_bytes()),
                Ok((Value::Object(_), false))
            )
        {
            return Err(INVALID);
        }
        tools.push(json!({"id":id,"type":"function","function":{"name":call.name,"arguments":call.arguments}}));
    }
    Ok(json!({"role":"assistant","tool_calls":tools}))
}

impl Action {
    pub(crate) fn run(self) -> Result<(), String> {
        const LIMIT: u64 = 8 * 1024 * 1024;
        let mut bytes = Vec::new();
        std::io::stdin()
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read Kimi input")?;
        if bytes.len() as u64 > LIMIT {
            return Err("Kimi input exceeds 8 MiB".into());
        }
        let mut input = if matches!(self, Self::Route { sse: true }) {
            stream_message(&bytes)?
        } else if let Ok((value, false)) = parse_json_checking_duplicates(&bytes) {
            value
        } else {
            return Err("Expected one JSON object without duplicate keys".into());
        };
        if !input.is_object() {
            return Err("Expected a JSON object".into());
        }
        let roles = Roles::load()?.filter(|r| r.bindings.get("secondary").is_some());
        let result = match self {
            Self::Prepare => {
                if roles.is_some()
                    && let Some(tools) = input.get_mut("tools").and_then(Value::as_array_mut)
                {
                    for tool in tools {
                        prepare(tool);
                    }
                }
                input
            }
            Self::Route { .. } => {
                if input["role"] != "assistant" {
                    return Err("Expected a complete assistant message".into());
                }
                let routes = match roles {
                    Some(r) => r.routes(&input)?,
                    None => Vec::new(),
                };
                json!({"routes":routes})
            }
        };
        println!("{result}");
        Ok(())
    }
}

impl Roles {
    fn routes(&self, message: &Value) -> Result<Vec<Value>, &'static str> {
        let mut routes = Vec::new();
        let mut ids = std::collections::HashSet::new();
        if message["tool_calls"].is_null() {
            return Ok(routes);
        }
        for call in message["tool_calls"]
            .as_array()
            .ok_or("Expected tool_calls array")?
        {
            let id = call["id"].as_str().filter(|s| !s.is_empty());
            if let Some(id) = id
                && !ids.insert(id)
            {
                return Err("Duplicate tool call ID");
            }
            if call["type"] != "function" || call["function"]["name"] != "Agent" {
                continue;
            }
            let Some(raw) = call["function"]["arguments"].as_str() else {
                continue;
            };
            let Ok((mut args, false)) = parse_json_checking_duplicates(raw.as_bytes()) else {
                continue;
            };
            let role = match select(&args) {
                Selection::Worker(Role::Primary) => "primary",
                Selection::Worker(Role::Secondary) => "secondary",
                Selection::Existing => "existing",
                Selection::Native => "native",
                Selection::Unchanged | Selection::Worker(Role::Unscoped) => continue,
            };
            let mut plan = json!({"id":id.ok_or("Missing Agent call ID")?,"role":role});
            let fields = args.as_object_mut().ok_or("Expected Agent arguments")?;
            fields.remove("model");
            if matches!(role, "primary" | "secondary") {
                fields.remove("subagent_type");
                plan["model"] = self.bindings[role]["model"].clone();
                plan["path"] = json!(format!("/agent/kimi-{role}/v1/chat/completions"));
            }
            plan["arguments"] = args;
            routes.push(plan);
        }
        Ok(routes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn matrix() -> Value {
        serde_json::from_str(include_str!("../../tests/fixtures/kimi_agent.json")).unwrap()
    }

    #[test]
    fn agent_selection() {
        for row in matrix()["calls"].as_array().unwrap() {
            let mut args = json!({"prompt":"task","description":"summary"});
            args.as_object_mut()
                .unwrap()
                .extend(row[0].as_object().unwrap().clone());
            let result = match select(&args) {
                Selection::Worker(Role::Primary) => "primary",
                Selection::Worker(Role::Secondary) => "secondary",
                Selection::Worker(Role::Unscoped) => panic!("unexpected unscoped worker"),
                Selection::Native => "native",
                Selection::Existing => "existing",
                Selection::Unchanged => "unchanged",
            };
            assert_eq!(row[1], result, "{args}");
        }
    }

    #[test]
    fn optional_model_schema() {
        for row in matrix()["schemas"].as_array().unwrap() {
            let mut tool = json!({"type":"function","function":{"name":"Agent","parameters":{
            "type":"object","properties":{"prompt":{"type":"string"},"description":{"type":"string"},
            "model":{"type":"number"},"subagent_type":{"type":"string"}},
            "required":["prompt","model","description"]}}});
            for (key, value) in row[0].as_object().unwrap() {
                if key == "name" {
                    tool["function"]["name"] = value.clone();
                } else {
                    tool["function"]["parameters"][key] = value.clone();
                }
            }
            let original = tool.clone();
            assert_eq!(row[1], prepare(&mut tool), "{original}");
            if row[1] == false {
                assert_eq!(tool, original);
                continue;
            }
            let once = tool.clone();
            assert!(prepare(&mut tool));
            assert_eq!(tool, once);
            let schema = &tool["function"]["parameters"];
            assert_eq!(schema["required"], json!(["prompt", "description"]));
            assert_eq!(
                schema["properties"]["model"],
                json!({"type":"string","enum":["primary","secondary","native"],"description":MENU})
            );
            assert_eq!(
                schema["properties"]["subagent_type"],
                json!({"type":"string"})
            );
        }
    }
}
