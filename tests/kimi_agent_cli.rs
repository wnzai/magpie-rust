use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

const ROLES: &str = r#"{"primary":{"model":"demo/alpha","contextTokens":10,"reasoningEffort":"low"},"secondary":{"model":"demo/alpha","contextTokens":20}}"#;

fn run(action: &str, roles: &str, input: &Value) -> Value {
    let out = invoke(action, roles, &[], input.to_string().as_bytes());
    assert!(
        out.status.success(),
        "{action}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn chat() -> Value {
    let agent = json!({"type":"function","function":{"name":"Agent","parameters":{
        "type":"object","properties":{"prompt":{"type":"string"},"description":{"type":"string"},
        "subagent_type":{"type":"string"}},"required":["prompt","description"]}}});
    let mut other = agent.clone();
    other["function"]["name"] = json!("Task");
    let mut invalid = agent.clone();
    invalid["function"]["parameters"]["required"] = json!(["prompt"]);
    let mut old = agent.clone();
    old["function"]["parameters"]["properties"]["model"] = json!({"type":"number"});
    old["function"]["parameters"]["required"] = json!(["prompt", "model", "description"]);
    json!({"model":"demo/alpha","messages":[{"role":"user","content":"hello"}],
        "tools":[other,agent,invalid,old]})
}

#[test]
fn prepare_only_updates_valid_agent_schemas() {
    let mut expected = chat();
    let mut result = run("prepare", ROLES, &expected);
    assert_eq!(result, run("prepare", ROLES, &result));
    for index in [1, 3] {
        let f = &mut result["tools"][index]["function"];
        let description = f.as_object_mut().unwrap().remove("description").unwrap();
        assert!(description.as_str().unwrap().contains("Available models"));
        let hint = f["parameters"]["properties"]["model"]
            .as_object_mut()
            .unwrap()
            .remove("description")
            .unwrap();
        assert!(hint.as_str().unwrap().contains("secondary"));
        let schema = &mut expected["tools"][index]["function"]["parameters"];
        schema["properties"]["model"] =
            json!({"type":"string","enum":["primary","secondary","native"]});
        schema["required"] = json!(["prompt", "description"]);
    }
    assert_eq!(result, expected);
}

fn call(id: &str, name: &str, extra: Value) -> Value {
    let mut args = json!({"prompt":"task","description":"summary"});
    args.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}})
}

fn message() -> Value {
    json!({"role":"assistant","content":null,"tool_calls":[
        call("a","Agent",json!({})),
        call("b","Task",json!({"model":"primary"})),
        call("c","Agent",json!({"model":"primary","subagent_type":"Explore"})),
        call("d","Agent",json!({"model":"other"})),
        call("e","Agent",json!({"model":"native","subagent_type":"Explore"})),
        call("f","Agent",json!({"model":"secondary","subagent_type":"Explore"})),
        call("g","Agent",json!({"model":"primary","resume":"prior","subagent_type":"Explore"})),
        call("h","Agent",json!({"model":"secondary","fork":true})),
        call("i","Agent",json!({"subagent_type":"Explore"}))
    ]})
}

#[test]
fn route_mixed_calls_preserves_existing_sessions_and_native_subtypes() {
    let args = json!({"prompt":"task","description":"summary"});
    let native = json!({"prompt":"task","description":"summary","subagent_type":"Explore"});
    let secondary = "/agent/kimi-secondary/v1/chat/completions";
    assert_eq!(
        run("route", ROLES, &message()),
        json!({"routes":[
            {"id":"a","role":"secondary","model":"demo/alpha","path":secondary,"arguments":args},
            {"id":"c","role":"primary","model":"demo/alpha","path":"/agent/kimi-primary/v1/chat/completions","arguments":args},
            {"id":"e","role":"native","arguments":native},
            {"id":"f","role":"secondary","model":"demo/alpha","path":secondary,"arguments":args},
            {"id":"g","role":"existing","arguments":{"prompt":"task","description":"summary","resume":"prior","subagent_type":"Explore"}},
            {"id":"h","role":"existing","arguments":{"prompt":"task","description":"summary","fork":true}},
            {"id":"i","role":"native","arguments":native}
        ]})
    );
}

#[test]
fn primary_alone_leaves_tools_unchanged_and_routes_empty() {
    let roles = r#"{"primary":{"model":"demo/alpha","contextTokens":10,"reasoningEffort":"low"}}"#;
    let body = chat();
    assert_eq!(run("prepare", roles, &body), body);
    assert_eq!(run("route", roles, &message()), json!({"routes":[]}));
}

fn invoke(action: &str, roles: &str, flags: &[&str], input: &[u8]) -> std::process::Output {
    let home = tempfile::tempdir().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .current_dir(home.path())
        .arg("--home")
        .arg(home.path());
    for key in ["HOME", "USERPROFILE", "TMPDIR", "TMP", "TEMP", "PATH"] {
        cmd.env(key, home.path());
    }
    #[cfg(windows)]
    cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    let mut child = cmd
        .env("MAGPIE_RUST_KIMI_ROLES", roles)
        .args(["agent", "kimi-work", action])
        .args(flags)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn route_chat_stream_atomically() {
    let args = r#"{"prompt":"你好","description":"test"}"#;
    let call =
        |id: &str| json!({"id":id,"type":"function","function":{"name":"Agent","arguments":args}});
    let expected = run(
        "route",
        ROLES,
        &json!({"role":"assistant","tool_calls":[call("a"),call("b")]}),
    );
    let mut first = call("b");
    first["index"] = json!(1);
    first["function"] = json!({"name":"Ag","arguments":"{"});
    let mut second = call("a");
    second["index"] = json!(0);
    let frame = |calls: Value, reason: Value| {
        format!(
            "data: {}\r\n\r\n",
            json!({"choices":[{"index":0,"delta":{"tool_calls":calls},"finish_reason":reason}]})
        )
    };
    let start = frame(json!([first, second]), Value::Null);
    let end = frame(
        json!([{"index":1,"function":{"name":"ent","arguments":&args[1..]}}]),
        json!("tool_calls"),
    );
    let body = format!(": heartbeat\n\n{start}{end}data: [DONE]\n\n");
    let stream = |raw: &str| invoke("route", ROLES, &["--sse"], raw.as_bytes());
    let out = stream(&body);
    assert!(out.status.success(), "{:?}", out.stderr);
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        expected
    );
    let usage = "data: {\"choices\":[],\"usage\":{\"total_tokens\":10}}\n\n";
    let with_usage = format!("\u{feff}{start}{end}{usage}data: [DONE]\n\n\n");
    for variant in [with_usage, body.replace("\r\n", "\n").replace('\n', "\r")] {
        let out = stream(&variant);
        assert!(out.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap(),
            expected
        );
    }
    let plain = "data: {\"choices\":[{\"index\":0,\ndata: \"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
    assert_eq!(
        serde_json::from_slice::<Value>(&stream(plain).stdout).unwrap(),
        json!({"routes":[]})
    );
    for bad in [
        format!("\u{feff}event: error\n{start}{end}data: [DONE]\n\n"),
        format!(
            "{}{}data: [DONE]\n\n",
            start.replacen('{', "{\"id\":\"one\",", 1),
            end.replacen('{', "{\"id\":\"two\",", 1)
        ),
        body.replace("\"index\":1", "\"index\":2"),
        body.replace(
            "\"finish_reason\":\"tool_calls\"",
            "\"finish_reason\":\"length\"",
        ),
        body.replace(
            "data: [DONE]",
            "data: {\"error\":{\"message\":\"private-marker\"}}\n\ndata: [DONE]",
        ),
        start.clone(),
        format!("{start}{end}"),
        format!("{start}data: [DONE]\n\n"),
        body.replace("tool_calls\"", "length\""),
        body.replace("\"b\"", "\"a\""),
        body.replace("data: [DONE]", "event: error\ndata: [DONE]"),
        body.replace("\"choices\":[", "\"choices\":[{}, "),
        body.trim_end().to_owned(),
        format!("{body}data: {{}}\n\n"),
        body.replace("你好", "\\x"),
        " ".repeat(8 * 1024 * 1024 + 1),
    ] {
        let out = stream(&bad);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-marker"));
    }
}
