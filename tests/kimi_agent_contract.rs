//! Static transcription of agent-kimi-desktop 0.1.8, package/agent-routing.mjs.
//! Archive SHA-256 2083acf041171db2dd57c2def5e09aa08ab110338f8a665ed81665d48848f023.
//! Review with tar -xOf <archive> package/agent-routing.mjs, then run
//! cargo +1.101.0 test --offline --locked --test kimi_agent_contract.
//! Rows overlay synthetic valid arguments or parameters. Roles represent new
//! Work profiles before binding. Native and existing preserve the subtype.
//! This tests the adapter contract only. Gateway routing requires a bound profile.
use magpie_rust::kimi_desktop::Role;
use serde_json::{Value, json};

fn matrix() -> Value {
    serde_json::from_str(include_str!("fixtures/kimi_agent.json")).unwrap()
}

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
    let schema = &mut tool["function"]["parameters"];
    schema["properties"]["model"] =
        json!({"type":"string","enum":["primary","secondary","native"]});
    schema["required"]
        .as_array_mut()
        .unwrap()
        .retain(|v| v != "model");
    true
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
        let schema = &tool["function"]["parameters"];
        assert_eq!(schema["required"], json!(["prompt", "description"]));
        assert_eq!(
            schema["properties"]["model"],
            json!({"type":"string","enum":["primary","secondary","native"]})
        );
        assert_eq!(
            schema["properties"]["subagent_type"],
            json!({"type":"string"})
        );
    }
}
