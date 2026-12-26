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
    let mut child = command(root)
        .args(["serve", "--listen", "127.0.0.1:0"])
        .args(extra)
        .kill_on_drop(true)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(5), stderr.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let base = format!("http://{}", ready["address"].as_str().unwrap());
    (child, stderr, base)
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
