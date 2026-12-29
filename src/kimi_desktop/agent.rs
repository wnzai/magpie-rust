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
    Route,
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
        let Ok((mut input, false)) = parse_json_checking_duplicates(&bytes) else {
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
            Self::Route => {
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
