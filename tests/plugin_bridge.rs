use axum::{
    Json, Router,
    extract::Request,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    process::Command,
};

const MODEL: &str = "laboratory/smoke/echo";
const KEY: &str = "sk-magpie-key-test-value";

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_PLUGIN_TEST_KEY", KEY)
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .arg("--home")
        .arg(home);
    // Windows expands %SystemRoot% in registered DLL paths when opening sockets.
    // Keep the rest of the parent environment isolated (rust-lang/rust#114737).
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot for networking"),
    );
    cmd
}

#[cfg(windows)]
#[test]
fn isolated_child_preserves_windows_socket_environment() {
    let home = tempfile::tempdir().unwrap();
    let cmd = command(home.path());
    let env: std::collections::BTreeMap<_, _> = cmd.as_std().get_envs().collect();
    assert_eq!(
        env.get(std::ffi::OsStr::new("SystemRoot"))
            .copied()
            .flatten(),
        std::env::var_os("SystemRoot").as_deref()
    );
    assert_eq!(env.len(), 5);
}

async fn plugin(home: &Path, args: &[&str], success: bool) -> Value {
    let out = command(home)
        .arg("plugin")
        .args(args)
        .arg("--json")
        .output()
        .await
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let bytes = if success { out.stdout } else { out.stderr };
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!result.to_string().contains(KEY));
    result
}

async fn provider_editor(home: &Path, request: Value) -> Value {
    let mut child = command(home)
        .args(["provider", "editor"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(request.to_string().as_bytes())
        .await
        .unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn inventory_reads_only_metadata_and_redacts_untrusted_values() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/magpie");
    assert_eq!(plugin(home.path(), &["list"], true).await["found"], false);
    fs::create_dir_all(&dir).unwrap();
    let inventory = json!({
        "plugins":[
            {"spec":"@scope/package","options":{"key":"not-for-printing"}},
            {"spec":"/hidden-home/alias.middleware.js","off":true,"autoUpdate":"off"},
            {"spec":"git+https://not-for-printing@example.invalid/pkg?token=not-for-printing"}
        ],
        "config":{"secret":"not-for-printing"},
        "left":[{"package":"removed"}]
    });
    fs::write(dir.join("plugins.json"), inventory.to_string()).unwrap();
    fs::write(dir.join("plugin-auth.json"), "not valid JSON").unwrap();
    fs::write(
        dir.join("plugin-providers.json"),
        json!([
            {"spec":"@scope/package","id":"example","signedIn":true,"accountId":"not-for-printing"},
            {"spec":"removed","id":"old","signedIn":false}
        ])
        .to_string(),
    )
    .unwrap();
    let result = plugin(home.path(), &["list"], true).await;
    assert_eq!(result["plugins"].as_array().unwrap().len(), 3);
    assert_eq!(result["plugins"][0]["name"], "@scope/package");
    assert_eq!(
        result["plugins"][0]["cached_providers"],
        json!([{"id":"example","signed_in":true}])
    );
    assert_eq!(result["provider_cache"], "last_seen");
    assert_eq!(result["plugins"][1]["kind"], "middleware");
    assert_eq!(result["plugins"][1]["enabled"], false);
    assert_eq!(result["plugins"][1]["auto_update"], "off");
    assert_eq!(result["plugins"][2]["name"], Value::Null);
    assert!(!result.to_string().contains("not-for-printing"));
    assert!(!result.to_string().contains("hidden-home"));
    assert!(!home.path().join(".config/magpie-rust").exists());
    fs::write(dir.join("plugins.json"), "malformed not-for-printing").unwrap();
    let result = plugin(home.path(), &["list"], false).await;
    assert!(!result.to_string().contains("not-for-printing"));
}

#[tokio::test]
async fn rejects_unsafe_origins_and_redacts_discovery_failures() {
    let home = tempfile::tempdir().unwrap();
    for url in [
        "http://localhost:3425",
        "https://127.0.0.1:3425",
        "http://127.0.0.1",
        "http://127.0.0.1:0",
        "http://127.0.0.1:8787",
        "http://0.0.0.0:3425",
        "http://192.0.2.1:3425",
        "http://[::]:3425",
        "http://127.0.0.1:3425/v1",
        "http://127.0.0.1:3425?secret=hidden",
        "http://hidden@127.0.0.1:3425",
        "http://127.0.0.1:3425#hidden",
        "http://127.1:3425",
    ] {
        let result = plugin(home.path(), &["discover", "--gateway", url], false).await;
        assert!(!result.to_string().contains("hidden"));
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/v1/models",
        get(|| async {
            (
                StatusCode::FOUND,
                [("location", "http://127.0.0.1:1/hidden")],
                "hidden",
            )
        }),
    );
    let _server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let result = plugin(home.path(), &["discover", "--gateway", &origin], false).await;
    assert_eq!(result["error"], "gateway redirect refused");
    assert!(!home.path().join(".config/magpie-rust").exists());
}

async fn catalog(headers: HeaderMap) -> impl IntoResponse {
    if headers["authorization"] != format!("Bearer {KEY}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"secret upstream text"})),
        );
    }
    let entries = [
        MODEL,
        "group/demo",
        "bare",
        "auto/any",
        "vendor/../x",
        "vendor/sk-private",
    ];
    let rows: Vec<_> = entries
        .iter()
        .map(|id| {
            json!({
                "id":id,"object":"model","magpie_label":"private label",
                "owned_by":id.split('/').next(),
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(json!({"object":"list","data":rows,"has_more":false})),
    )
}

async fn chat(request: Request) -> impl IntoResponse {
    let (parts, body) = request.into_parts();
    let bytes = axum::body::to_bytes(body, 4096).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["model"], MODEL);
    assert_eq!(parts.headers["authorization"], format!("Bearer {KEY}"));
    for name in [
        "x-api-key",
        "cookie",
        "x-custom-secret",
        "x-magpie-agent",
        "x-magpie-task-id",
    ] {
        assert!(!parts.headers.contains_key(name));
    }
    assert!(parts.uri.query().is_none());
    let mut response = match value["messages"][0]["content"].as_str().unwrap() {
        "error" => (StatusCode::BAD_REQUEST,Json(json!({"error":"fixture"}))).into_response(),
        "redirect" => (StatusCode::TEMPORARY_REDIRECT,[("location","http://127.0.0.1:1/hidden")]).into_response(),
        "stream" => ([("content-type","text/event-stream")],
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").into_response(),
        "truncated" => ([("content-type","text/event-stream")],
            "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n").into_response(),
        _ => Json(json!({"choices":[{"message":{"content":"ok"}}]})).into_response(),
    };
    response
        .headers_mut()
        .insert("set-cookie", "private".parse().unwrap());
    response
}

async fn start_gateway(
    root: &Path,
    extra: &[&str],
) -> (
    tokio::process::Child,
    tokio::io::Lines<BufReader<tokio::process::ChildStderr>>,
    String,
) {
    let mut cmd = command(root);
    if extra.contains(&"--middleware") {
        let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
        cmd.env("PATH", Path::new(&bun).parent().unwrap())
            .env("TMPDIR", root)
            .env("TEMP", root)
            .env("TMP", root);
    }
    let mut child = cmd
        .args(["serve", "--listen", "127.0.0.1:0"])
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
    (child, stderr, base)
}

#[tokio::test]
async fn middleware_is_scoped_and_checked_before_and_after_http() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let file = root.join("hook.mjs");
    let source = r#"
        export function onRequest(body, ctx) {
            if (process.env.MAGPIE_PLUGIN_TEST_KEY || Object.keys(body).join() !== "messages"
                || ctx.model || ctx.provider || ctx.path || ctx.agent) throw Error()
            const text = body.messages[0].content
            if (text === "reject") ctx.reject(400, "private")
            if (text === "throw") throw Error("private")
            if (text === "wait") while (true) {}
            if (text === "route") return {...body, model:"other"}
            if (text === "expand") body.messages[0].content = "x".repeat(4096)
            if (text === "inject") body.messages[0].content = "blocked"
            if (text === "ok") body.messages[0].content = ctx.options.prompt
            return body
        }
        export function onResponse(body, ctx) {
            if (Object.keys(body).join() !== "choices" || body.choices[0].message.role
                || ctx.status !== 200 || ctx.model || ctx.provider) throw Error()
            const message = body.choices[0].message
            if (message.content === "fail") throw Error("private")
            message.content = "edited"
            return body
        }
    "#;
    fs::write(&file, source).unwrap();
    let path = file.to_str().unwrap();
    let digest = plugin(root, &["host", "inspect", path], true).await["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    plugin(
        root,
        &[
            "host", "trust", "--name", "local", path, "--sha256", &digest,
        ],
        true,
    )
    .await;
    plugin(root, &["host", "enable", "--name", "local"], true).await;
    let rules = root.join("guard.json");
    fs::write(&rules, r#"{"words":["blocked"]}"#).unwrap();
    assert!(
        command(root)
            .args(["guard", "on", rules.to_str().unwrap()])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = Router::new().fallback(move |req: Request| {
        let count = count.clone();
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            assert_eq!(req.headers()["authorization"], "Bearer private");
            let bytes = axum::body::to_bytes(req.into_body(), 4096).await.unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let text = value["messages"][0]["content"].as_str().unwrap();
            ( [("etag","stale")], Json(json!({"model":value["model"],"choices":[
                {"message":{"role":"assistant","content":text}}],"usage":{"prompt_tokens":13,"completion_tokens":7},
                "original":value})))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let flags = [
        "--upstream",
        &origin,
        "--middleware",
        "local",
        "--middleware-model",
        "m",
        "--middleware-sha256",
        &digest,
        "--middleware-hook",
        "both",
        "--middleware-options",
        r#"{"prompt":"short"}"#,
        "--max-request-bytes",
        "1024",
        "--max-task-input-bytes",
        "512",
        "--max-attempts",
        "3",
        "--retries",
        "2",
    ];
    let mut wrong = command(root);
    wrong
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &origin,
            "--middleware",
            "local",
            "--middleware-model",
            "m",
            "--middleware-sha256",
            "wrong",
            "--middleware-hook",
            "request",
        ])
        .kill_on_drop(true);
    let wrong = tokio::time::timeout(Duration::from_secs(5), wrong.output())
        .await
        .unwrap()
        .unwrap();
    assert!(!wrong.status.success());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("digest differs"));
    let (mut child, mut stderr, base) = start_gateway(root, &flags).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let send = |body: Value| {
        client
            .post(format!("{base}/v1/chat/completions"))
            .header("authorization", "Bearer private")
            .header("x-magpie-task-id", "demo")
            .json(&body)
            .send()
    };
    let body = |text: &str| json!({"model":"m","messages":[{"role":"user","content":text}],"api_key":"private"});
    let reply = send(body("ok")).await.unwrap();
    assert_eq!(reply.status(), 200);
    assert!(!reply.headers().contains_key("etag"));
    let value = reply.json::<Value>().await.unwrap();
    assert_eq!(value["choices"][0]["message"]["content"], "edited");
    assert_eq!(value["original"]["messages"][0]["content"], "short");
    assert_eq!(value["original"]["api_key"], "private");
    assert_eq!(value["usage"]["prompt_tokens"], 13);
    for text in ["edited", "longer answer"] {
        let response = send(body(text)).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
            "edited"
        );
    }
    let status = client
        .get(format!("{base}/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["usage_ledger"]["totals"]["input_tokens"], 39);
    assert_eq!(status["usage_ledger"]["totals"]["output_tokens"], 21);
    assert_eq!(status["tasks"][0]["total_tokens"], 60);
    let mut stream = body("ok");
    stream["stream"] = json!(true);
    assert_eq!(send(stream).await.unwrap().status(), 400);
    for (text, code) in [
        ("reject", "middleware_rejected"),
        ("throw", "middleware_failed"),
        ("route", "middleware_failed"),
        ("wait", "middleware_timeout"),
        ("blocked", "block_patterns"),
        ("inject", "block_patterns"),
        ("expand", "request_bytes_exceeded"),
    ] {
        let reply = send(body(text)).await.unwrap();
        assert_eq!(reply.headers()["x-should-retry"], "false");
        let error = reply.json::<Value>().await.unwrap();
        assert_eq!(error["error"]["code"], code, "{text}");
        assert!(!error.to_string().contains("private"));
    }
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    let error = send(body("fail")).await.unwrap();
    assert_eq!(error.status(), 502);
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    let mut reports = 0;
    while reports < 4 {
        let line = tokio::time::timeout(Duration::from_secs(5), stderr.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Ok(value) = serde_json::from_str::<Value>(&line)
            && value["event"] == "response_usage"
        {
            assert_eq!(value["model_tokens"]["input"], 13);
            assert_eq!(value["complete"], true);
            reports += 1;
        }
    }
    let large = body(&"a".repeat(450));
    assert_eq!(
        send(large).await.unwrap().json::<Value>().await.unwrap()["error"]["code"],
        "task_input_bytes_exceeded"
    );
    fs::write(&file, "throw Error('unapproved')").unwrap();
    assert_eq!(send(body("ok")).await.unwrap().status(), 502);
    fs::write(&file, source).unwrap();
    plugin(root, &["host", "disable", "--name", "local"], true).await;
    assert_eq!(send(body("ok")).await.unwrap().status(), 502);
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    let mut other = body("ok");
    other["model"] = json!("other");
    assert_eq!(
        send(other).await.unwrap().json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
        "ok"
    );
    // Receiving the body does not wait for the asynchronous ledger writer.
    // Assert usage before the hard stop and again from the restarted process.
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    let current = client
        .get(format!("{base}/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let usage = &current["usage_ledger"];
    assert_eq!(usage["flush"]["persisted"], true);
    assert_eq!(usage["flush"]["pending_events"], 0);
    assert_eq!(usage["totals"]["input_tokens"], 65);
    assert_eq!(usage["totals"]["output_tokens"], 35);
    child.kill().await.unwrap();
    plugin(root, &["host", "enable", "--name", "local"], true).await;
    assert!(
        command(root)
            .args(["guard", "off"])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let mut response_flags = flags;
    response_flags[9] = "response";
    let (mut child, _stderr, url) = start_gateway(root, &response_flags).await;
    let status = client
        .get(format!("{url}/api/status?flush=true"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["usage_ledger"]["totals"]["input_tokens"], 65);
    assert_eq!(status["usage_ledger"]["totals"]["output_tokens"], 35);
    for raw in [
        r#"{"model":"m","model":"other","messages":[{"role":"user","content":"hello"}]}"#,
        r#"{"model":"other","model":"m","messages":[{"role":"user","content":"hello"}]}"#,
        r#"{"model":"m","messages":[{"role":"tool","content":"hello"}]}"#,
        r#"{"model":"m","messages":[{"role":"user","content":[{"type":"text","text":"hello"}]}]}"#,
    ] {
        let response = client
            .post(format!("{url}/v1/chat/completions"))
            .header("authorization", "Bearer private")
            .header("content-type", "application/json")
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 5);
    child.kill().await.unwrap();
    let (_child, _stderr, url) = start_gateway(root, &["--upstream", &origin]).await;
    let reply = client
        .post(format!("{url}/v1/chat/completions"))
        .header("authorization", "Bearer private")
        .json(&body("ok"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        reply.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
        "ok"
    );
    server.abort();
}

#[tokio::test]
async fn middleware_events_are_incremental_and_bound_to_one_approval() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let file = root.join("events.mjs");
    fs::write(&file, r#"
        console.log("ignored")
        export function onEvent(event, ctx) {
            if (!ctx.stream || ctx.model || ctx.path || ctx.provider || process.env.MAGPIE_PLUGIN_TEST_KEY ||
                JSON.stringify(event).includes("private")) throw Error()
            const choice = event.choices[0]
            if (choice.delta.content === "fail") throw Error()
            if (choice.delta.content === "hang") while (true) {}
            if (choice.delta.content === "change") choice.finish_reason = "stop"
            ctx.state.count = (ctx.state.count ?? 0) + 1
            if (choice.delta.content) choice.delta.content = ctx.state.count + choice.delta.content
            return event
        }
    "#).unwrap();
    let path = file.to_str().unwrap();
    let digest = plugin(root, &["host", "inspect", path], true).await["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    plugin(
        root,
        &[
            "host", "trust", "--name", "events", path, "--sha256", &digest,
        ],
        true,
    )
    .await;
    plugin(root, &["host", "enable", "--name", "events"], true).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel(2);
    let app = Router::new().fallback(move || {
        let tx = tx.clone();
        async move {
            let (sender, mut frames) = tokio::sync::mpsc::channel::<String>(2);
            tx.send(sender).await.unwrap();
            let stream = async_stream::stream! {
                while let Some(s) = frames.recv().await {
                    yield Ok::<_, std::io::Error>(s);
                }
            };
            (
                [("content-type", "text/event-stream")],
                axum::body::Body::from_stream(stream),
            )
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let flags = [
        "--upstream",
        &origin,
        "--middleware",
        "events",
        "--middleware-model",
        "m",
        "--middleware-sha256",
        &digest,
        "--middleware-hook",
        "event",
        "--duplicate-window-ms",
        "0",
    ];
    let (mut child, mut stderr, url) = start_gateway(root, &flags).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let request = || {
        client
            .post(format!("{url}/v1/chat/completions"))
            .json(&json!({
                "model":"m","stream":true,"messages":[{"role":"user","content":"private"}]
            }))
            .send()
    };
    let frame = |content: &str| {
        format!(
            "id: private\r\ndata: {}\r\n\r\n",
            json!({
                "model":"private","choices":[{"index":0,"delta":{"content":content,"tool_calls":[{"function":{"arguments":"private"}}]}}]
            })
        )
    };
    let mut a = request().await.unwrap();
    assert_eq!(a.status(), 200);
    let qa = rx.recv().await.unwrap();
    let mut b = request().await.unwrap();
    assert_eq!(b.status(), 200);
    let qb = rx.recv().await.unwrap();
    for (sender, response) in [(&qa, &mut a), (&qb, &mut b)] {
        let raw = frame("你");
        sender.send(raw[..raw.len() - 1].to_owned()).await.unwrap();
        sender.send("\n".to_owned()).await.unwrap();
        let first = tokio::time::timeout(Duration::from_secs(2), response.chunk())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let text = std::str::from_utf8(&first).unwrap();
        assert!(text.contains("1你") && text.contains("private") && text.ends_with("\r\n\r\n"));
    }
    drop(b);
    tokio::time::timeout(Duration::from_secs(2), qb.closed())
        .await
        .unwrap();
    qa.send(frame("next")).await.unwrap();
    qa.send(
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n".into(),
    )
    .await
    .unwrap();
    qa.send("data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":3}}\n\ndata: [DONE]\n\n".into()).await.unwrap();
    drop(qa);
    let tail = a.text().await.unwrap();
    assert!(tail.contains("2next") && tail.contains("stop") && tail.ends_with("data: [DONE]\n\n"));
    loop {
        let line = tokio::time::timeout(Duration::from_secs(2), stderr.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Ok(value) = serde_json::from_str::<Value>(&line)
            && value["event"] == "response_usage"
            && value["complete"] == true
        {
            assert_eq!(value["model_tokens"]["input"], 12);
            assert_eq!(value["model_tokens"]["output"], 3);
            break;
        }
    }
    for content in ["change", "fail", "hang", "rollback"] {
        let reply = request().await.unwrap();
        assert_eq!(reply.status(), 200, "{content}");
        let sender = rx.recv().await.unwrap();
        if content == "rollback" {
            let next = root.join("next.mjs");
            fs::write(&next, "export function onEvent() {}").unwrap();
            let update = ["host", "update", "--name", "events", next.to_str().unwrap()];
            let preview = plugin(root, &update, true).await;
            let mut accept = update.to_vec();
            accept.extend(["--accept", preview["review"].as_str().unwrap()]);
            plugin(root, &accept, true).await;
            let rollback = ["host", "rollback", "--name", "events"];
            let preview = plugin(root, &rollback, true).await;
            let mut accept = rollback.to_vec();
            accept.extend(["--accept", preview["review"].as_str().unwrap()]);
            plugin(root, &accept, true).await;
            plugin(root, &["host", "enable", "--name", "events"], true).await;
        }
        sender.send(frame(content)).await.unwrap();
        drop(sender);
        assert!(reply.bytes().await.is_err(), "{content}");
    }
    assert_eq!(request().await.unwrap().status(), 502);
    assert!(rx.try_recv().is_err());
    child.kill().await.unwrap();
    let (mut restarted, _, url) = start_gateway(root, &flags).await;
    let response = client
        .post(format!("{url}/v1/chat/completions"))
        .json(&json!({"model":"m","stream":true,"messages":[{"role":"user","content":"ok"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let sender = rx.recv().await.unwrap();
    sender.send(frame("restored")).await.unwrap();
    sender.send("data: [DONE]\n\n".into()).await.unwrap();
    drop(sender);
    assert!(response.text().await.unwrap().contains("1restored"));
    restarted.kill().await.unwrap();
    assert!(rx.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn plugin_routes_only_forward_post_and_never_fall_back() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let app = Router::new()
        .route("/v1/models", get(catalog))
        .fallback(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async { Json(json!({"choices":[]})) }
        });
    let _server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let fallback = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let default = format!("http://{}", fallback.local_addr().unwrap());
    let defaults = Arc::new(AtomicUsize::new(0));
    let count = defaults.clone();
    let other = Router::new().fallback(move || {
        count.fetch_add(1, Ordering::SeqCst);
        async { Json(json!({"choices":[]})) }
    });
    let _fallback = tokio::spawn(async move { axum::serve(fallback, other).await.unwrap() });
    plugin(
        root,
        &[
            "add",
            "--gateway",
            &origin,
            "--key-env",
            "MAGPIE_PLUGIN_TEST_KEY",
            "--model",
            MODEL,
        ],
        true,
    )
    .await;
    let rules = root.join("rules.json");
    fs::write(&rules, r#"{"words":["blocked-demo"]}"#).unwrap();
    let guard = command(root)
        .args(["guard", "on"])
        .arg(&rules)
        .output()
        .await
        .unwrap();
    assert!(
        guard.status.success(),
        "{}",
        String::from_utf8_lossy(&guard.stderr)
    );
    let (_child, _stderr, base) = start_gateway(root, &["--upstream", &default]).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/v1/chat/completions");
    let send = |method: reqwest::Method| {
        client.request(method.clone(), &url)
        .json(&json!({"model":format!("plugin/{MODEL}"), "messages":[{"role":"user","content":method.as_str()}]}))
        .send()
    };
    for method in [
        reqwest::Method::PUT,
        reqwest::Method::GET,
        reqwest::Method::DELETE,
        reqwest::Method::PATCH,
        reqwest::Method::HEAD,
        reqwest::Method::OPTIONS,
    ] {
        let response = send(method.clone()).await.unwrap();
        assert_eq!(response.status(), 400, "{method}");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "{method} reached plugin");
        assert_eq!(
            defaults.load(Ordering::SeqCst),
            0,
            "{method} reached default"
        );
    }
    for stream in [false, true] {
        let response = client
            .post(&url)
            .json(&json!({
                "model": format!("plugin/{MODEL}"),
                "messages": [{"role": "user", "content": "blocked-demo"}],
                "stream": stream,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            "block_patterns"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(defaults.load(Ordering::SeqCst), 0);
    }
    assert_eq!(send(reqwest::Method::POST).await.unwrap().status(), 200);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(defaults.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn plugin_edits_preserve_existing_provider_fields_and_bytes() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route("/v1/models", get(catalog));
    let _server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let registry = root.join(".config/magpie-rust/magpie.json");
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    let providers = r#"{"existing": {"name":"existing", "protocol":"openai", "base_url":"http://127.0.0.1:1", "api_keys": [], "api_key": null, "api_key_env":null, "oauth":null, "quota_groups":[], "extension":{"value":9}}}"#;
    let original = format!(
        r#"{{"schema_version":1,"providers":{providers},"privacy_enabled":true,"active_profile":null,"caller_keys":{{}},"pricing_overrides":{{}}}}"#
    );
    fs::write(&registry, &original).unwrap();
    let add = [
        "add",
        "--gateway",
        &origin,
        "--key-env",
        "MAGPIE_PLUGIN_TEST_KEY",
        "--model",
        MODEL,
    ];
    plugin(root, &[&add[..], &["--dry-run"]].concat(), true).await;
    assert_eq!(fs::read_to_string(&registry).unwrap(), original);
    plugin(root, &add, true).await;
    let saved = fs::read_to_string(&registry).unwrap();
    assert!(saved.contains(providers));
    let mut future: Value = serde_json::from_str(&saved).unwrap();
    future["schema_version"] = json!(99);
    fs::write(&registry, future.to_string()).unwrap();
    plugin(
        root,
        &["remove", "--gateway", &origin, "--model", MODEL],
        false,
    )
    .await;
    assert_eq!(fs::read_to_string(&registry).unwrap(), future.to_string());
    fs::write(&registry, &saved).unwrap();
    let conflict = command(root)
        .args([
            "provider",
            "add",
            "plugin",
            "--base-url",
            "http://127.0.0.1:1",
        ])
        .output()
        .await
        .unwrap();
    assert!(!conflict.status.success());
    assert!(
        String::from_utf8_lossy(&conflict.stderr)
            .contains("conflicts with registered plugin routes")
    );
    assert_eq!(fs::read_to_string(&registry).unwrap(), saved);
    let mut actual: Value = serde_json::from_str(&saved).unwrap();
    assert!(actual["plugin_routes"][MODEL].is_object());
    actual.as_object_mut().unwrap().remove("plugin_routes");
    assert_eq!(actual, serde_json::from_str::<Value>(&original).unwrap());
    plugin(
        root,
        &["remove", "--gateway", &origin, "--model", MODEL],
        true,
    )
    .await;
    let restored = fs::read_to_string(&registry).unwrap();
    assert!(restored.contains(providers));
    assert_eq!(serde_json::from_str::<Value>(&restored).unwrap(), actual);
    for (action, priority) in [("add", 1), ("remove", 2)] {
        let read = json!({"action":"read", "name":"existing"});
        let before = provider_editor(root, read.clone()).await;
        if action == "add" {
            plugin(root, &add, true).await;
        } else {
            plugin(
                root,
                &["remove", "--gateway", &origin, "--model", MODEL],
                true,
            )
            .await;
        }
        assert_eq!(
            provider_editor(root, read).await["revision"],
            before["revision"]
        );
        let result = provider_editor(
            root,
            json!({
                "action":"update", "name":"existing", "revision":before["revision"],
                "patch":{"priority":priority},
            }),
        )
        .await;
        assert_eq!(result["restart"], false);
        let after: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
        assert_eq!(after["plugin_routes"][MODEL].is_object(), action == "add");
        actual["providers"]["existing"]["priority"] = json!(priority);
        let mut other = after;
        other.as_object_mut().unwrap().remove("plugin_routes");
        assert_eq!(other, actual);
    }
}

#[tokio::test]
async fn selected_route_is_exact_and_hot_reloadable() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route("/v1/models", get(catalog))
        .route("/v1/chat/completions", post(chat));
    let upstream = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let key = "MAGPIE_PLUGIN_TEST_KEY";
    let result = plugin(root, &["discover", "--gateway", &origin], false).await;
    assert_eq!(
        result["error"],
        "gateway denied access; check the dedicated gateway key"
    );
    assert!(!result.to_string().contains("secret upstream text"));
    let result = plugin(
        root,
        &["discover", "--gateway", &origin, "--key-env", key],
        true,
    )
    .await;
    assert_eq!(result["models"], json!([MODEL]));
    let registry = root.join(".config/magpie-rust/magpie.json");
    let add = [
        "add",
        "--gateway",
        &origin,
        "--key-env",
        key,
        "--model",
        MODEL,
    ];
    plugin(root, &[&add[..], &["--dry-run"]].concat(), true).await;
    assert!(!registry.exists());
    plugin(
        root,
        &[
            "add",
            "--gateway",
            &origin,
            "--key-env",
            key,
            "--model",
            "laboratory/missing",
        ],
        false,
    )
    .await;
    assert!(!registry.exists());
    fs::create_dir_all(registry.parent().unwrap()).unwrap();
    for config in [
        json!({"schema_version": 99}),
        json!({"future_field":"private"}),
        json!({"providers":{"plugin":{"name":"plugin","protocol":"openai","base_url":"http://127.0.0.1:1"}}}),
        json!({"agent_routes":{"opencode":"plugin/old/model"}}),
    ] {
        fs::write(&registry, config.to_string()).unwrap();
        plugin(root, &[&add[..], &["--dry-run"]].concat(), false).await;
        plugin(root, &add, false).await;
        assert_eq!(fs::read_to_string(&registry).unwrap(), config.to_string());
    }
    fs::write(&registry, json!({"privacy_enabled":true}).to_string()).unwrap();
    plugin(root, &add, true).await;
    let saved = fs::read_to_string(&registry).unwrap();
    assert!(saved.contains("\"privacy_enabled\": true"));
    let conflict = command(root)
        .args(["serve", "--listen", origin.trim_start_matches("http://")])
        .output()
        .await
        .unwrap();
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("overlaps"));
    assert!(saved.contains(key));
    assert!(!saved.contains(KEY));
    plugin(root, &add, false).await;
    plugin(
        root,
        &[
            "remove",
            "--gateway",
            "http://127.0.0.1:1234",
            "--model",
            MODEL,
        ],
        false,
    )
    .await;
    assert_eq!(fs::read_to_string(&registry).unwrap(), saved);
    let (mut child, mut stderr, base) = start_gateway(root, &[]).await;
    plugin(root, &["discover", "--gateway", &base], false).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let models: Value = client
        .get(format!("{base}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let status: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(status["upstream"].is_null());
    assert_eq!(status["upstreams"], json!([]));
    let route = format!("plugin/{MODEL}");
    assert_eq!(models["data"][0]["id"], route);
    let ask = |model: &str, text: &str| {
        client.post(format!("{base}/v1/chat/completions?secret=hidden"))
            .header("cookie","client-secret").header("x-api-key","client-secret")
            .header("x-custom-secret","client-secret").bearer_auth("client-secret")
            .json(&json!({"model":model,"messages":[{"role":"user","content":text}],"stream":matches!(text,"stream"|"truncated")}))
            .send()
    };
    let reply = ask(&route, "ok").await.unwrap();
    assert_eq!(reply.status(), 200);
    assert!(!reply.headers().contains_key("set-cookie"));
    assert!(reply.text().await.unwrap().contains("ok"));
    assert_eq!(
        ask("plugin/laboratory/missing", "missing")
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(ask(MODEL, "bare").await.unwrap().status(), 400);
    assert_eq!(ask(&route, "error").await.unwrap().status(), 400);
    assert_eq!(ask(&route, "redirect").await.unwrap().status(), 502);
    assert!(
        ask(&route, "stream")
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains("[DONE]")
    );
    assert!(
        ask(&route, "truncated")
            .await
            .unwrap()
            .text()
            .await
            .is_err()
    );
    upstream.abort();
    let _ = upstream.await;
    assert_eq!(ask(&route, "offline").await.unwrap().status(), 502);
    plugin(
        root,
        &[
            "remove",
            "--gateway",
            &origin,
            "--model",
            MODEL,
            "--dry-run",
        ],
        true,
    )
    .await;
    assert_eq!(fs::read_to_string(&registry).unwrap(), saved);
    plugin(
        root,
        &["remove", "--gateway", &origin, "--model", MODEL],
        true,
    )
    .await;
    assert_eq!(ask(&route, "stale").await.unwrap().status(), 400);
    child.kill().await.unwrap();
    while let Some(line) = stderr.next_line().await.unwrap() {
        assert!(!line.contains(KEY));
        assert!(!line.contains("client-secret"));
    }
}
