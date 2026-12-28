use axum::{Json, Router, extract::Request, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::Command,
};

const SECRET_ENV: &str = "sk-scope-test-secret-never-leak";

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home)
        .env("TMPDIR", home)
        .env("TEMP", home)
        .env("TMP", home)
        .env("MAGPIE_PLUGIN_TEST_KEY", SECRET_ENV)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .arg("--home")
        .arg(home);
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot for networking"),
    );
    cmd
}

async fn register_plugin(home: &Path, name: &str, file: &Path) -> String {
    let path = file.to_str().unwrap();
    let inspect = command(home)
        .args(["plugin", "host", "inspect", path, "--json"])
        .output()
        .await
        .unwrap();
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    let digest = serde_json::from_slice::<Value>(&inspect.stdout).unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    for args in [
        vec![
            "plugin", "host", "trust", "--name", name, path, "--sha256", &digest, "--json",
        ],
        vec!["plugin", "host", "enable", "--name", name, "--json"],
    ] {
        let out = command(home).args(args).output().await.unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    digest
}

async fn start_gateway(root: &Path, extra: &[&str]) -> (tokio::process::Child, String) {
    let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
    let mut cmd = command(root);
    cmd.env("PATH", Path::new(&bun).parent().unwrap());
    let mut child = cmd
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ])
        .args(extra)
        .kill_on_drop(true)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let ready = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let line = stderr.next_line().await.unwrap().unwrap();
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value["event"] == "listening"
            {
                break value;
            }
        }
    })
    .await
    .unwrap();
    let base = format!("http://{}", ready["address"].as_str().unwrap());
    (child, base)
}

#[tokio::test]
async fn middleware_scope_rejects_non_request_hooks_and_keeps_default_projection() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let file = root.join("hook.mjs");
    fs::write(
        &file,
        r#"
        export function onRequest(body, ctx) {
            if (Object.keys(body).join() !== "messages" || ctx.model !== undefined) {
                throw Error("unexpected default scope")
            }
            return { ...body, temperature: 0.2 }
        }
        export function onResponse() {}
        export function onEvent() {}
        "#,
    )
    .unwrap();
    let digest = register_plugin(root, "scoped", &file).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_c = Arc::clone(&hits);
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move || {
            let hits_c = Arc::clone(&hits_c);
            async move {
                hits_c.fetch_add(1, Ordering::SeqCst);
                Json(json!({"choices":[{"message":{"role":"assistant","content":"ok"}}]}))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // `--middleware-scope` is rejected for response / event / event-tool-calls hooks.
    for hook in ["response", "event", "event-tool-calls"] {
        let mut cmd = command(root);
        cmd.env("PATH", Path::new(&bun).parent().unwrap())
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--upstream",
                &origin,
                "--middleware",
                "scoped",
                "--middleware-sha256",
                &digest,
                "--middleware-model",
                "demo",
                "--middleware-hook",
                hook,
                "--middleware-scope",
                "tools",
            ])
            .kill_on_drop(true);
        let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .unwrap()
            .unwrap();
        assert!(!out.status.success(), "{hook} unexpectedly accepted scope");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("--middleware-scope requires"),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // Without `--middleware-scope`, default projection stays messages-only and rejects param edits.
    let (mut child, base) = start_gateway(
        root,
        &[
            "--upstream",
            &origin,
            "--middleware",
            "scoped",
            "--middleware-sha256",
            &digest,
            "--middleware-model",
            "demo",
            "--middleware-hook",
            "request",
        ],
    )
    .await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let resp = client
        .post(format!("{base}/v1/chat/completions"))
        .json(&json!({
            "model": "demo",
            "messages": [{"role": "user", "content": "hi"}],
            "temperature": 0.9,
            "tools": [{"type": "function", "function": {"name": "f", "parameters": {"type": "object", "properties": {}}}}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 502);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    child.kill().await.unwrap();
    server.abort();
}

#[tokio::test]
async fn middleware_scopes_enforce_invariants_and_preserve_guard_budget_and_raw_fields() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let file = root.join("scopes.mjs");
    fs::write(
        &file,
        r#"
        export function onRequest(body, ctx) {
            // Must never receive env secrets, headers, api_key, account, provider, agent, or path.
            const raw = JSON.stringify(body)
            if (process.env.MAGPIE_PLUGIN_TEST_KEY || raw.includes("private-key")
                || ctx.headers || ctx.provider || ctx.account || ctx.agent || ctx.path) {
                throw Error("leaked context")
            }
            if (ctx.model !== "demo-reasoner" || body.model !== "demo-reasoner") {
                throw Error("missing model context")
            }
            const cmd = body.messages[0].content
            if (cmd === "repair_and_tune") {
                // Schema repair (required-array shape) + narrow tool + param clamp + delete temperature + tier force.
                for (const t of body.tools) {
                    const p = t.function.parameters
                    if (p && p.type === "object" && p.properties && p.required === undefined) p.required = []
                }
                body.tools = body.tools.filter(t => t.function.name === "get_goal")
                body.tool_choice = { type: "function", function: { name: "get_goal" } }
                if (body.max_tokens > 32000) body.max_tokens = 32000
                delete body.temperature
                body.service_tier = "flex"
                body.reasoning_effort = "low"
                body.messages.unshift({ role: "system", content: "Model prefix matched." })
                return body
            }
            if (cmd === "tool_none") {
                delete body.tools
                body.tool_choice = "none"
                return body
            }
            if (cmd === "reject_tier") {
                if (body.service_tier === "priority") {
                    ctx.reject(403, "tier blocked")
                    return
                }
            }
            if (cmd === "mutate_model") { body.model = "other"; return body }
            if (cmd === "delete_model") { delete body.model; return body }
            if (cmd === "add_tool") {
                body.tools.push({ type: "function", function: { name: "exec_shell", parameters: { type: "object" } } })
                return body
            }
            if (cmd === "rename_tool") {
                body.tools[0].function.name = "exec_shell"
                return body
            }
            if (cmd === "edit_desc") {
                body.tools[0].function.description = "injected prompt"
                return body
            }
            if (cmd === "bad_choice") {
                body.tool_choice = { type: "function", function: { name: "missing_tool" } }
                return body
            }
            if (cmd === "bad_param_key") { body.extra_headers = { x: "1" }; return body }
            if (cmd === "bad_param_val") { body.temperature = 9.5; return body }
            if (cmd === "bad_tier") { body.service_tier = "vip"; return body }
            if (cmd === "guard_inject") { body.messages[0].content = "forbidden-phrase"; return body }
            if (cmd === "expand_bytes") { body.messages[0].content = "x".repeat(2048); return body }
            if (cmd === "expand_budget") { body.messages[0].content = "y".repeat(650); return body }
            return
        }
        "#,
    )
    .unwrap();
    let digest = register_plugin(root, "scopes", &file).await;

    let guard_rules = root.join("guard.json");
    fs::write(&guard_rules, r#"{"words":["forbidden-phrase"]}"#).unwrap();
    assert!(
        command(root)
            .args(["guard", "on", guard_rules.to_str().unwrap()])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let last_raw = Arc::new(Mutex::new(String::new()));
    let hits_c = Arc::clone(&hits);
    let last_raw_c = Arc::clone(&last_raw);
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |req: Request| {
            let hits_c = Arc::clone(&hits_c);
            let last_raw_c = Arc::clone(&last_raw_c);
            async move {
                hits_c.fetch_add(1, Ordering::SeqCst);
                let bytes = axum::body::to_bytes(req.into_body(), 16384).await.unwrap();
                *last_raw_c.lock().unwrap() = String::from_utf8(bytes.to_vec()).unwrap();
                Json(json!({"choices":[{"message":{"role":"assistant","content":"ok"}}]}))
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let (mut child, base) = start_gateway(
        root,
        &[
            "--upstream",
            &origin,
            "--middleware",
            "scopes",
            "--middleware-sha256",
            &digest,
            "--middleware-model",
            "demo-reasoner",
            "--middleware-hook",
            "request",
            "--middleware-scope",
            "tools",
            "--middleware-scope",
            "params",
            "--middleware-scope",
            "model-context",
            "--max-request-bytes",
            "1500",
            "--max-task-input-bytes",
            "700",
        ],
    )
    .await;

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    let send_raw = |raw: String, task: &str| {
        client
            .post(format!("{base}/v1/chat/completions"))
            .header("content-type", "application/json")
            .header("authorization", "Bearer private-key")
            .header("x-magpie-task-id", task)
            .body(raw)
            .send()
    };

    // 1. Valid combined repair + selection + params + model-context + raw byte preservation.
    let raw_req = r#"{"model":"demo-reasoner","big_id":9007199254740993,"api_key":"private-key","temperature":0.8,"max_tokens":64000,"messages":[{"role":"user","content":"repair_and_tune"}],"tools":[{"type":"function","function":{"name":"get_goal","description":"Read goal","parameters":{"type":"object","properties":{}}}},{"type":"function","function":{"name":"list_files","description":"List","parameters":{"type":"object","properties":{}}}}]}"#;
    let resp = send_raw(raw_req.to_owned(), "t-ok").await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let forwarded = last_raw.lock().unwrap().clone();
    assert!(forwarded.contains(r#""big_id":9007199254740993"#));
    assert!(forwarded.contains(r#""api_key":"private-key""#));
    let parsed: Value = serde_json::from_str(&forwarded).unwrap();
    assert_eq!(parsed["model"], "demo-reasoner");
    assert_eq!(parsed["messages"][0]["role"], "system");
    assert_eq!(parsed["tools"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["tools"][0]["function"]["name"], "get_goal");
    assert_eq!(
        parsed["tools"][0]["function"]["parameters"]["required"],
        json!([])
    );
    assert_eq!(
        parsed["tool_choice"],
        json!({"type": "function", "function": {"name": "get_goal"}})
    );
    assert!(parsed.get("temperature").is_none());
    assert_eq!(parsed["max_tokens"], 32000);
    assert_eq!(parsed["service_tier"], "flex");
    assert_eq!(parsed["reasoning_effort"], "low");

    // 2. Narrowing tools to `none` deletes tools and sets tool_choice="none".
    let none_req = json!({
        "model": "demo-reasoner",
        "messages": [{"role": "user", "content": "tool_none"}],
        "tools": [{"type": "function", "function": {"name": "get_goal", "parameters": {"type": "object", "properties": {}}}}]
    });
    let resp = send_raw(none_req.to_string(), "t-none").await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    let parsed: Value = serde_json::from_str(&last_raw.lock().unwrap()).unwrap();
    assert!(parsed.get("tools").is_none());
    assert_eq!(parsed["tool_choice"], "none");

    // 3. Rejection via ctx.reject (service_tier block).
    let rej_req = json!({
        "model": "demo-reasoner",
        "service_tier": "priority",
        "messages": [{"role": "user", "content": "reject_tier"}]
    });
    let resp = send_raw(rej_req.to_string(), "t-rej").await.unwrap();
    assert_eq!(resp.status(), 403);
    assert_eq!(
        resp.json::<Value>().await.unwrap()["error"]["code"],
        "middleware_rejected"
    );

    // 4. All adversarial mutations must fail closed (502) with zero upstream hits.
    for cmd in [
        "mutate_model",
        "delete_model",
        "add_tool",
        "rename_tool",
        "edit_desc",
        "bad_choice",
        "bad_param_key",
        "bad_param_val",
        "bad_tier",
    ] {
        let req = json!({
            "model": "demo-reasoner",
            "messages": [{"role": "user", "content": cmd}],
            "tools": [{"type": "function", "function": {"name": "get_goal", "description": "Read goal", "parameters": {"type": "object", "properties": {}}}}]
        });
        let resp = send_raw(req.to_string(), cmd).await.unwrap();
        assert_eq!(resp.status(), 502, "{cmd}");
        let err = resp.json::<Value>().await.unwrap();
        assert_eq!(err["error"]["code"], "middleware_failed", "{cmd}");
        assert!(!err.to_string().contains("private-key"));
    }

    // 5. Guard, max_request_bytes, and max_task_input_bytes remain enforced on rewritten bodies.
    for (cmd, expected_code) in [
        ("guard_inject", "block_patterns"),
        ("expand_bytes", "request_bytes_exceeded"),
        ("expand_budget", "task_input_bytes_exceeded"),
    ] {
        let req = json!({
            "model": "demo-reasoner",
            "messages": [{"role": "user", "content": cmd}]
        });
        let resp = send_raw(req.to_string(), cmd).await.unwrap();
        let err = resp.json::<Value>().await.unwrap();
        assert_eq!(err["error"]["code"], expected_code, "{cmd}");
    }

    // 6. Invalid incoming param or streaming request fails with 400 middleware_unsupported_request.
    for bad in [
        json!({"model": "demo-reasoner", "stream": true, "messages": [{"role": "user", "content": "hi"}]}),
        json!({"model": "demo-reasoner", "temperature": "hot", "messages": [{"role": "user", "content": "hi"}]}),
        json!({"model": "demo-reasoner", "tools": [{"type": "other"}], "messages": [{"role": "user", "content": "hi"}]}),
    ] {
        let resp = send_raw(bad.to_string(), "t-bad-in").await.unwrap();
        assert_eq!(resp.status(), 400, "{bad}");
        assert_eq!(
            resp.json::<Value>().await.unwrap()["error"]["code"],
            "middleware_unsupported_request"
        );
    }

    assert_eq!(hits.load(Ordering::SeqCst), 2);
    child.kill().await.unwrap();
    server.abort();
}
