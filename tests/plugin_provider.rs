use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
};

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
    cmd.env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", Path::new(&bun).parent().unwrap())
        .env("MAGPIE_PLUGIN_LOCAL_KEY", "sk-magpie-gateway-test")
        .env("MAGPIE_PLUGIN_API_KEY", "fake-upstream-key")
        .args(["--home"])
        .arg(home)
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    cmd
}

async fn cli(home: &Path, args: &[&str]) -> Value {
    let out = command(home)
        .args(["plugin", "--json"])
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

async fn start(mut cmd: Command, key: &str) -> (Child, String) {
    let mut child = cmd
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(10), stderr.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!line.contains("fake-upstream-key"));
    let ready: Value = serde_json::from_str(&line).unwrap();
    let addr = ready[key].as_str().unwrap().to_owned();
    (child, addr)
}

#[tokio::test]
async fn anonymous_provider_uses_only_the_declared_loopback_api() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(
            |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert!(!headers.contains_key("authorization"));
                assert_eq!(body["model"], "echo");
                axum::Json(json!({"choices":[{"message":{"content":"anonymous"}}]}))
            },
        ),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let source = home.join("anonymous.mjs");
    fs::write(
        &source,
        format!(
            r#"
        export default () => ({{
          config(c) {{ c.provider.demo = {{ api:"http://{address}/v1", models:{{echo:{{}}}} }} }},
          auth: {{ provider:"demo", methods:[{{type:"api",label:"private"}},{{type:"oauth",authorize() {{ throw Error() }} }}], loader() {{ throw Error("unexpected login") }} }}
        }})
    "#
        ),
    )
    .unwrap();
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    let methods = cli(home, &["host", "auth-methods", "--name", "fixture"]).await;
    assert_eq!(
        methods,
        json!({"providers":[{"provider":"demo","methods":[{"index":0,"type":"api","label":"private","prompts":[]},{"index":1,"type":"oauth","label":"oauth","prompts":[]}]}]})
    );
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "fixture",
        "--provider",
        "demo",
        "--listen",
        "127.0.0.1:0",
    ]);
    let (_host, origin) = start(host, "gateway").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let response = client
        .post(format!("{origin}/v1/chat/completions"))
        .bearer_auth("magpie")
        .json(&json!({"model":"demo/echo","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
        "anonymous"
    );
    server.abort();
}

#[tokio::test]
async fn provider_host_through_existing_plugin_routes() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("provider.mjs");
    let marker = home.join("worker.pid");
    let calls = home.join("fetch.calls");
    fs::write(&source,r#"
        import {appendFileSync,writeFileSync} from "node:fs"
        console.log("noise")
        if (process.env.MAGPIE_PLUGIN_API_KEY || process.env.MAGPIE_PLUGIN_LOCAL_KEY) throw Error("env leak")
        export const fixture = async () => ({
          config(cfg) { cfg.provider.demo = {api:"http://127.0.0.1:1/v1"} },
          provider: { id:"demo", models(info,{auth}) {
            if (auth && auth.key !== "fake-upstream-key") throw Error("wrong key")
            return { echo: {id:"upstream-echo",limit:{context:65536,output:2048},variants:{fast:{reasoningEffort:"low"},deep:{reasoningEffort:"high"}},modalities:{input:["text","image"]},protocol:"chat",api:{npm:"@ai-sdk/openai"}},
                     native: {id:"upstream-native",protocol:"responses",api:{npm:"@ai-sdk/openai"}},
                     implicit: {id:"upstream-implicit",api:{npm:"@ai-sdk/openai"}},
                     full: {id:"upstream-full",protocol:"responses",api:{url:"http://127.0.0.1:1/v1/responses",npm:"@ai-sdk/openai"}},
                     chatfull: {id:"upstream-chatfull",protocol:"chat",provider:{api:"http://127.0.0.1:1/v1/chat/completions",npm:"@ai-sdk/openai-compatible"}},
                     claude: {id:"upstream-claude",api:{npm:"@ai-sdk/anthropic"}},
                     blocked: {provider:{npm:"@ai-sdk/unknown"}} }
          }},
          auth: {provider:"demo", async loader(getAuth) {
            writeFileSync(MARKER,String(process.pid))
            const {key} = await getAuth()
            return {baseURL:"",fetch: async (url, init) => {
              appendFileSync(CALLS, url + "\n")
              const body = JSON.parse(init.body)
              if (url === "http://127.0.0.1:1/v1/messages") {
                if (init.headers.has("authorization") || init.headers.has("cookie") ||
                    init.headers.get("x-api-key") !== key || init.headers.get("anthropic-version") !== "2023-06-01" ||
                    body.model !== "upstream-claude" || body.tools[0].name !== "lookup" ||
                    body.messages[0].content[0].type !== "tool_result") throw Error("bad Messages request")
                if (body.system === "fail") return new Response("private " + key,{status:429})
                if (body.stream) return new Response('event: message_stop\ndata: {"type":"message_stop"}\n\n',{headers:{"content-type":"text/event-stream"}})
                return Response.json({type:"message",content:[{type:"tool_use",name:"lookup",id:"t",input:{q:"ok"}}]})
              }
              if (init.headers.get("authorization") !== "Bearer " + key || init.headers.has("cookie")) throw Error("bad request")
              if (url === "http://127.0.0.1:1/v1/responses") {
                if ((body.model !== "upstream-native" && body.model !== "upstream-implicit" && body.model !== "upstream-full") || body.input !== "hello") throw Error("bad Responses request")
                if (body.stream) return new Response('event: response.created\ndata: {"type":"response.created","response":{"id":"resp_test","status":"in_progress"}}\n\nevent: response.completed\ndata: {"type":"response.completed","response":{"id":"resp_test","object":"response","status":"completed","output":[]}}\n\n',{headers:{"content-type":"text/event-stream"}})
                return Response.json({object:"response",id:"resp_test",status:"completed",output:[]})
              }
              if (url !== "http://127.0.0.1:1/v1/chat/completions" || (body.model !== "upstream-echo" && body.model !== "upstream-chatfull")) throw Error("bad Chat request")
              console.log("noise")
              init.signal.addEventListener("abort", () => appendFileSync(MARKER+".aborts", "1"))
              if (body.messages[0].content === "hang") await Bun.sleep(10000)
              if (body.messages[0].content === "fail") return new Response(key,{status:401})
              if (body.stream) {
                const stream = new ReadableStream({async start(controller) {
                  const encoder = new TextEncoder()
                  controller.enqueue(encoder.encode('data: {"choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}\n\n'))
                  await Bun.sleep(body.messages[0].content === "stall" ? 10000 : 100)
                  controller.enqueue(encoder.encode('data: [DONE]\n\n'))
                  controller.close()
                }})
                return new Response(stream,{headers:{"content-type":"text/event-stream"}})
              }
              return Response.json({choices:[{message:{role:"assistant",content:"ok"}}]})
            }}
          }}
        })
    "#.replace("MARKER",&json!(marker).to_string()).replace("CALLS",&json!(calls).to_string())).unwrap();
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "fixture",
        "--provider",
        "demo",
        "--listen",
        "127.0.0.1:0",
        "--gateway-key-env",
        "MAGPIE_PLUGIN_LOCAL_KEY",
        "--api-key-env",
        "MAGPIE_PLUGIN_API_KEY",
        "--timeout",
        "2",
    ]);
    let (_host, origin) = start(host, "gateway").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let catalog = client
        .get(format!("{origin}/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(catalog.status(), StatusCode::UNAUTHORIZED);
    let catalog = client
        .get(format!("{origin}/v1/models"))
        .bearer_auth("sk-magpie-gateway-test")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(catalog["data"].as_array().unwrap().len(), 6);
    assert_eq!(catalog["data"][0]["id"], "demo/echo");
    assert_eq!(catalog["data"][0]["magpie_protocol"], "chat");
    assert_eq!(catalog["data"][2]["magpie_protocol"], "responses");
    assert!(
        catalog["diagnostic"]
            .as_str()
            .unwrap()
            .contains("unsupported SDKs")
    );
    let discovery = cli(
        home,
        &[
            "discover",
            "--gateway",
            &origin,
            "--key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ],
    )
    .await;
    assert_eq!(discovery["protocols"]["demo/echo"], "chat");
    assert_eq!(
        discovery["capabilities"]["demo/echo"]["context_window"],
        65536
    );
    assert_eq!(discovery["protocols"]["demo/implicit"], "responses");
    assert_eq!(discovery["protocols"]["demo/claude"], "messages");
    let direct = |model: &str, content: &str, stream: bool| {
        client.post(format!("{origin}/v1/chat/completions"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":model,"messages":[{"role":"user","content":content}],"stream":stream}))
            .send()
    };
    assert_eq!(
        direct("demo/blocked", "blocked", false)
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_GATEWAY
    );
    assert!(!marker.exists(), "unsupported SDK reached the loader");
    for model in ["demo/native", "demo/full", "demo/implicit"] {
        let response = client
            .post(format!("{origin}/v1/responses"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":model,"input":"hello"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.json::<Value>().await.unwrap()["object"],
            "response"
        );
    }
    let response = direct("demo/chatfull", "hello", false).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
        "ok"
    );
    let calls_before_wrong_protocol = fs::read_to_string(&calls).unwrap();
    assert!(
        !client
            .post(format!("{origin}/v1/responses"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":"demo/echo","input":"wrong protocol"}))
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    assert!(
        !client
            .post(format!("{origin}/v1/chat/completions"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":"demo/native","messages":[]}))
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    assert_eq!(
        fs::read_to_string(&calls).unwrap(),
        calls_before_wrong_protocol
    );
    #[cfg(unix)]
    {
        let aborted = |count| async move {
            tokio::time::timeout(Duration::from_secs(2), async {
                while fs::metadata(home.join("worker.pid.aborts")).map_or(0, |m| m.len()) < count {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("worker did not receive abort");
        };
        let mut response = direct("demo/echo", "stall", true).await.unwrap();
        assert!(response.chunk().await.unwrap().is_some());
        let pid = fs::read_to_string(&marker).unwrap();
        drop(response);
        aborted(1).await;
        let response = direct("demo/echo", "stall", true).await.unwrap();
        assert!(response.bytes().await.is_err());
        aborted(2).await;
        assert_eq!(
            direct("demo/echo", "hang", false).await.unwrap().status(),
            StatusCode::GATEWAY_TIMEOUT
        );
        aborted(3).await;
        assert_eq!(fs::read_to_string(&marker).unwrap(), pid);
    }
    cli(
        home,
        &[
            "add",
            "--gateway",
            &origin,
            "--model",
            "demo/echo",
            "--key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ],
    )
    .await;
    cli(
        home,
        &[
            "add",
            "--gateway",
            &origin,
            "--model",
            "demo/implicit",
            "--key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ],
    )
    .await;
    cli(
        home,
        &[
            "add",
            "--gateway",
            &origin,
            "--model",
            "demo/claude",
            "--key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ],
    )
    .await;
    let mut gateway = command(home);
    gateway.args(["serve", "--listen", "127.0.0.1:0"]);
    let (_gateway, addr) = start(gateway, "address").await;
    let catalog: Value = client
        .get(format!("http://{addr}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let echo = catalog["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "plugin/demo/echo")
        .unwrap();
    assert_eq!(echo["max_output_tokens"], 2048);
    assert_eq!(echo["reasoning_levels"], json!(["low", "high"]));
    assert_eq!(echo["modalities"]["input"], json!(["text", "image"]));
    let settings = home.join(".claude/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let original = br#"{"theme":"light","env":{"NO_PROXY":"example.org"}}"#;
    fs::write(&settings, original).unwrap();
    assert!(
        !command(home)
            .args(["gemini", "plugin/demo/claude", "--no-wire"])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let bind = |id: &str| {
        let mut cmd = command(home);
        cmd.env("MAGPIE_RUST_LISTEN", &addr).args(["claude", id]);
        cmd
    };
    assert!(
        !bind("plugin/demo/missing")
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(&settings).unwrap(), original);
    assert!(
        bind("plugin/demo/claude")
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let installed: Value = serde_json::from_slice(&fs::read(&settings).unwrap()).unwrap();
    assert_eq!(installed["env"]["ANTHROPIC_MODEL"], "plugin/demo/claude");
    let remove = [
        "plugin",
        "remove",
        "--gateway",
        &origin,
        "--model",
        "demo/claude",
    ];
    assert!(
        !command(home)
            .args(remove)
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let messages = |stream: bool, system: &str, id: &str| {
        client.post(format!("http://{addr}/v1/messages"))
            .header("cookie", "private")
            .header("x-api-key", "private")
            .header("anthropic-version", "private")
            .json(&json!({"model":id,"stream":stream,"system":system,"max_tokens":64,
                "tools":[{"name":"lookup","input_schema":{"type":"object"}}],
                "messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"previous","content":"ok"}]}]}))
            .send()
    };
    let reply = messages(false, "ok", "plugin/demo/claude").await.unwrap();
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(
        reply.json::<Value>().await.unwrap()["content"][0]["input"]["q"],
        "ok"
    );
    let stream = messages(true, "ok", "claude").await.unwrap();
    assert_eq!(
        stream.text().await.unwrap(),
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
    );
    let error = messages(false, "fail", "plugin/demo/claude").await.unwrap();
    assert_eq!(error.status(), StatusCode::TOO_MANY_REQUESTS);
    let body = error.json::<Value>().await.unwrap();
    assert_eq!(body["type"], "error");
    assert_eq!(body["error"]["code"], "plugin_upstream_error");
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("private")
    );
    assert!(!body.to_string().contains("fake-upstream-key"));
    assert!(
        command(home)
            .args(["reset", "claude"])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(&settings).unwrap(), original);
    assert!(
        command(home)
            .args(remove)
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    let native = client
        .post(format!("http://{addr}/v1/responses"))
        .header("cookie", "private")
        .json(&json!({"model":"plugin/demo/implicit","input":"hello"}))
        .send()
        .await
        .unwrap();
    assert_eq!(native.status(), StatusCode::OK);
    assert_eq!(native.json::<Value>().await.unwrap()["object"], "response");
    let streamed = client
        .post(format!("http://{addr}/v1/responses"))
        .json(&json!({"model":"plugin/demo/implicit","input":"hello","stream":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(streamed.status(), StatusCode::OK);
    assert!(
        streamed
            .text()
            .await
            .unwrap()
            .contains("response.completed")
    );
    let send = |stream: bool, content: &str| {
        client.post(format!("http://{addr}/v1/chat/completions"))
            .header("cookie","private")
            .json(&json!({"model":"plugin/demo/echo","messages":[{"role":"user","content":content}],"stream":stream}))
            .send()
    };
    let response = send(false, "hello").await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["choices"][0]["message"]["content"],
        "ok"
    );
    let response = send(true, "hello").await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let events = response.text().await.unwrap();
    assert!(events.contains("ok") && events.contains("[DONE]") && !events.contains("noise"));
    let response = send(false, "fail").await.unwrap();
    assert!(!response.status().is_success());
    assert!(!response.text().await.unwrap().contains("fake-upstream-key"));
    cli(home, &["host", "disable", "--name", "fixture"]).await;
    assert!(!send(false, "hello").await.unwrap().status().is_success());
}

#[tokio::test]
async fn workbuddy_queue_is_normalized_only_for_trusted_provider() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(|axum::Json(req): axum::Json<Value>| async move {
            let error = match req["messages"][0]["content"].as_str() {
                Some("ordinary") => json!({"msg":"too many requests"}),
                Some("extended") => json!({"msg":"queue.waiting.title extra"}),
                Some("oversize") => json!({"msg":"queue.waiting.title","info":"a".repeat(9000)}),
                Some("prefix") => json!({"error":{"message":"WorkBuddy AI: queue.waiting.title"}}),
                _ => json!({"msg":"queue.waiting.title","private":"synthetic-private-marker"}),
            };
            axum::response::Response::builder()
                .status(StatusCode::TOO_MANY_REQUESTS)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(error.to_string()))
                .unwrap()
        }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let source = home.join("workbuddy.mjs");
    fs::write(
        &source,
        format!(
            r#"export default () => ({{
              config(c) {{ c.provider.workbuddy = {{api:"http://{address}/v1",models:{{echo:{{}}}}}} }},
              provider: {{ id:"workbuddy", models() {{ return {{echo:{{id:"echo",protocol:"chat",api:{{npm:"@ai-sdk/openai"}}}}}} }} }}
            }})"#
        ),
    )
    .unwrap();
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "workbuddy",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "workbuddy"]).await;
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "workbuddy",
        "--provider",
        "workbuddy",
        "--listen",
        "127.0.0.1:0",
        "--gateway-key-env",
        "MAGPIE_PLUGIN_LOCAL_KEY",
    ]);
    let (_child, origin) = start(host, "gateway").await;
    let response = reqwest::Client::new()
        .post(format!("{origin}/v1/chat/completions"))
        .bearer_auth("sk-magpie-gateway-test")
        .json(&json!({"model":"workbuddy/echo","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(!response.headers().contains_key("retry-after"));
    let body = response.text().await.unwrap();
    assert!(body.contains("workbuddy_queue_waiting"));
    assert!(!body.contains("queue.waiting.title"));
    assert!(!body.contains("synthetic-private-marker"));
    cli(
        home,
        &[
            "add",
            "--gateway",
            &origin,
            "--model",
            "workbuddy/echo",
            "--key-env",
            "MAGPIE_PLUGIN_LOCAL_KEY",
        ],
    )
    .await;
    let mut gateway = command(home);
    gateway.args(["serve", "--listen", "127.0.0.1:0"]);
    let (_gateway, addr) = start(gateway, "address").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for (text, queued) in [
        ("prefix", true),
        ("ordinary", false),
        ("extended", false),
        ("oversize", false),
    ] {
        let response=client.post(format!("http://{addr}/v1/chat/completions"))
            .json(&json!({"model":"plugin/workbuddy/echo","messages":[{"role":"user","content":text}]}))
            .send().await.unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS, "{text}");
        let body = response.text().await.unwrap();
        assert_eq!(body.contains("workbuddy_queue_waiting"), queued, "{text}");
        assert!(!body.contains("queue.waiting.title"));
    }
    for (text, queued) in [("queue", true), ("ordinary", false), ("extended", false)] {
        let request = json!({
            "model":"plugin/workbuddy/echo","max_tokens":32,"stream":true,
            "messages":[{"role":"user","content":text}]
        });
        let response = client
            .post(format!("http://{addr}/v1/messages"))
            .json(&request)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(!response.headers().contains_key("retry-after"));
        let body = response.text().await.unwrap();
        assert!(
            !body.contains("queue.waiting.title") && !body.contains("synthetic-private-marker")
        );
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["type"], "error");
        assert_eq!(parsed["error"]["type"], "rate_limit_error");
        assert_eq!(
            parsed["error"]["code"],
            if queued {
                "workbuddy_queue_waiting"
            } else {
                "plugin_upstream_error"
            }
        );
    }
    let other = home.join("other.mjs");
    fs::write(
        &other,
        format!(
            r#"export default () => ({{
              config(c) {{ c.provider.other = {{api:"http://{address}/v1",models:{{echo:{{}}}}}} }},
              provider: {{ id:"other", models() {{ return {{echo:{{id:"echo",protocol:"chat",api:{{npm:"@ai-sdk/openai"}}}}}} }} }}
            }})"#
        ),
    )
    .unwrap();
    let other_path = other.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", other_path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "other",
            other_path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "other"]).await;
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "other",
        "--provider",
        "other",
        "--listen",
        "127.0.0.1:0",
    ]);
    let (_child, other_origin) = start(host, "gateway").await;
    let response = reqwest::Client::new()
        .post(format!("{other_origin}/v1/chat/completions"))
        .bearer_auth("magpie")
        .json(&json!({"model":"other/echo","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(!response.headers().contains_key("x-magpie-workbuddy-queue"));
    assert!(
        !response
            .text()
            .await
            .unwrap()
            .contains("queue.waiting.title")
    );
    server.abort();
}

#[tokio::test]
async fn provider_host_enforces_manifest_max_concurrency_for_streams() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let upstream_calls = Arc::new(AtomicUsize::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = listener.local_addr().unwrap();
    let calls = upstream_calls.clone();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let content = body["messages"][0]["content"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let stream = async_stream::stream! {
                    yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
                        b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
                    ));
                    if content == "cancel" {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    } else {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    yield Ok(axum::body::Bytes::from_static(b"data: [DONE]\n\n"));
                };
                axum::http::Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(axum::body::Body::from_stream(stream))
                    .unwrap()
            }
        }),
    );
    let upstream = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let package = home.join("provider");
    fs::create_dir_all(&package).unwrap();
    fs::write(
        package.join("package.json"),
        r#"{"name":"synthetic-concurrency","version":"1.0.0","main":"./index.mjs","magpie":{"maxConcurrency":1}}"#,
    )
    .unwrap();
    fs::write(
        package.join("index.mjs"),
        format!(
            r#"
export const fixture = async () => ({{
  config(cfg) {{ cfg.provider.demo = {{api:"http://{upstream_addr}/v1"}} }},
  provider: {{ id:"demo", models() {{
    return {{ echo: {{id:"upstream-echo", protocol:"chat", api:{{npm:"@ai-sdk/openai"}}}} }}
  }} }},
  auth: {{ provider:"demo", async loader(getAuth) {{
    const {{key}} = await getAuth()
    return {{fetch: (url, init) => {{ init.headers.set("authorization", "Bearer " + key); return fetch(url, init) }}}}
  }} }}
}})
"#
        ),
    )
    .unwrap();
    let path = package.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "fixture",
        "--provider",
        "demo",
        "--listen",
        "127.0.0.1:0",
        "--gateway-key-env",
        "MAGPIE_PLUGIN_LOCAL_KEY",
        "--api-key-env",
        "MAGPIE_PLUGIN_API_KEY",
    ]);
    let (_host, origin) = start(host, "gateway").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let send = |content: &str| {
        client
            .post(format!("{origin}/v1/chat/completions"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":"demo/echo","messages":[{"role":"user","content":content}],"stream":true}))
            .send()
    };

    let first = send("normal").await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(
        first.bytes().await.unwrap().as_ref(),
        b"data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n"
    );
    assert_eq!(upstream_calls.load(Ordering::SeqCst), 1);

    let first = send("cancel").await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let mut first_stream = first;
    assert!(first_stream.chunk().await.unwrap().is_some());
    let rejected = send("blocked").await.unwrap();
    assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(upstream_calls.load(Ordering::SeqCst), 2);
    assert_eq!(rejected.headers()["retry-after"], "1");
    let list = client
        .get(format!("{origin}/v1/models"))
        .bearer_auth("sk-magpie-gateway-test")
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::TOO_MANY_REQUESTS);
    drop(first_stream);
    let recovered = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let response = send("recovered").await.unwrap();
            if response.status() != StatusCode::TOO_MANY_REQUESTS {
                break response;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    assert!(recovered.text().await.unwrap().contains("[DONE]"));
    assert_eq!(upstream_calls.load(Ordering::SeqCst), 3);
    upstream.abort();
}

#[tokio::test]
async fn plugin_oauth_login_refresh_status_and_logout() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("oauth.mjs");
    fs::write(&source,r#"
      import {existsSync,writeFileSync} from "node:fs"
      import {homedir} from "node:os"
      const profile=homedir()+"/mock-profile"
      export default ({client}) => ({
        config(c) { c.provider.demo = { api:"http://127.0.0.1:1/v1", models:{ echo:{} } } },
        auth: {provider:"demo",methods:["auto","code"].map(method=>({
          type:"oauth", authorize:async()=>({
            url:"", method, callback:async code=>{
              if (method==="code" && code!=="test-code") throw Error("test-code")
              writeFileSync(profile,"ok")
              return {type:"success",access:"test-access",refresh:"test-refresh",expires:1}
            }
          })
        })),async refresh(auth,id){
          if(id!=="demo" || auth.refresh!=="test-refresh" || !existsSync(profile))throw Object.assign(Error("test-refresh"),{signIn:"expired"})
          return {access:"rotated",refresh:"second",expires:4102444700000}
        },async loader(getAuth){
          const auth=await getAuth()
          if(auth.access==="rotated") await client.auth.set({path:{id:"demo"},body:{...auth,access:"renewed",expires:4102444800000}})
          return {async fetch(){
            if((await getAuth()).access!=="renewed")throw Error("failed renewal")
            return Response.json({id:"ok",model:"echo",choices:[{index:0,message:{role:"assistant",content:"pong"},finish_reason:"stop"}]})
          }}
        }}
      })
    "#).unwrap();
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    let account = ["--name", "fixture", "--provider", "demo"];
    let run = |action| {
        let mut cmd = command(home);
        cmd.args(["plugin", "--json", "host", action]).args(account);
        cmd
    };
    for method in ["0", "1"] {
        use tokio::io::AsyncWriteExt;
        let mut login = run("login")
            .args(["--method", method])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        login
            .stdin
            .take()
            .unwrap()
            .write_all(b"test-code\n")
            .await
            .unwrap();
        let result = login.wait_with_output().await.unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        assert_eq!(
            serde_json::from_slice::<Value>(&result.stdout).unwrap(),
            json!({"logged_in":true,"expires":1})
        );
        assert!(!String::from_utf8_lossy(&result.stderr).contains("test-"));
    }
    let config = home
        .join(".config")
        .join("magpie-rust")
        .read_dir()
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .find(|f| {
            f.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plugin-auth-")
                && f.extension().is_some_and(|s| s == "json")
        })
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&config).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let mut host = run("serve");
    host.args([
        "--oauth",
        "--gateway-key-env",
        "MAGPIE_PLUGIN_LOCAL_KEY",
        "--listen",
        "127.0.0.1:0",
    ]);
    let (_child, origin) = start(host, "gateway").await;
    let post = || {
        reqwest::Client::new()
            .post(format!("{origin}/v1/chat/completions"))
            .bearer_auth("sk-magpie-gateway-test")
            .json(&json!({"model":"demo/echo","messages":[]}))
            .send()
    };
    assert_eq!(post().await.unwrap().status(), StatusCode::OK);
    let status = run("status").output().await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&status.stdout).unwrap(),
        json!({"logged_in":true,"expires":4102444800000_u64})
    );
    let mut entry: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    let profile = config.with_file_name(entry["profiles"]["demo"]["profile"].as_str().unwrap());
    entry["accounts"]["demo"]["expires"] = json!(1);
    fs::write(&config, entry.to_string()).unwrap();
    let denied = post().await.unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    let body = denied.text().await.unwrap();
    assert!(body.contains("login") && !body.contains("test-refresh"));
    assert!(run("logout").output().await.unwrap().status.success());
    assert!(!config.exists() && !profile.exists());
    assert_eq!(post().await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn chat_headers_override_loader_and_fail_closed_on_invalid_output() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
                assert_eq!(headers["host"], address.to_string());
                assert_eq!(
                    headers["content-length"],
                    body.to_string().len().to_string()
                );
                assert_eq!(headers.get_all("x-device-token").iter().count(), 1);
                assert_eq!(headers["authorization"], "Bearer fake-upstream-key");
                assert_eq!(headers["x-request-id"], "caller");
                for key in [
                    "transfer-encoding",
                    "x-bad",
                    "x-injected",
                    "x-null",
                    "x-undefined",
                    "x-object",
                    "x-array",
                    "x-magpie-session-id",
                    "x-magpie-caller-agent",
                    "x-magpie-caller-name",
                    "x-magpie-caller-via",
                    "upgrade",
                    "proxy-connection",
                    "te",
                    "trailer",
                    "cookie",
                ] {
                    assert!(!headers.contains_key(key), "{key}");
                }
                assert!(!format!("{headers:?}").contains("private-error"));
                axum::Json(
                    json!({"choices":[],"token":headers["x-device-token"].to_str().unwrap()}),
                )
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = home.join("headers.mjs");
    fs::write(&source,r#"
      export default ({magpie}) => {
        if (magpie.option("demo","freeOnly") !== true) throw Error("missing option")
        return {
          config(c) { c.provider.demo={api:"http://ADDRESS/v1",models:{echo:{}}} },
          auth:{provider:"demo",methods:[{type:"api"}],loader(){
            return {headers:{"x-device-token":"loader","X-Request-ID":"loader"}}
          }},
          "chat.headers"(input,out) {
            const {sessionID,caller,agent,model,provider}=input
            if (agent!=="build" || model.providerID!=="demo" || model.id!=="echo" ||
              provider.source!=="custom" || provider.info.id!=="demo" ||
              provider.options.headers["x-device-token"]!=="loader" ||
              caller.agent!=="app" || caller.name!=="Test App" || caller.via.join()!=="a,b") throw Error()
            out.headers["X-Device-Token"]="private-error"
            if(sessionID==="sync") throw Error("private-error")
            if(sessionID==="async") return Promise.reject(Error("private-error"))
            if(sessionID==="return") return {headers:{"X-Device-Token":"returned"}}
            Object.assign(out.headers,{"X-Device-Token":"t-"+sessionID,Host:"invalid",
              "Content-Length":"1","Transfer-Encoding":"chunked",Connection:"upgrade",
              Upgrade:"websocket","Proxy-Connection":"close",TE:"deflate",Trailer:"bad",
              "X-Null":null,"X-Undefined":undefined,"X-Object":{},"X-Array":["a"],"X-Bad":"abc\r\nX-Injected: xxx"})
          }
        }
      }
    "#.replace("ADDRESS",&address.to_string())).unwrap();
    let path = source.to_str().unwrap();
    let review = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(
        home,
        &[
            "host",
            "configure",
            "--name",
            "fixture",
            "--provider-option",
            "demo.freeOnly=true",
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    // auth-methods loads worker.mjs, while serve loads host_lite.mjs.
    assert_eq!(
        cli(home, &["host", "auth-methods", "--name", "fixture"]).await["providers"][0]["provider"],
        "demo"
    );
    let mut host = command(home);
    host.args([
        "plugin",
        "host",
        "serve",
        "--name",
        "fixture",
        "--provider",
        "demo",
        "--listen",
        "127.0.0.1:0",
        "--gateway-key-env",
        "MAGPIE_PLUGIN_LOCAL_KEY",
        "--api-key-env",
        "MAGPIE_PLUGIN_API_KEY",
    ]);
    let (_host, origin) = start(host, "gateway").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for (session, expected) in [
        ("session", "t-session"),
        ("sync", "loader"),
        ("async", "loader"),
        ("return", "returned"),
        ("", "t-"),
    ] {
        let mut request = client
            .post(format!("{origin}/v1/chat/completions"))
            .bearer_auth("sk-magpie-gateway-test")
            .header("cookie", "private")
            .header("x-magpie-caller-agent", "app")
            .header("x-magpie-caller-name", "Test%20App")
            .header("x-magpie-caller-via", "a,b")
            .header("x-request-id", "caller");
        if !session.is_empty() {
            request = request.header("x-magpie-session-id", session);
        }
        let res = request
            .json(&json!({"model":"demo/echo","messages":[]}))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.json::<Value>().await.unwrap(),
            json!({"choices":[],"token":expected})
        );
    }
    server.abort();
}

#[tokio::test]
async fn direct_gateway_accounts_import_and_stale_access() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    use axum::response::IntoResponse;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(
            move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| {
                let counter = counter.clone();
                async move {
                    counter.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(body["model"], "echo");
                    assert!(!headers.contains_key("cookie"));
                    assert!(!headers.contains_key("x-magpie-session-id"));
                    let slot = match headers["authorization"].to_str().unwrap() {
                        "Bearer old-private" => return StatusCode::UNAUTHORIZED.into_response(),
                        "Bearer new-private" => "demo",
                        "Bearer key-private" => "demo#2",
                        "Bearer cookie-private" => "demo#3",
                        _ => panic!("unexpected upstream key"),
                    };
                    assert_eq!(headers["x-slot"], slot);
                    if body["user"] == "denied" {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    if body["stream"] == true {
                        return (
                            [("content-type", "text/event-stream")],
                            "data: {\"choices\":[]}\n\ndata: [DONE]\n\n",
                        )
                            .into_response();
                    }
                    axum::Json(json!({"choices":[],"slot":slot})).into_response()
                }
            },
        ),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = home.join("demo.mjs");
    let refresh = home.join("refresh");
    fs::write(&source,r##"
      import {appendFileSync} from "node:fs"
      export default ({client,magpie})=>({
        config(c){c.provider.demo={api:"http://ADDRESS/v1",models:{echo:{}}}},
        auth:{provider:"demo",methods:[
          {type:"oauth",authorize(){if(magpie.account()!=="demo")throw Error()
            return {method:"auto",url:"",callback:()=>({type:"success",access:"old-private",refresh:"refresh-private",expires:4102444800000,custom:{preserve:true}})}}},
          {type:"api",keyless:true,placeholder:"API",prompts:[
            {type:"select",key:"region",options:[{value:"cn"},{value:"us"}]},
            {type:"text",key:"city",when:{key:"region",op:"eq",value:"cn"}},
            {type:"password",key:"secret"}],
            authorize(v){if(magpie.account()!=="demo#2"||v.region!=="cn"||v.city!=="sh"||v.secret!=="key-private")throw Error()
              return {type:"success",key:v.secret}}}
        ],importFrom:"Cookie file",import([text]){
          if(magpie.account()!=="demo#3"||text!=="session=cookie-private")throw Error()
          return [{type:"success",key:text.split("=")[1]}]
        },refresh(a){
          if(a.expires!==1||magpie.account()!=="demo"||a.refresh!=="refresh-private")throw Error()
          appendFileSync(REFRESH,"1")
          return {access:"new-private",expires:4102444800000}
        },async loader(getAuth){
          let a=await getAuth()
          const slot=magpie.account()
          if(slot==="demo#2"&&!a.updated){
            await client.auth.set({path:{id:"demo"},body:{...a,updated:true}})
            a=await getAuth()
            if(!a.updated)throw Error()
          }
          return {apiKey:a.key??a.access,headers:{"x-slot":slot}}
        }}
      })
    "##.replace("ADDRESS",&address.to_string()).replace("REFRESH",&json!(refresh).to_string())).unwrap();
    let path = source.to_str().unwrap();
    let review = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "demo",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "demo"]).await;
    let login = |args: &[&str]| {
        let mut cmd = command(home);
        cmd.args([
            "plugin",
            "host",
            "login",
            "--json",
            "--name",
            "demo",
            "--provider",
            "demo",
        ])
        .args(args);
        async move {
            let result = cmd.output().await.unwrap();
            assert!(!String::from_utf8_lossy(&result.stdout).contains("-private"));
            assert!(!String::from_utf8_lossy(&result.stderr).contains("-private"));
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    };
    login(&[]).await;
    let config = home.join(".config/magpie-rust");
    let file = config
        .read_dir()
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plugin-auth-")
                && p.extension().is_some_and(|e| e == "json")
        })
        .unwrap();
    let read = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    let original = read();
    let mut v1 = original["profiles"]["demo"].clone();
    v1["auth"] = original["accounts"]["demo"].clone();
    fs::write(&file, v1.to_string()).unwrap();
    cli(
        home,
        &["host", "status", "--name", "demo", "--provider", "demo"],
    )
    .await;
    assert_eq!(read(), original);
    assert_eq!(read()["version"], 2);
    let inputs = home.join("answers");
    fs::write(&inputs, r#"{"city":"sh","secret":"key-private"}"#).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&inputs, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    login(&[
        "--account",
        "demo#2",
        "--method",
        "1",
        "--input",
        "region=cn",
        "--input-file",
        inputs.to_str().unwrap(),
    ])
    .await;
    fs::write(&inputs, "session=cookie-private").unwrap();
    login(&[
        "--account",
        "demo#3",
        "--import-file",
        inputs.to_str().unwrap(),
    ])
    .await;
    let accounts = cli(home, &["host", "accounts", "--name", "demo"]).await;
    assert_eq!(accounts["accounts"].as_array().unwrap().len(), 3);
    assert!(!accounts.to_string().contains("-private"));
    for (name, strategy) in [("rotate", "round-robin"), ("fallback", "failover")] {
        let targets = if name == "rotate" {
            "plugin/demo/demo/echo@demo,plugin/demo/demo/echo@demo#2"
        } else {
            "plugin/demo/demo/echo@demo#missing,plugin/demo/demo/echo@demo#3"
        };
        let result = command(home)
            .args([
                "group",
                "add",
                name,
                "--models",
                targets,
                "--strategy",
                strategy,
            ])
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let mut gateway = command(home);
    gateway.args(["serve", "--listen", "127.0.0.1:0"]);
    let (_gateway, addr) = start(gateway, "address").await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let catalog: Value = client
        .get(format!("http://{addr}/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let base = "plugin/demo/demo/echo";
    assert!(
        catalog["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == base),
        "{catalog}"
    );
    let post = |model: &str, user: &str, stream: bool| {
        client
            .post(format!("http://{addr}/v1/chat/completions"))
            .header("cookie", "caller")
            .header("x-magpie-session-id", "test")
            .json(&json!({"model":model,"user":user,"messages":[],"stream":stream}))
            .send()
    };
    let first = post(base, "ok", false).await.unwrap();
    assert_eq!(
        first.status(),
        StatusCode::OK,
        "{}",
        first.text().await.unwrap()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(fs::read_to_string(&refresh).unwrap(), "1");
    let after = read();
    assert_eq!(after["accounts"]["demo"]["access"], "new-private");
    assert_eq!(after["accounts"]["demo"]["custom"]["preserve"], true);
    for (model, slot) in [
        ("plugin/demo/demo/echo@demo#2", "demo#2"),
        ("plugin/demo/demo/echo@demo", "demo"),
        ("group/rotate", "demo"),
        ("group/rotate", "demo#2"),
        ("group/fallback", "demo#3"),
    ] {
        let r = post(model, "ok", false).await.unwrap();
        assert_eq!(
            r.status(),
            StatusCode::OK,
            "{model}: {}",
            r.text().await.unwrap()
        );
        assert_eq!(r.json::<Value>().await.unwrap()["slot"], slot);
    }
    assert_eq!(read()["accounts"]["demo"], after["accounts"]["demo"]);
    assert_eq!(read()["accounts"]["demo#2"]["updated"], true);
    let stream = post(base, "ok", true).await.unwrap();
    assert_eq!(stream.status(), StatusCode::OK);
    assert!(stream.text().await.unwrap().contains("data: [DONE]"));
    let before = calls.load(Ordering::SeqCst);
    let denied = post(base, "denied", false).await.unwrap();
    assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
    assert!(denied.text().await.unwrap().contains("login"));
    assert_eq!(calls.load(Ordering::SeqCst), before + 2);
    assert_eq!(fs::read_to_string(&refresh).unwrap(), "11");
    cli(home, &["host", "disable", "--name", "demo"]).await;
    assert_eq!(
        post(base, "ok", false).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    server.abort();
}

#[tokio::test]
async fn concurrent_plugin_sessions_and_refresh_recovery() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    use futures_util::future::join_all;
    use std::sync::atomic::AtomicBool;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let rotations = Arc::new(AtomicUsize::new(0));
    let failing = Arc::new(AtomicBool::new(false));
    let count = rotations.clone();
    let fault = failing.clone();
    let app = axum::Router::new().route(
        "/refresh",
        axum::routing::get(move || {
            count.fetch_add(1, Ordering::SeqCst);
            let fail = fault.load(Ordering::SeqCst);
            async move {
                tokio::time::sleep(Duration::from_millis(150)).await;
                if fail {
                    StatusCode::INTERNAL_SERVER_ERROR
                } else {
                    StatusCode::OK
                }
            }
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = home.join("rotation.mjs");
    fs::write(
        &source,
        r#"
        import {existsSync,writeFileSync} from "node:fs"
        const root=ROOT
        export default ({client})=>({
          config(c){c.provider.demo={api:"http://127.0.0.1:1",models:{echo:{}}}},
          auth:{provider:"demo",methods:[{type:"api",keyless:true,authorize(){
            return {type:"success",access:"original",refresh:"keep",expires:4102444800000}
          }}],refreshLead:60000,async refresh(a){
            if(a.refresh!=="keep")throw Error()
            if(!(await fetch("http://ADDRESS/refresh")).ok)throw Error("temporary")
            return {access:"fresh",refresh:"new",expires:4102444800000}
          },async loader(getAuth){
            const a=await getAuth()
            return {fetch:async(_,init)=>{
              const user=JSON.parse(init.body).user
              if(user==="stale" && a.access!=="fresh")return new Response(null,{status:401})
              if(user==="hold"){
                writeFileSync(root+"/waiting","")
                while(!existsSync(root+"/release"))await Bun.sleep(10)
              }
              if(user!=="stale"){
                await Bun.sleep(100)
                await client.auth.set({path:{id:"demo"},body:{...a,access:user}})
              }
              return Response.json({choices:[]})
            }}
          }}
        })
    "#
        .replace("ROOT", &json!(home).to_string())
        .replace("ADDRESS", &address.to_string()),
    )
    .unwrap();
    let path = source.to_str().unwrap();
    let review = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "demo",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    let config = home.join(".config/magpie-rust");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            config.join("plugin-host.lock"),
            fs::Permissions::from_mode(0o644),
        )
        .unwrap();
    }
    cli(home, &["host", "enable", "--name", "demo"]).await;
    let files = || {
        config
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let initial = files();
    for slot in ["demo#__proto__", "demo#constructor", "demo#prototype"] {
        let result = command(home)
            .args([
                "plugin",
                "host",
                "login",
                "--name",
                "demo",
                "--provider",
                "demo",
                "--account",
                slot,
            ])
            .output()
            .await
            .unwrap();
        assert!(!result.status.success());
        assert_eq!(files(), initial);
    }
    let account = |action: &str, slot: &str| {
        let args = [action.to_string(), slot.to_string()];
        async move {
            cli(
                home,
                &[
                    "host",
                    &args[0],
                    "--name",
                    "demo",
                    "--provider",
                    "demo",
                    "--account",
                    &args[1],
                ],
            )
            .await
        }
    };
    account("login", "demo").await;
    let file = files()
        .into_iter()
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plugin-auth-")
                && p.extension().is_some_and(|e| e == "json")
        })
        .unwrap();
    let read = || serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap();
    let original = read();
    let reset = |due: bool| {
        let mut data = original.clone();
        if due {
            data["accounts"]["demo"]["expires"] = json!(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis()
                    + 30000
            )
        }
        fs::write(&file, data.to_string()).unwrap();
        rotations.store(0, Ordering::SeqCst);
    };
    let mut children = Vec::new();
    let mut gateways = Vec::new();
    for _ in 0..2 {
        let mut gateway = command(home);
        gateway.args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--duplicate-window-ms",
            "0",
        ]);
        let (child, addr) = start(gateway, "address").await;
        children.push(child);
        gateways.push(format!("http://{addr}/v1"));
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let post = |index: usize, slot: &str, user: &str| {
        client
            .post(format!("{}/chat/completions", gateways[index]))
            .json(
                &json!({"model":format!("plugin/demo/demo/echo@{slot}"),"messages":[],"user":user}),
            )
            .send()
    };
    for same in [false, true] {
        reset(false);
        let replies = join_all(
            (0..8).map(|i| post(0, "demo", &format!("write-{}", if same { 0 } else { i }))),
        )
        .await;
        for reply in replies {
            assert_eq!(reply.unwrap().status(), 200);
        }
        assert!(
            read()["accounts"]["demo"]["access"]
                .as_str()
                .unwrap()
                .starts_with("write-")
        );
    }
    for processes in [1, 2] {
        reset(true);
        for reply in join_all((0..8).map(|i| post(i % processes, "demo", "stale"))).await {
            assert_eq!(reply.unwrap().status(), 200);
        }
        assert_eq!(rotations.load(Ordering::SeqCst), 1);
    }
    reset(true);
    for reply in
        join_all((0..4).map(|i| client.get(format!("{}/models", gateways[i % 2])).send())).await
    {
        let catalog: Value = reply.unwrap().json().await.unwrap();
        assert!(
            catalog["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == "plugin/demo/demo/echo")
        );
    }
    assert_eq!(rotations.load(Ordering::SeqCst), 1);
    reset(true);
    failing.store(true, Ordering::SeqCst);
    let before = fs::read(&file).unwrap();
    assert_eq!(
        client
            .get(format!("{}/models", gateways[0]))
            .send()
            .await
            .unwrap()
            .status(),
        502
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    for proactive in [false, true] {
        reset(proactive);
        failing.store(true, Ordering::SeqCst);
        let before = fs::read(&file).unwrap();
        for i in 0..2 {
            assert_eq!(post(i, "demo", "stale").await.unwrap().status(), 502);
            assert_eq!(fs::read(&file).unwrap(), before);
        }
        assert_eq!(rotations.load(Ordering::SeqCst), 2);
        failing.store(false, Ordering::SeqCst);
        for reply in join_all((0..8).map(|i| post(i % 2, "demo", "stale"))).await {
            assert_eq!(reply.unwrap().status(), 200);
        }
        assert_eq!(rotations.load(Ordering::SeqCst), 3);
        assert_eq!(read()["accounts"]["demo"]["refresh"], "new");
    }
    for relogin in [false, true] {
        let pending = tokio::spawn(post(0, "demo", "hold"));
        tokio::time::timeout(Duration::from_secs(5), async {
            while !home.join("waiting").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await
            }
        })
        .await
        .unwrap();
        account("logout", "demo").await;
        if relogin {
            account("login", "demo").await;
        }
        fs::write(home.join("release"), "").unwrap();
        assert_eq!(pending.await.unwrap().unwrap().status(), 401);
        if relogin {
            assert_eq!(read()["accounts"]["demo"]["access"], "original");
        } else {
            assert!(!file.exists());
            account("login", "demo").await;
        }
        fs::remove_file(home.join("waiting")).unwrap();
        fs::remove_file(home.join("release")).unwrap();
    }
    let slots = ["demo", "demo#2", "demo#3", "demo#4"];
    for slot in &slots[1..] {
        account("login", slot).await;
    }
    for reply in join_all(slots.iter().map(|slot| post(0, slot, "stale"))).await {
        assert_eq!(reply.unwrap().status(), 200);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut locks = vec![config.join("plugin-host.lock"), file.with_extension("lock")];
        for slot in slots {
            locks.push(
                config
                    .join(read()["profiles"][slot]["profile"].as_str().unwrap())
                    .join(".rotation.lock"),
            );
        }
        for lock in locks {
            assert_eq!(lock.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    for slot in slots {
        account("logout", slot).await;
    }
    let remaining = files();
    assert!(!remaining.iter().any(|p| {
        p.extension().is_some_and(|e| e == "refresh")
            || p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("oauth-")
    }));
    eprintln!(
        "after logout: {:?}",
        remaining
            .iter()
            .map(|p| p.file_name().unwrap())
            .collect::<Vec<_>>()
    );
    server.abort();
}

#[tokio::test]
async fn auth_catalog_and_explicit_runtime_grants() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("catalog.mjs");
    fs::write(&source,r#"
      export default () => ({auth:{provider:"zen", import(){}, importFrom:"文😀".repeat(340),
        methods:[{type:"api",label:"\x1b[31mZen\x1b[0m\n免费\u202e"+ "😀".repeat(300),
          prompts:[{type:"password",key:"key",message:"中文提示".repeat(120)+"\x07",default:"private"}]},
          {type:"oauth",label:process.env.MAGPIE_WORKBUDDY_DEVICE_TOKEN ?? "absent"}]}})
    "#).unwrap();
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["host", "inspect", path]).await;
    cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "fixture",
            path,
            "--sha256",
            inspect["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    cli(home, &["host", "enable", "--name", "fixture"]).await;
    let configure = ["host", "configure", "--name", "fixture"];
    cli(
        home,
        &[
            &configure[..],
            &[
                "--env-allow",
                "WORKBUDDY_TURING_SHIM_DIR",
                "--env-allow",
                "MAGPIE_WORKBUDDY_DEVICE_TOKEN",
                "--env-allow",
                "MAGPIE_TRAE_TEST",
                "--inherit-path",
                "true",
            ],
        ]
        .concat(),
    )
    .await;
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let saved = fs::read(&state).unwrap();
    let entries: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        entries["fixture"]["runtime"],
        json!({"env_allow":["WORKBUDDY_TURING_SHIM_DIR","MAGPIE_WORKBUDDY_DEVICE_TOKEN","MAGPIE_TRAE_TEST"],"inherit_path":true})
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&state).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    for key in [
        "MAGPIE_RUST_CONFIG",
        "MAGPIE_PLUGIN_FOO",
        "LD_PRELOAD",
        "DYLD_INSERT_LIBRARIES",
        "BUN_OPTIONS",
        "NODE_OPTIONS",
        "SSL_KEYLOGFILE",
        "HTTPS_PROXY",
        "http_proxy",
        "ALL_PROXY",
    ] {
        let out = command(home)
            .arg("plugin")
            .args(configure)
            .args(["--env-allow", key])
            .output()
            .await
            .unwrap();
        assert!(
            !out.status.success()
                && String::from_utf8_lossy(&out.stderr).contains("runtime.env_allow"),
            "{key}"
        );
        assert_eq!(fs::read(&state).unwrap(), saved);
    }
    for json_flag in [true, false] {
        let mut cmd = command(home);
        cmd.env("MAGPIE_WORKBUDDY_DEVICE_TOKEN", "present")
            .arg("plugin");
        if json_flag {
            cmd.arg("--json");
        }
        let out = cmd
            .args(["host", "auth-methods", "--name", "fixture"])
            .output()
            .await
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
        let provider = &doc["providers"][0];
        assert_eq!(provider["importFrom"], "文😀".repeat(300));
        let method = &provider["methods"][0];
        let label = method["label"].as_str().unwrap();
        assert_eq!(label.chars().count(), 256);
        assert!(label.starts_with("Zen 免费") && !label.contains(['\x1b', '\u{202e}', '\n']));
        assert_eq!(
            method["prompts"],
            json!([{"type":"password","key":"key","message":"中文提示".repeat(120)}])
        );
        assert_eq!(provider["methods"][1]["label"], "present");
    }
    cli(
        home,
        &[
            &configure[..],
            &[
                "--unset-env-allow",
                "MAGPIE_WORKBUDDY_DEVICE_TOKEN",
                "--inherit-path",
                "false",
            ],
        ]
        .concat(),
    )
    .await;
    let after: Value = serde_json::from_slice(&fs::read(state).unwrap()).unwrap();
    assert_eq!(
        after["fixture"]["runtime"],
        json!({"env_allow":["WORKBUDDY_TURING_SHIM_DIR","MAGPIE_TRAE_TEST"]})
    );
}
