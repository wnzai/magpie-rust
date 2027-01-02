use axum::{
    Json, Router,
    http::{HeaderMap, StatusCode, Uri},
    response::IntoResponse,
    routing::post,
};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
};

const KEY: &str = "synthetic-reflected-key";
const PRESETS: [(&str, &str, &str); 5] = [
    (
        "gemini",
        "/v1beta/openai",
        "/v1beta/openai/chat/completions",
    ),
    ("glm", "/api/paas/v4", "/api/paas/v4/chat/completions"),
    ("volcengine", "/api/v3", "/api/v3/chat/completions"),
    (
        "qwen",
        "/compatible-mode/v1",
        "/compatible-mode/v1/chat/completions",
    ),
    ("deepseek", "", "/v1/chat/completions"),
];

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .arg("--home")
        .arg(home)
        .kill_on_drop(true);
    #[cfg(windows)]
    for key in [
        "SystemRoot",
        "WINDIR",
        "SystemDrive",
        "COMSPEC",
        "PATHEXT",
        "TEMP",
        "TMP",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    if let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") {
        cmd.env("PATH", Path::new(&bun).parent().unwrap());
    }
    cmd
}

async fn cli(home: &Path, args: &[&str]) -> String {
    let out = command(home).args(args).output().await.unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

async fn gateway(home: &Path) -> (Child, String, reqwest::Client) {
    let mut child = command(home)
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    (
        child,
        format!("http://{}/v1", ready["address"].as_str().unwrap()),
        client,
    )
}

async fn mock(uri: Uri, headers: HeaderMap, Json(body): Json<Value>) -> axum::response::Response {
    assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
    let model = body["model"].as_str().unwrap();
    if uri.path() == "/openai/v1/responses" {
        assert_eq!(body["input"], "native");
        assert_eq!(body["previous_response_id"], "remote-only");
        return Json(json!({"id":"resp_native","object":"response","status":"completed","output":[],"native":true})).into_response();
    }
    if uri.path() == "/bad/v1/chat/completions" {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":{"message":format!("{KEY} invalid {KEY}")}})),
        )
            .into_response();
    }
    if !PRESETS
        .iter()
        .any(|(name, _, path)| *name == model && *path == uri.path())
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    for field in [
        "input",
        "previous_response_id",
        "conversation",
        "prompt_cache_retention",
        "store",
    ] {
        assert!(body.get(field).is_none(), "{field}");
    }
    let messages = body["messages"].as_array().unwrap();
    let text = |item: &Value| {
        let content = &item["content"];
        content
            .as_str()
            .or_else(|| content[0]["text"].as_str())
            .unwrap()
            .to_owned()
    };
    if text(messages.last().unwrap()) == "second" {
        assert_eq!(messages.len(), 3);
        assert_eq!(text(&messages[0]), "first");
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(text(&messages[1]), "answer");
    } else {
        assert_eq!(messages.len(), 1);
        assert_eq!(text(&messages[0]), "first");
    }
    if body["stream"] == true {
        assert_eq!(body["stream_options"]["include_usage"], true);
        let chunk = json!({"id":"chat_1","object":"chat.completion.chunk","model":model,"choices":[{"index":0,"delta":{"role":"assistant","content":"answer"},"finish_reason":"stop"}]});
        return (
            [("content-type", "text/event-stream")],
            format!("data: {chunk}\n\ndata: [DONE]\n\n"),
        )
            .into_response();
    }
    Json(json!({"id":"chat_1","object":"chat.completion","model":model,"choices":[{"index":0,"message":{"role":"assistant","content":"answer"},"finish_reason":"stop"}]})).into_response()
}

#[tokio::test]
async fn codex_presets_and_native_responses_and_reflected_key() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(post(mock)))
            .await
            .unwrap()
    });
    for (name, prefix, _) in PRESETS {
        cli(
            home,
            &[
                "provider",
                "add",
                name,
                "--base-url",
                &format!("{origin}{prefix}"),
                "--models",
                name,
                "--api-key",
                KEY,
            ],
        )
        .await;
    }
    for name in ["openai", "bad"] {
        cli(
            home,
            &[
                "provider",
                "add",
                name,
                "--base-url",
                &format!("{origin}/{name}"),
                "--models",
                "m",
                "--api-key",
                KEY,
            ],
        )
        .await;
    }
    let (_child, url, client) = gateway(home).await;
    let responses = |body: Value| client.post(format!("{url}/responses")).json(&body).send();
    for (name, _, _) in PRESETS {
        let model = format!("{name}/{name}");
        let mut previous = Value::Null;
        for stream in [false, true, false] {
            let input = if previous.is_null() {
                "first"
            } else {
                "second"
            };
            let resp = responses(json!({"model":model,"input":input,"stream":stream,"previous_response_id":previous,"prompt_cache_retention":"24h"})).await.unwrap();
            let status = resp.status();
            let text = resp.text().await.unwrap();
            assert_eq!(status, 200, "{name}: {text}");
            let value: Value = if stream {
                let frames: Vec<Value> = text
                    .lines()
                    .filter_map(|l| l.strip_prefix("data: "))
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                assert_eq!(frames[0]["response"]["previous_response_id"], previous);
                assert_eq!(frames.last().unwrap()["type"], "response.completed");
                frames.last().unwrap()["response"].clone()
            } else {
                serde_json::from_str(&text).unwrap()
            };
            assert_eq!(value["previous_response_id"], previous);
            assert_eq!(value["output"][0]["content"][0]["text"], "answer");
            // Branch both JSON and SSE continuations from the same first turn.
            if previous.is_null() {
                previous = value["id"].clone();
                assert!(previous.is_string());
            }
        }
        for input in ["first", "second"] {
            let r = responses(
                json!({"model":model,"input":input,"conversation":format!("conv_{name}")}),
            )
            .await
            .unwrap();
            assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
            assert_eq!(r.json::<Value>().await.unwrap()["status"], "completed");
        }
    }
    let native = responses(
        json!({"model":"openai/m","input":"native","previous_response_id":"remote-only"}),
    )
    .await
    .unwrap();
    assert_eq!(native.status(), 200);
    assert_eq!(native.json::<Value>().await.unwrap()["native"], true);
    let err = client
        .post(format!("{url}/chat/completions"))
        .json(&json!({"model":"bad/m","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(err.status(), 401);
    let text = err.text().await.unwrap();
    assert!(!text.contains(KEY));
    assert_eq!(text.matches("[REDACTED_UPSTREAM_KEY]").count(), 2);
    server.abort();
}

#[tokio::test]
async fn plugin_errors_and_idle_config() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("errors.mjs");
    fs::write(&source,r#"
export default () => ({
  config(c) {
    c.provider.login = {api:"https://login.invalid/v1",models:{m:{}}}
    c.provider.text = {api:"https://text.invalid/v1",models:{m:{}},options:{fetch(){
      return new Response("Maintenance in progress. Cookie: sid=unsafe-value",{status:500})
    }}}
    c.provider.cookies = {api:"https://cookies.invalid/v1",models:{m:{}},options:{
      headers:{Cookie:"a=xyz; b=long-private-value"},fetch(){
        return new Response("Maintenance in progress. xyz long-private-value",{status:500})
      }
    }}
    c.provider.large = {api:"https://large.invalid/v1",models:{m:{}},options:{fetch(){
      return new Response("x".repeat(17000),{status:400})
    }}}
    c.provider.demo = {api:"https://demo.invalid/v1",models:{m:{}},options:{
      apiKey:"fixture-key-123",
      fetch() {
        return Response.json({error:{message:"Free quota exhausted fixture-key-123 Bearer unsafe-token",cookie:"private-cookie"},token:"private-token"},
          {status:429,headers:{"retry-after":"17","set-cookie":"private-cookie"}})
      }
    }}
  }
})
"#).unwrap();
    let path = source.to_str().unwrap();
    let review: Value =
        serde_json::from_str(&cli(home, &["plugin", "--json", "host", "inspect", path]).await)
            .unwrap();
    cli(
        home,
        &[
            "plugin",
            "host",
            "trust",
            "--name",
            "errors",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    let configure = [
        "plugin",
        "host",
        "configure",
        "--name",
        "errors",
        "--idle-timeout-secs",
    ];
    cli(home, &[&configure[..], &["15"]].concat()).await;
    let config = home.join(".config/magpie-rust/plugin-host.json");
    for bad in ["0", "86401"] {
        assert!(
            !command(home)
                .args(configure)
                .arg(bad)
                .output()
                .await
                .unwrap()
                .status
                .success()
        );
    }
    let saved: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(saved["errors"]["runtime"]["idle_timeout_secs"], 15);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(config).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    cli(home, &["plugin", "host", "enable", "--name", "errors"]).await;
    let (_child, url, client) = gateway(home).await;
    let messages = |provider: &str| {
        client.post(format!("{url}/messages")).json(&json!({"model":format!("plugin/errors/{provider}/m"),"max_tokens":32,"messages":[{"role":"user","content":"hello"}]})).send()
    };
    let login = messages("login").await.unwrap();
    assert_eq!(login.status(), 401);
    let body = login.json::<Value>().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["type"], "authentication_error");
    assert_eq!(body["error"]["code"], "plugin_login_required");
    for (provider, status) in [("text", 500), ("cookies", 500), ("large", 400)] {
        let error = messages(provider).await.unwrap();
        assert_eq!(error.status(), status);
        let text = error.text().await.unwrap();
        assert!(text.len() < 4096 && !text.contains("unsafe-value"));
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(body["error"]["code"], "plugin_upstream_error");
        if provider == "cookies" {
            assert!(!text.contains("xyz") && !text.contains("long-private-value"));
        }
        if provider != "large" {
            assert!(text.contains("Maintenance in progress"));
        }
    }
    let limited = messages("demo").await.unwrap();
    assert_eq!(limited.status(), 429);
    assert_eq!(limited.headers()["retry-after"], "17");
    assert!(!limited.headers().contains_key("set-cookie"));
    let text = limited.text().await.unwrap();
    for secret in [
        "unsafe-token",
        "private-cookie",
        "private-token",
        "fixture-key-123",
    ] {
        assert!(!text.contains(secret));
    }
    let body: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["code"], "plugin_upstream_error");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Free quota exhausted")
    );
}
