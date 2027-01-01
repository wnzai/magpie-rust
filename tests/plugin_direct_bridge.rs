use reqwest::StatusCode;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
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
    let ready: Value = serde_json::from_str(&line).unwrap();
    let addr = ready[key].as_str().unwrap().to_owned();
    (child, addr)
}

const SOURCE: &str = r#"
import {appendFileSync} from "node:fs"
appendFileSync(ROOT+"/starts",process.pid+"\n")
export default ({magpie})=>({
  config(c){
    appendFileSync(ROOT+"/configs","1")
    c.provider.zen={api:"https://zen.invalid/v1",models:{echo:{protocol:"openai-chat"},"echo@zen#other":{}}}
    c.provider.placeholder={api:"https://placeholder.invalid/v1",models:{echo:{}}}
    c.provider.reverse={api:"https://reverse.invalid/v1",models:{
      msg:{protocol:"messages"},resp:{protocol:magpie.option("reverse","wire") ?? "responses"}
    },options:{fetch(url,init){
      const b=JSON.parse(init.body)
      const messages=url.endsWith("/messages")
      if(init.headers.get(messages?"anthropic-beta":"openai-beta")!=="keep" ||
         init.headers.has(messages?"openai-beta":"anthropic-beta"))throw Error("wrong beta header")
      const usage={input_tokens:7,output_tokens:2}
      if(messages && b.messages[0].role==="user")
        return Response.json({id:"msg_1",type:"message",role:"assistant",model:b.model,
          content:[{type:"text",text:"pong"}],stop_reason:"end_turn",usage})
      if(url.endsWith("/responses") && b.model==="resp" && b.input.length)
        return Response.json({id:"resp_1",object:"response",status:"completed",model:b.model,usage,
          output:[{id:"msg_1",type:"message",role:"assistant",status:"completed",content:[{type:"output_text",text:"pong"}]}]})
      throw Error()
    }}}
  },
  auth:{provider:"zen",methods:[{type:"api",keyless:true,authorize(){return {type:"success",key:"public"}}}],
    async loader(get){
      if(magpie.account()==="zen#expired")throw Error("missing credentials: SECRET")
      if(magpie.account()==="zen#login")return {loginRequired:true}
      if((await get()).key!=="public")throw Error("missing credentials")
      return {fetch(url,init){
        const b=JSON.parse(init.body)
        if(!url.endsWith("/chat/completions")||b.model!=="echo"||!Array.isArray(b.messages))throw Error()
        if(init.headers.has("anthropic-beta") || init.headers.get("openai-beta")!=="keep")throw Error("wrong beta header")
        if(b.tools && b.tools[0].function.name!=="lookup")throw Error()
        const tool={id:"call_1",type:"function",function:{name:"lookup",arguments:'{"n":1}'}}
        const message={role:"assistant",content:"pong",tool_calls:[tool]}
        const base={id:"chatcmpl-1",model:"echo",created:1000}
        const usage={prompt_tokens:7,completion_tokens:2,total_tokens:9}
        if(!b.stream)return Response.json({...base,object:"chat.completion",choices:[{index:0,message,finish_reason:"tool_calls"}],usage})
        if(!b.stream_options?.include_usage)throw Error()
        const chunk=(delta,finish_reason=null)=>({...base,object:"chat.completion.chunk",choices:[{index:0,delta,finish_reason}]})
        const frames=[chunk({role:"assistant",content:"pong"}),chunk({tool_calls:[{...tool,index:0}]}),
          chunk({},"tool_calls"),{...base,choices:[],usage}]
        return new Response(frames.map(v=>"data: "+JSON.stringify(v)+"\n\n").join("")+"data: [DONE]\n\n",
          {headers:{"content-type":"text/event-stream"}})
      }}
    }
  }
})
"#;

const MODEL: &str = "plugin/demo/zen/echo@zen#2";

async fn install(home: &Path) {
    let source = home.join("demo.mjs");
    fs::write(&source, SOURCE.replace("ROOT", &json!(home).to_string())).unwrap();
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
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let mut entries: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    entries["demo"]["runtime"] = json!({"idle_timeout_secs":1});
    fs::write(&state, entries.to_string()).unwrap();
    assert!(
        !command(home)
            .args(["claude", MODEL, "--no-wire"])
            .output()
            .await
            .unwrap()
            .status
            .success()
    );
    cli(home, &["host", "enable", "--name", "demo"]).await;
}

#[tokio::test]
async fn binds_enabled_targets_and_preserves_client_model_ids() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install(home).await;
    for agent in ["claude", "codex", "opencode"] {
        for args in [
            vec![agent, "plugin/demo/zen/echo", "--no-wire"],
            vec![agent, MODEL],
        ] {
            let out = command(home).args(args).output().await.unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
    let read = |file: &str| fs::read_to_string(home.join(file)).unwrap();
    let json_file = |file: &str| serde_json::from_str::<Value>(&read(file)).unwrap();
    let claude = json_file(".claude/settings.json");
    assert_eq!(claude["env"]["ANTHROPIC_MODEL"], MODEL);
    assert!(
        claude["env"]["ANTHROPIC_BASE_URL"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    let codex = read(".codex/config.toml");
    assert!(
        codex.contains(&format!("model = \"{MODEL}\""))
            && codex.contains("wire_api = \"responses\""),
        "{codex}"
    );
    let opencode = json_file(".config/opencode/opencode.json");
    assert_eq!(opencode["model"], format!("magpie-rust/{MODEL}"));
    assert_eq!(
        opencode["provider"]["magpie-rust"]["models"][MODEL]["name"],
        MODEL
    );
    for target in [
        "plugin/unknown/zen/echo",
        "plugin/demo/zen/../echo",
        "plugin/demo/zen/echo@zen#constructor",
        "plugin/demo/zen/echo@other#2",
        "plugin/demo/zen/-x",
        "plugin/demo/zen/echo@a@b",
        "plugin/demo/zen/echo%20",
    ] {
        assert!(
            !command(home)
                .args(["codex", target, "--no-wire"])
                .output()
                .await
                .unwrap()
                .status
                .success(),
            "{target}"
        );
    }
    let registry = home.join(".config/magpie-rust/magpie.json");
    let before = fs::read(&registry).unwrap();
    fs::write(home.join("demo.mjs"), "throw Error('changed')").unwrap();
    for agent in ["claude", "codex", "opencode"] {
        let result = command(home)
            .args([agent, "plugin/demo/zen/echo", "--no-wire"])
            .output()
            .await
            .unwrap();
        assert!(!result.status.success(), "{agent} bound a changed plugin");
        assert_eq!(fs::read(&registry).unwrap(), before, "{agent}");
    }
    assert!(!home.join("starts").exists());
}

async fn gateway(home: &Path, share: bool) -> (Child, String) {
    let mut cmd = command(home);
    cmd.args([
        "serve",
        "--listen",
        "127.0.0.1:0",
        "--duplicate-window-ms",
        "0",
    ]);
    if share {
        cmd.arg("--share");
    }
    start(cmd, "address").await
}

fn request(
    client: &reqwest::Client,
    addr: &str,
    path: &str,
    model: &str,
    stream: bool,
) -> reqwest::RequestBuilder {
    let schema = json!({"type":"object","properties":{}});
    let mut body = match path {
        "responses" => {
            json!({"input":"ping","tools":[{"type":"function","name":"lookup","parameters":schema}]})
        }
        "messages" => {
            json!({"messages":[{"role":"user","content":"ping"}],"max_tokens":32,"tools":[{"name":"lookup","input_schema":schema}]})
        }
        _ => json!({"messages":[{"role":"user","content":"ping"}]}),
    };
    body["model"] = json!(model);
    body["stream"] = json!(stream);
    client
        .post(format!("http://{addr}/v1/{path}"))
        .header("anthropic-beta", "keep")
        .header("openai-beta", "keep")
        .json(&body)
}

#[tokio::test]
async fn direct_login_bridges_cache_share_and_idle() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install(home).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let group = command(home)
        .args([
            "group",
            "add",
            "fallback",
            "--models",
            "plugin/demo/zen/echo@zen#missing,plugin/demo/zen/echo",
            "--strategy",
            "failover",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        group.status.success(),
        "{}",
        String::from_utf8_lossy(&group.stderr)
    );
    let (mut shared, addr) = gateway(home, true).await;
    for path in ["messages", "responses"] {
        assert_eq!(
            request(&client, &addr, path, MODEL, false)
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert!(!home.join("starts").exists());
    shared.kill().await.unwrap();
    let (_gw, addr) = gateway(home, false).await;
    for model in [
        "plugin/demo/zen/echo",
        "plugin/demo/placeholder/echo",
        MODEL,
    ] {
        for path in ["chat/completions", "messages", "responses"] {
            let r = request(&client, &addr, path, model, false)
                .send()
                .await
                .unwrap();
            assert_eq!(
                r.status(),
                StatusCode::UNAUTHORIZED,
                "{path} {model} {}",
                r.text().await.unwrap()
            );
            let v = r.json::<Value>().await.unwrap();
            assert_eq!(v["error"]["type"], "authentication_error");
            assert_eq!(v["error"]["code"], "plugin_login_required");
            assert!(
                v["error"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("plugin host login --name demo")
            );
        }
    }
    cli(
        home,
        &[
            "host",
            "login",
            "--name",
            "demo",
            "--provider",
            "zen",
            "--account",
            "zen#2",
        ],
    )
    .await;
    let catalog = client
        .get(format!("http://{addr}/v1/models"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        catalog["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "plugin/demo/zen/echo"),
        "{catalog}"
    );
    assert!(!catalog.to_string().contains("echo@zen#other"));
    let count = || fs::read_to_string(home.join("configs")).unwrap().len();
    let initial = count();
    for path in ["chat/completions", "messages", "responses"] {
        for stream in [false, true] {
            let r = request(&client, &addr, path, MODEL, stream)
                .send()
                .await
                .unwrap();
            assert_eq!(
                r.status(),
                200,
                "{path} {stream} {}",
                r.text().await.unwrap()
            );
            if stream {
                assert!(
                    r.headers()["content-type"]
                        .to_str()
                        .unwrap()
                        .starts_with("text/event-stream")
                );
                let text = r.text().await.unwrap();
                assert!(text.contains("pong") && text.contains("lookup"), "{text}");
                if path == "chat/completions" {
                    assert!(text.contains("[DONE]"));
                    continue;
                }
                let events: Vec<Value> = text
                    .lines()
                    .filter_map(|l| l.strip_prefix("data: "))
                    .map(|s| serde_json::from_str(s).unwrap())
                    .collect();
                let event = |kind: &str| {
                    events
                        .iter()
                        .find(|v| v["type"] == kind)
                        .unwrap_or_else(|| panic!("{kind}: {text}"))
                };
                if path == "messages" {
                    event("message_start");
                    assert!(
                        text.contains("input_json_delta") && text.contains("text_delta"),
                        "{text}"
                    );
                    assert_eq!(event("message_delta")["usage"]["output_tokens"], 2);
                    event("message_stop");
                } else {
                    event("response.output_text.delta");
                    event("response.function_call_arguments.delta");
                    assert_eq!(
                        event("response.completed")["response"]["usage"]["input_tokens"],
                        7
                    );
                }
            } else {
                let v = r.json::<Value>().await.unwrap();
                if path == "chat/completions" {
                    assert_eq!(v["choices"][0]["message"]["content"], "pong");
                    continue;
                }
                assert_eq!(v["usage"]["input_tokens"], 7);
                assert_eq!(v["usage"]["output_tokens"], 2);
                if path == "messages" {
                    assert_eq!(v["type"], "message");
                    assert_eq!(v["content"][0]["text"], "pong");
                    assert_eq!(v["content"][1]["type"], "tool_use");
                    assert_eq!(v["content"][1]["input"]["n"], 1);
                } else {
                    assert_eq!(v["object"], "response");
                    assert_eq!(v["output"][0]["content"][0]["text"], "pong");
                    assert_eq!(v["output"][1]["type"], "function_call");
                }
            }
        }
    }
    assert_eq!(count() - initial, 6, "unexpected extra discovery RPC");
    let fallback = request(&client, &addr, "messages", "group/fallback", false)
        .send()
        .await
        .unwrap();
    assert_eq!(fallback.status(), 200, "{}", fallback.text().await.unwrap());
    assert_eq!(
        fallback.json::<Value>().await.unwrap()["content"][0]["text"],
        "pong"
    );
    let r = client
        .post(format!("http://{addr}/v1/responses"))
        .json(&json!({"model":MODEL,"input":"x","previous_response_id":"r"}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.headers()["x-should-retry"], "false");
    assert_eq!(
        r.json::<Value>().await.unwrap()["error"]["code"],
        "unsupported_stateful_responses"
    );
    let r = client
        .post(format!("http://{addr}/v1/responses"))
        .json(&json!({"model":MODEL,"input":"x","unknown_setting":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(
        r.json::<Value>().await.unwrap()["error"]["code"],
        "unsupported_responses_field"
    );
    #[cfg(unix)]
    for pid in fs::read_to_string(home.join("starts")).unwrap().lines() {
        let pid = pid.parse::<i32>().unwrap();
        tokio::time::timeout(Duration::from_secs(9), async {
            // Signal zero checks only for existence of this fixture process.
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await
            }
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        })
        .await
        .expect("Bun did not exit");
    }
}

#[tokio::test]
async fn cold_routes_reverse_bridges_and_loader_errors() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install(home).await;
    for slot in ["zen#expired", "zen#login"] {
        cli(
            home,
            &[
                "host",
                "login",
                "--name",
                "demo",
                "--provider",
                "zen",
                "--account",
                slot,
            ],
        )
        .await;
    }
    let (_gw, addr) = gateway(home, false).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for slot in ["expired", "login"] {
        let model = format!("plugin/demo/zen/echo@{slot}");
        let r = request(&client, &addr, "messages", &model, false)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        let text = r.text().await.unwrap();
        assert!(text.contains("plugin_login_required") && !text.contains("SECRET"));
    }
    let turns = json!([{"role":"user","content":"ping"}]);
    for (path, body, pointer) in [
        (
            "messages",
            json!({"model":"plugin/demo/reverse/resp","messages":turns,"max_tokens":32}),
            "/content/0/text",
        ),
        (
            "responses",
            json!({"model":"plugin/demo/reverse/msg","input":"ping","store":false,"max_output_tokens":32}),
            "/output/0/content/0/text",
        ),
        (
            "chat/completions",
            json!({"model":"magpie-rust/plugin/demo/reverse/msg","messages":turns,"max_tokens":32}),
            "/choices/0/message/content",
        ),
    ] {
        let r = client
            .post(format!("http://{addr}/v1/{path}"))
            .header("anthropic-beta", "keep")
            .header("openai-beta", "keep")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{path}: {}", r.text().await.unwrap());
        let v = r.json::<Value>().await.unwrap();
        assert_eq!(v.pointer(pointer), Some(&json!("pong")), "{path}: {v}");
    }
    // Provider-only configuration leaves the registration generation unchanged.
    cli(
        home,
        &[
            "host",
            "configure",
            "--name",
            "demo",
            "--provider-option",
            "reverse.wire=messages",
        ],
    )
    .await;
    let r = request(
        &client,
        &addr,
        "messages",
        "plugin/demo/reverse/resp",
        false,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    assert_eq!(
        r.json::<Value>().await.unwrap()["content"][0]["text"],
        "pong"
    );
    // A cached protocol must never bypass digest validation.
    fs::write(home.join("demo.mjs"), "throw Error('changed')").unwrap();
    let r = request(
        &client,
        &addr,
        "messages",
        "plugin/demo/reverse/resp",
        false,
    )
    .send()
    .await
    .unwrap();
    assert_eq!(r.status(), 404);
}
