use axum::{
    Json, Router,
    http::HeaderMap,
    response::IntoResponse,
    routing::{get, post},
};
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
    net::TcpListener,
    process::{Child, Command},
};

const DIRECT_MODEL: &str = "plugin/stateful/zen/chatonly@zen#1";
const SAVED_MODEL: &str = "lab/chatonly";
const SAVED_KEY: &str = "sk-magpie-p13-stateful-key";

fn bun_command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    let bun = std::env::var_os("MAGPIE_TEST_BUN").unwrap();
    let bun_dir = Path::new(&bun).parent().unwrap();
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .args(["--home"])
        .arg(home)
        .kill_on_drop(true);
    #[cfg(not(windows))]
    cmd.env("PATH", bun_dir);
    #[cfg(windows)]
    {
        for key in ["SystemRoot", "WINDIR", "SystemDrive", "COMSPEC", "PATHEXT"] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
        let mut paths = vec![bun_dir.to_path_buf()];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        cmd.env("PATH", std::env::join_paths(paths).unwrap());
    }
    cmd
}

fn plain_command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_PLUGIN_P13_KEY", SAVED_KEY)
        .args(["--home"])
        .arg(home)
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        for key in [
            "SystemRoot",
            "WINDIR",
            "SystemDrive",
            "COMSPEC",
            "PATHEXT",
            "PATH",
        ] {
            if let Some(val) = std::env::var_os(key) {
                cmd.env(key, val);
            }
        }
    }
    cmd
}

async fn bun_cli(home: &Path, args: &[&str]) -> Value {
    let out = bun_command(home)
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

async fn start_gateway(mut cmd: Command, extra: &[&str]) -> (Child, String) {
    cmd.args([
        "serve",
        "--listen",
        "127.0.0.1:0",
        "--duplicate-window-ms",
        "0",
    ])
    .args(extra)
    .stderr(Stdio::piped())
    .stdout(Stdio::null());
    let mut child = cmd.spawn().unwrap();
    let mut stderr = BufReader::new(child.stderr.take().unwrap()).lines();
    let line = tokio::time::timeout(Duration::from_secs(10), stderr.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ready: Value = serde_json::from_str(&line).unwrap();
    let addr = ready["address"].as_str().unwrap().to_owned();
    (child, addr)
}

const CHAT_PLUGIN_SOURCE: &str = r#"
import {appendFileSync} from "node:fs"
appendFileSync(ROOT+"/starts",process.pid+"\n")
let seq=0
export default ()=>({
  config(c){
    c.provider.zen={api:"https://zen.invalid/v1",models:{chatonly:{protocol:"openai-chat"}}}
  },
  auth:{
    provider:"zen",
    methods:[{type:"api",keyless:true,authorize(){return {type:"success",key:"public"}}}],
    async loader(get){
      if((await get()).key!=="public")throw Error("missing credentials")
      return {fetch(url,init){
        const b=JSON.parse(init.body)
        if(!url.endsWith("/chat/completions")||b.model!=="chatonly"||!Array.isArray(b.messages))
          throw Error("invalid chat request")
        if("prompt_cache_retention" in b||"previous_response_id" in b||"conversation" in b||"store" in b)
          throw Error("leaked responses-only field: "+Object.keys(b).join(","))
        seq+=1
        appendFileSync(ROOT+"/requests.jsonl",JSON.stringify({seq,body:b})+"\n")
        const id="chatcmpl-"+seq
        const usage={prompt_tokens:10+seq,completion_tokens:3,total_tokens:13+seq}
        const base={id,model:"chatonly",created:1000+seq}
        const last=b.messages[b.messages.length-1]
        const lastText=typeof last.content==="string"?last.content:JSON.stringify(last.content)
        const wantTool=last.role==="user" && lastText.includes("USE_TOOL") && !b.messages.some(m=>m.role==="tool")
        if(wantTool){
          const tool={id:"call_"+seq,type:"function",function:{name:"lookup",arguments:'{"city":"SF"}'}}
          const message={role:"assistant",content:"checking",reasoning_content:"plan lookup",tool_calls:[tool]}
          if(!b.stream){
            return Response.json({...base,object:"chat.completion",choices:[{index:0,message,finish_reason:"tool_calls"}],usage})
          }
          const chunk=(delta,finish_reason=null)=>({...base,object:"chat.completion.chunk",choices:[{index:0,delta,finish_reason}]})
          const frames=[
            chunk({role:"assistant",reasoning_content:"plan lookup"}),
            chunk({content:"checking"}),
            chunk({tool_calls:[{...tool,index:0}]}),
            chunk({},"tool_calls"),
            {...base,choices:[],usage}
          ]
          return new Response(frames.map(v=>"data: "+JSON.stringify(v)+"\n\n").join("")+"data: [DONE]\n\n",{headers:{"content-type":"text/event-stream"}})
        }
        const replyText="reply-"+seq+":"+b.messages.length
        const message={role:"assistant",content:replyText}
        if(!b.stream){
          return Response.json({...base,object:"chat.completion",choices:[{index:0,message,finish_reason:"stop"}],usage})
        }
        if(!b.stream_options?.include_usage)throw Error("missing include_usage")
        const chunk=(delta,finish_reason=null)=>({...base,object:"chat.completion.chunk",choices:[{index:0,delta,finish_reason}]})
        const frames=[
          chunk({role:"assistant",content:"reply-"+seq+":"}),
          chunk({content:String(b.messages.length)}),
          chunk({},"stop"),
          {...base,choices:[],usage}
        ]
        return new Response(frames.map(v=>"data: "+JSON.stringify(v)+"\n\n").join("")+"data: [DONE]\n\n",{headers:{"content-type":"text/event-stream"}})
      }}
    }
  }
})
"#;

async fn install_chat_plugin(home: &Path) {
    let source = home.join("stateful.mjs");
    fs::write(
        &source,
        CHAT_PLUGIN_SOURCE.replace("ROOT", &json!(home).to_string()),
    )
    .unwrap();
    let path = source.to_str().unwrap();
    let review = bun_cli(home, &["host", "inspect", path]).await;
    bun_cli(
        home,
        &[
            "host",
            "trust",
            "--name",
            "stateful",
            path,
            "--sha256",
            review["sha256"].as_str().unwrap(),
        ],
    )
    .await;
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let mut entries: Value = serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
    entries["stateful"]["runtime"] = json!({"idle_timeout_secs": 1});
    fs::write(&state, entries.to_string()).unwrap();
    bun_cli(home, &["host", "enable", "--name", "stateful"]).await;
    bun_cli(
        home,
        &[
            "host",
            "login",
            "--name",
            "stateful",
            "--provider",
            "zen",
            "--account",
            "zen#1",
        ],
    )
    .await;
}

fn read_requests(home: &Path) -> Vec<Value> {
    let path = home.join("requests.jsonl");
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn parse_terminal_sse(text: &str) -> Value {
    let frames: Vec<Value> = text
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .filter_map(|s| serde_json::from_str(s).ok())
        .collect();
    let done: Vec<&Value> = frames
        .iter()
        .filter(|f| {
            matches!(
                f["type"].as_str(),
                Some("response.completed" | "response.incomplete")
            )
        })
        .collect();
    assert_eq!(done.len(), 1, "expected 1 terminal event in: {text}");
    assert_eq!(
        done[0]["type"],
        format!(
            "response.{}",
            done[0]["response"]["status"].as_str().unwrap()
        )
    );
    done[0]["response"].clone()
}

async fn send_responses(
    client: &reqwest::Client,
    addr: &str,
    body: Value,
) -> (u16, HeaderMap, Value) {
    let stream = body["stream"] == true;
    let resp = client
        .post(format!("http://{addr}/v1/responses"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let headers = resp.headers().clone();
    let text = resp.text().await.unwrap();
    let parsed = if status == 200 && stream {
        parse_terminal_sse(&text)
    } else {
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("status={status} body={text}: {e}"))
    };
    (status, headers, parsed)
}

#[cfg(unix)]
async fn assert_all_bun_exited(home: &Path) {
    let starts = fs::read_to_string(home.join("starts")).unwrap();
    let pids: Vec<i32> = starts.lines().map(|l| l.parse().unwrap()).collect();
    assert!(!pids.is_empty(), "expected at least one Bun start");
    for pid in pids {
        tokio::time::timeout(Duration::from_secs(9), async {
            while unsafe { libc::kill(pid, 0) } == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ESRCH)
            );
        })
        .await
        .expect("Bun process did not exit after idle timeout");
    }
}

#[tokio::test]
async fn direct_chat_plugin_stateful_json_sse_branching_retention_and_idle() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install_chat_plugin(home).await;
    let (mut gw, addr) = start_gateway(bun_command(home), &[]).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    // 1. Non-streaming Turn 1 with prompt_cache_retention + prompt_cache_key.
    let (status, _, r1) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "instructions": "be terse",
            "input": "seed-json",
            "prompt_cache_key": "ck-json",
            "prompt_cache_retention": "24h"
        }),
    )
    .await;
    assert_eq!(status, 200, "{r1}");
    let id1 = r1["id"].as_str().unwrap().to_owned();
    let reqs = read_requests(home);
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0]["body"]["prompt_cache_key"], "ck-json");
    assert!(reqs[0]["body"].get("prompt_cache_retention").is_none());

    // 2. Fork two independent branches from Turn 1 (2A and 2B), then extend both (3A and 3B).
    let (status, _, r2a) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": id1,
            "prompt_cache_retention": "in_memory",
            "input": "branch-alpha"
        }),
    )
    .await;
    assert_eq!(status, 200, "{r2a}");
    let id2a = r2a["id"].as_str().unwrap().to_owned();

    let (status, _, r2b) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": id1,
            "input": "branch-beta"
        }),
    )
    .await;
    assert_eq!(status, 200, "{r2b}");
    let id2b = r2b["id"].as_str().unwrap().to_owned();

    let (status, _, r3a) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": id2a,
            "input": "confirm-alpha"
        }),
    )
    .await;
    assert_eq!(status, 200, "{r3a}");

    let (status, _, r3b) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": id2b,
            "input": "confirm-beta"
        }),
    )
    .await;
    assert_eq!(status, 200, "{r3b}");

    let reqs = read_requests(home);
    assert_eq!(reqs.len(), 5);
    let m2a = reqs[1]["body"]["messages"].to_string();
    assert!(m2a.contains("seed-json") && m2a.contains("reply-1") && m2a.contains("branch-alpha"));
    let m2b = reqs[2]["body"]["messages"].to_string();
    assert!(
        m2b.contains("seed-json")
            && m2b.contains("reply-1")
            && m2b.contains("branch-beta")
            && !m2b.contains("branch-alpha")
    );
    let m3a = reqs[3]["body"]["messages"].to_string();
    assert!(
        m3a.contains("seed-json")
            && m3a.contains("branch-alpha")
            && m3a.contains("confirm-alpha")
            && !m3a.contains("branch-beta")
    );
    let m3b = reqs[4]["body"]["messages"].to_string();
    assert!(
        m3b.contains("seed-json")
            && m3b.contains("branch-beta")
            && m3b.contains("confirm-beta")
            && !m3b.contains("branch-alpha")
    );

    // 3. Streaming SSE Turn 1 -> Streaming SSE Turn 2A & JSON Fork Turn 2B.
    let (status, _, sse1) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "stream": true,
            "input": "seed-sse",
            "prompt_cache_retention": "24h"
        }),
    )
    .await;
    assert_eq!(status, 200, "{sse1}");
    let sse_id1 = sse1["id"].as_str().unwrap().to_owned();

    let (status, _, sse2a) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "stream": true,
            "previous_response_id": sse_id1,
            "input": "sse-branch-a"
        }),
    )
    .await;
    assert_eq!(status, 200, "{sse2a}");
    let sse_id2a = sse2a["id"].as_str().unwrap().to_owned();

    let (status, _, sse2b) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "stream": false,
            "previous_response_id": sse_id1,
            "input": "sse-branch-b"
        }),
    )
    .await;
    assert_eq!(status, 200, "{sse2b}");

    let (status, _, sse3a) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "stream": true,
            "previous_response_id": sse_id2a,
            "input": "sse-confirm-a"
        }),
    )
    .await;
    assert_eq!(status, 200, "{sse3a}");

    let reqs = read_requests(home);
    assert_eq!(reqs.len(), 9);
    let m_sse2b = reqs[7]["body"]["messages"].to_string();
    assert!(
        m_sse2b.contains("seed-sse")
            && m_sse2b.contains("sse-branch-b")
            && !m_sse2b.contains("sse-branch-a")
    );
    let m_sse3a = reqs[8]["body"]["messages"].to_string();
    assert!(
        m_sse3a.contains("seed-sse")
            && m_sse3a.contains("sse-branch-a")
            && m_sse3a.contains("sse-confirm-a")
            && !m_sse3a.contains("sse-branch-b")
    );

    // 4. conversation continuation (string and object form) + conflicting IDs.
    let (status, _, _) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "conversation": "conv-chat-1",
            "input": "conv-first"
        }),
    )
    .await;
    assert_eq!(status, 200);
    let (status, _, _) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "conversation": {"id": "conv-chat-1"},
            "input": "conv-second"
        }),
    )
    .await;
    assert_eq!(status, 200);
    let reqs = read_requests(home);
    assert_eq!(reqs.len(), 11);
    let m_conv2 = reqs[10]["body"]["messages"].to_string();
    assert!(m_conv2.contains("conv-first") && m_conv2.contains("conv-second"));

    let before_conflict = read_requests(home).len();
    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": id1,
            "conversation": "conv-chat-1",
            "input": "conflict"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "invalid_responses_request");
    assert_eq!(read_requests(home).len(), before_conflict);

    // 5. store: false (stateless with prompt_cache_retention AND stateful read without persisting child).
    let (status, _, nostore) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "store": false,
            "prompt_cache_retention": "24h",
            "input": "stateless-only"
        }),
    )
    .await;
    assert_eq!(status, 200, "{nostore}");
    let nostore_id = nostore["id"].as_str().unwrap().to_owned();
    let count_after_nostore = read_requests(home).len();

    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": nostore_id,
            "input": "should-fail"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "unsupported_stateful_responses");
    assert_eq!(read_requests(home).len(), count_after_nostore);

    let (status, _, nostore_child) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "store": false,
            "previous_response_id": id1,
            "input": "read-only-turn"
        }),
    )
    .await;
    assert_eq!(status, 200, "{nostore_child}");
    let nostore_child_id = nostore_child["id"].as_str().unwrap().to_owned();
    let count_after_child = read_requests(home).len();

    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": nostore_child_id,
            "input": "cannot-continue-nostore-child"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "unsupported_stateful_responses");
    assert_eq!(read_requests(home).len(), count_after_child);

    #[cfg(unix)]
    assert_all_bun_exited(home).await;
    gw.kill().await.unwrap();
}

#[tokio::test]
async fn direct_chat_plugin_tool_calls_stateful_json_and_sse() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install_chat_plugin(home).await;
    let (mut gw, addr) = start_gateway(bun_command(home), &[]).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    let tools = json!([{
        "type": "function",
        "name": "lookup",
        "description": "Look up city weather",
        "parameters": {"type": "object", "properties": {"city": {"type": "string"}}}
    }]);

    for stream in [false, true] {
        let before = read_requests(home).len();
        let (status, _, r1) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "stream": stream,
                "tools": tools,
                "input": "USE_TOOL check SF"
            }),
        )
        .await;
        assert_eq!(status, 200, "stream={stream} {r1}");
        let id1 = r1["id"].as_str().unwrap().to_owned();
        let call = r1["output"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["type"] == "function_call")
            .unwrap_or_else(|| panic!("missing function_call in {r1}"));
        let call_id = call["call_id"].as_str().unwrap().to_owned();
        assert_eq!(call["name"], "lookup");

        let (status, _, r2) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "stream": stream,
                "tools": tools,
                "previous_response_id": id1,
                "input": [{"type": "function_call_output", "call_id": call_id, "output": "72F sunny"}]
            }),
        )
        .await;
        assert_eq!(status, 200, "stream={stream} {r2}");
        let id2 = r2["id"].as_str().unwrap().to_owned();

        let (status, _, r3) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "stream": stream,
                "previous_response_id": id2,
                "input": "what about tomorrow?"
            }),
        )
        .await;
        assert_eq!(status, 200, "stream={stream} {r3}");

        let reqs = read_requests(home);
        assert_eq!(reqs.len(), before + 3);
        let m2 = reqs[before + 1]["body"]["messages"].as_array().unwrap();
        assert_eq!(m2.len(), 3, "stream={stream} m2={m2:?}");
        assert_eq!(m2[0]["role"], "user");
        assert_eq!(m2[1]["role"], "assistant");
        assert_eq!(m2[1]["reasoning_content"], "plan lookup");
        assert_eq!(m2[1]["tool_calls"][0]["id"], call_id);
        assert_eq!(m2[1]["tool_calls"][0]["function"]["name"], "lookup");
        assert_eq!(m2[2]["role"], "tool");
        assert_eq!(m2[2]["tool_call_id"], call_id);
        assert_eq!(m2[2]["content"], "72F sunny");

        let m3 = reqs[before + 2]["body"]["messages"].as_array().unwrap();
        assert_eq!(m3.len(), 5, "stream={stream} m3={m3:?}");
        assert_eq!(m3[3]["role"], "assistant");
        assert_eq!(m3[4]["role"], "user");
    }

    #[cfg(unix)]
    assert_all_bun_exited(home).await;
    gw.kill().await.unwrap();
}

#[tokio::test]
async fn direct_chat_plugin_budget_errors_unknown_too_large_evicted() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    install_chat_plugin(home).await;
    let (mut gw, addr) = start_gateway(
        bun_command(home),
        &[
            "--session-max-entry-bytes",
            "4096",
            "--session-max-bytes",
            "16384",
        ],
    )
    .await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    // Unknown ID before any stored turn: 400 and 0 upstream chat completions.
    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": "resp_does_not_exist",
            "input": "hello"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "unsupported_stateful_responses");
    assert_eq!(read_requests(home).len(), 0);

    // Oversized turn (>4096 bytes) succeeds on Turn 1, then fails with session_history_too_large and 0 upstream calls.
    let (status, _, big) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "input": "x".repeat(4500)
        }),
    )
    .await;
    assert_eq!(status, 200, "{big}");
    let big_id = big["id"].as_str().unwrap().to_owned();
    let before_too_large = read_requests(home).len();
    assert_eq!(before_too_large, 1);

    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": big_id,
            "input": "continue big"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "session_history_too_large");
    assert_eq!(read_requests(home).len(), before_too_large);

    // Fill the 16 KiB budget with 5 turns (~2.4 KiB each) so the first turn is evicted by LRU.
    let mut ids = Vec::new();
    for i in 0..5 {
        let (status, _, resp) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "input": format!("turn-{i}-{}", "z".repeat(2400))
            }),
        )
        .await;
        assert_eq!(status, 200, "{resp}");
        ids.push(resp["id"].as_str().unwrap().to_owned());
    }
    let before_evicted = read_requests(home).len();

    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": ids[0],
            "input": "use evicted"
        }),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "session_history_evicted");
    assert_eq!(read_requests(home).len(), before_evicted);

    // Latest turn is still live and continuable.
    let (status, _, live) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "previous_response_id": ids[4],
            "input": "use latest"
        }),
    )
    .await;
    assert_eq!(status, 200, "{live}");
    assert_eq!(read_requests(home).len(), before_evicted + 1);

    #[cfg(unix)]
    assert_all_bun_exited(home).await;
    gw.kill().await.unwrap();
}

#[tokio::test]
async fn saved_plugin_chat_route_stateful_chaining_branching_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let catalog = json!({
        "object": "list",
        "has_more": false,
        "data": [{
            "id": SAVED_MODEL,
            "magpie_protocol": "chat",
            "object": "model",
            "owned_by": "lab",
            "magpie_label": "chatonly"
        }]
    });
    let hits_handler = Arc::clone(&hits);
    let seen_handler = Arc::clone(&seen);
    let app = Router::new()
        .route("/v1/models", get(move || async move { Json(catalog) }))
        .route(
            "/v1/chat/completions",
            post(move |headers: HeaderMap, Json(body): Json<Value>| {
                let hits = Arc::clone(&hits_handler);
                let seen = Arc::clone(&seen_handler);
                async move {
                    assert_eq!(headers["authorization"], format!("Bearer {SAVED_KEY}"));
                    assert!(body.get("prompt_cache_retention").is_none());
                    assert!(body.get("previous_response_id").is_none());
                    let seq = hits.fetch_add(1, Ordering::SeqCst) + 1;
                    seen.lock().unwrap().push(body.clone());
                    let id = format!("saved-chat-{seq}");
                    let usage = json!({"prompt_tokens": 5, "completion_tokens": 2});
                    let reply = format!("saved-reply-{seq}");
                    let finish = match body["messages"][0]["content"].as_str() {
                        Some("limit") => "length",
                        Some("filter") => "content_filter",
                        _ => "stop",
                    };
                    if body["stream"] == true {
                        let c1 = json!({"id": id, "model": SAVED_MODEL, "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"role": "assistant", "content": reply}, "finish_reason": finish}], "usage": usage});
                        return (
                            [("content-type", "text/event-stream")],
                            format!("data: {c1}\n\ndata: [DONE]\n\n"),
                        )
                            .into_response();
                    }
                    Json(json!({
                        "id": id,
                        "model": SAVED_MODEL,
                        "object": "chat.completion",
                        "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": finish}],
                        "usage": usage
                    }))
                    .into_response()
                }
            }),
        );
    let upstream = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let out = plain_command(home)
        .args([
            "plugin",
            "add",
            "--gateway",
            &origin,
            "--key-env",
            "MAGPIE_PLUGIN_P13_KEY",
            "--model",
            SAVED_MODEL,
            "--json",
        ])
        .output()
        .await
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let (mut gw, addr) = start_gateway(plain_command(home), &[]).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let model = format!("plugin/{SAVED_MODEL}");

    // Unknown ID rejected with structured error and 0 upstream hits.
    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({"model": model, "previous_response_id": "unknown-saved", "input": "hi"}),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false"),
        "headers={headers:?} err={err}"
    );
    assert_eq!(err["error"]["code"], "unsupported_stateful_responses");
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Turn 1 SSE with prompt_cache_retention -> Turn 2 JSON -> Branch 2B SSE.
    let (status, _, t1) = send_responses(
        &client,
        &addr,
        json!({"model": model, "stream": true, "prompt_cache_retention": "24h", "input": "saved-root"}),
    )
    .await;
    assert_eq!(status, 200, "{t1}");
    let id1 = t1["id"].as_str().unwrap().to_owned();

    let (status, _, t2a) = send_responses(
        &client,
        &addr,
        json!({"model": model, "previous_response_id": id1, "input": "saved-a"}),
    )
    .await;
    assert_eq!(status, 200, "{t2a}");

    let (status, _, t2b) = send_responses(
        &client,
        &addr,
        json!({"model": model, "stream": true, "previous_response_id": id1, "input": "saved-b"}),
    )
    .await;
    assert_eq!(status, 200, "{t2b}");

    let captured = seen.lock().unwrap().clone();
    assert_eq!(captured.len(), 3);
    let m2a = captured[1]["messages"].to_string();
    assert!(m2a.contains("saved-root") && m2a.contains("saved-reply-1") && m2a.contains("saved-a"));
    let m2b = captured[2]["messages"].to_string();
    assert!(
        m2b.contains("saved-root")
            && m2b.contains("saved-reply-1")
            && m2b.contains("saved-b")
            && !m2b.contains("saved-a")
    );

    // Switching from conversation (SSE + JSON object form) to previous_response_id
    // must preserve Turn 1 history and stay isolated from later conversation writes.
    let (status, _, c1) = send_responses(
        &client,
        &addr,
        json!({"model": model, "stream": true, "conversation": "saved-conv", "input": "conv-one"}),
    )
    .await;
    assert_eq!(status, 200, "{c1}");
    let (status, _, c2) = send_responses(
        &client,
        &addr,
        json!({"model": model, "conversation": {"id": "saved-conv"}, "input": "conv-two"}),
    )
    .await;
    assert_eq!(status, 200, "{c2}");
    let c2_id = c2["id"].as_str().unwrap().to_owned();
    assert!(c2_id.starts_with("resp_"), "{c2}");

    let (status, _, c3) = send_responses(
        &client,
        &addr,
        json!({"model": model, "stream": true, "previous_response_id": c2_id, "input": "conv-three"}),
    )
    .await;
    assert_eq!(status, 200, "{c3}");

    let captured = seen.lock().unwrap().clone();
    assert_eq!(captured.len(), 6);
    let m_c3 = captured[5]["messages"].to_string();
    assert!(
        m_c3.contains("conv-one")
            && m_c3.contains("saved-reply-4")
            && m_c3.contains("conv-two")
            && m_c3.contains("saved-reply-5")
            && m_c3.contains("conv-three"),
        "expected full conversation history after switching to previous_response_id: {m_c3}"
    );

    for stream in [false, true] {
        for (input, reason, expected) in [
            ("limit", "max_output_tokens", 200),
            ("filter", "content_filter", 400),
        ] {
            let (status, _, first) = send_responses(
                &client,
                &addr,
                json!({"model":model,"stream":stream,"input":input}),
            )
            .await;
            assert_eq!(status, 200, "{first}");
            assert_eq!(first["status"], "incomplete");
            assert_eq!(first["incomplete_details"]["reason"], reason);
            let before = hits.load(Ordering::SeqCst);
            let (status, _, second) = send_responses(
                &client,
                &addr,
                json!({"model":model,"stream":stream,"previous_response_id":first["id"],"input":"continue"}),
            )
            .await;
            assert_eq!(status, expected, "{second}");
            if expected == 200 {
                let captured = seen.lock().unwrap();
                let messages = &captured.last().unwrap()["messages"];
                assert_eq!(messages[0]["content"][0]["text"], input);
                assert_eq!(messages[1]["content"], format!("saved-reply-{before}"));
                assert_eq!(messages[2]["content"], "continue");
            } else {
                assert_eq!(hits.load(Ordering::SeqCst), before);
            }
        }
    }

    gw.kill().await.unwrap();
    upstream.abort();
}

#[tokio::test]
async fn direct_chat_plugin_reused_upstream_id_after_bun_restart_and_conversation_switch() {
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let persist_path = home.join("sessions.json");
    install_chat_plugin(home).await;
    let persist_arg = persist_path.to_str().unwrap().to_owned();
    let (mut gw, addr) =
        start_gateway(bun_command(home), &["--session-store-path", &persist_arg]).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    // 1. First Bun process: plugin returns chatcmpl-1 and chatcmpl-2; gateway assigns unique resp_* IDs.
    let (status, _, alpha) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "input": "alpha"}),
    )
    .await;
    assert_eq!(status, 200, "{alpha}");
    let id_alpha = alpha["id"].as_str().unwrap().to_owned();
    assert!(id_alpha.starts_with("resp_"), "{alpha}");

    let (status, _, child) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "previous_response_id": id_alpha, "input": "child"}),
    )
    .await;
    assert_eq!(status, 200, "{child}");
    let id_child = child["id"].as_str().unwrap().to_owned();
    assert!(id_child.starts_with("resp_") && id_child != id_alpha);

    // Wait for Bun to exit on idle so its in-process `seq` resets to 0 and returns chatcmpl-1 again.
    #[cfg(unix)]
    assert_all_bun_exited(home).await;

    // 2. Second Bun process returns chatcmpl-1 again for an independent session ("beta").
    let (status, _, beta) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "input": "beta"}),
    )
    .await;
    assert_eq!(status, 200, "{beta}");
    let id_beta = beta["id"].as_str().unwrap().to_owned();
    assert!(id_beta.starts_with("resp_") && id_beta != id_alpha && id_beta != id_child);

    // Continuing the old branch (id_child) must still receive alpha -> reply -> child -> reply -> next, never beta.
    let (status, _, next) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "previous_response_id": id_child, "input": "next"}),
    )
    .await;
    assert_eq!(status, 200, "{next}");
    let reqs = read_requests(home);
    assert_eq!(reqs.len(), 4);
    let m_next = reqs[3]["body"]["messages"].to_string();
    assert!(
        m_next.contains("alpha")
            && m_next.contains("child")
            && m_next.contains("next")
            && !m_next.contains("beta"),
        "cross-branch contamination after Bun restart: {m_next}"
    );

    // 3. Wait for Bun idle exit again; a store:false turn also gets chatcmpl-1 from Bun
    //    but receives a fresh unique resp_* ID that cannot read beta or any other session.
    #[cfg(unix)]
    assert_all_bun_exited(home).await;

    let (status, _, private) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "store": false, "input": "private-only"}),
    )
    .await;
    assert_eq!(status, 200, "{private}");
    let id_private = private["id"].as_str().unwrap().to_owned();
    assert!(id_private.starts_with("resp_") && id_private != id_beta && id_private != id_alpha);
    let before_private_retry = read_requests(home).len();

    let (status, headers, err) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "previous_response_id": id_private, "input": "retry"}),
    )
    .await;
    assert_eq!(status, 400, "{err}");
    assert_eq!(
        headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
        Some("false")
    );
    assert_eq!(err["error"]["code"], "unsupported_stateful_responses");
    assert_eq!(read_requests(home).len(), before_private_retry);

    // 4. Switch from conversation (SSE + JSON object) to previous_response_id (SSE) on direct plugin.
    let (status, _, conv1) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "stream": true, "conversation": "abc", "input": "one"}),
    )
    .await;
    assert_eq!(status, 200, "{conv1}");
    let (status, _, conv2) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "conversation": {"id": "abc"}, "input": "two"}),
    )
    .await;
    assert_eq!(status, 200, "{conv2}");
    let id_conv2 = conv2["id"].as_str().unwrap().to_owned();

    let (status, _, conv3) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "stream": true, "previous_response_id": id_conv2, "input": "three"}),
    )
    .await;
    assert_eq!(status, 200, "{conv3}");
    let id_conv3 = conv3["id"].as_str().unwrap().to_owned();

    let (status, _, conv4) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "conversation": "abc", "input": "four"}),
    )
    .await;
    assert_eq!(status, 200, "{conv4}");

    let (status, _, conv5) = send_responses(
        &client,
        &addr,
        json!({"model": DIRECT_MODEL, "previous_response_id": id_conv3, "input": "five"}),
    )
    .await;
    assert_eq!(status, 200, "{conv5}");

    let reqs = read_requests(home);
    let m_conv3 = reqs[reqs.len() - 3]["body"]["messages"].to_string();
    assert!(
        m_conv3.contains("one") && m_conv3.contains("two") && m_conv3.contains("three"),
        "missing Turn 1 after conversation -> previous_response_id switch: {m_conv3}"
    );
    let m_conv4 = reqs[reqs.len() - 2]["body"]["messages"].to_string();
    assert!(
        m_conv4.contains("one")
            && m_conv4.contains("two")
            && m_conv4.contains("four")
            && !m_conv4.contains("three"),
        "conversation view leaked previous_response_id branch: {m_conv4}"
    );
    let m_conv5 = reqs[reqs.len() - 1]["body"]["messages"].to_string();
    assert!(
        m_conv5.contains("one")
            && m_conv5.contains("two")
            && m_conv5.contains("three")
            && m_conv5.contains("five")
            && !m_conv5.contains("four"),
        "previous_response_id branch leaked later conversation turn: {m_conv5}"
    );

    // 5. store:false reading parent history must not rewrite the persisted snapshot file.
    let before_bytes = fs::read(&persist_path).unwrap();
    let before_mtime = fs::metadata(&persist_path).unwrap().modified().unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    let (status, _, ro_child) = send_responses(
        &client,
        &addr,
        json!({
            "model": DIRECT_MODEL,
            "store": false,
            "previous_response_id": id_conv2,
            "input": "readonly-child"
        }),
    )
    .await;
    assert_eq!(status, 200, "{ro_child}");
    assert_eq!(fs::read(&persist_path).unwrap(), before_bytes);
    assert_eq!(
        fs::metadata(&persist_path).unwrap().modified().unwrap(),
        before_mtime
    );

    #[cfg(unix)]
    assert_all_bun_exited(home).await;
    gw.kill().await.unwrap();
}

#[tokio::test]
async fn conversation_continues_under_low_max_entries_direct_and_saved() {
    let words = ["red", "green", "blue", "yellow", "orange"];

    // 1. Saved plugin Chat bridge under --session-max-entries 1 and 2.
    for max_entries in [1usize, 2usize] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let catalog = json!({
            "object": "list",
            "has_more": false,
            "data": [{
                "id": SAVED_MODEL,
                "magpie_protocol": "chat",
                "object": "model",
                "owned_by": "lab",
                "magpie_label": "chatonly"
            }]
        });
        let hits_handler = Arc::clone(&hits);
        let seen_handler = Arc::clone(&seen);
        let app = Router::new()
            .route("/v1/models", get(move || async move { Json(catalog) }))
            .route(
                "/v1/chat/completions",
                post(move |Json(body): Json<Value>| {
                    let hits = Arc::clone(&hits_handler);
                    let seen = Arc::clone(&seen_handler);
                    async move {
                        let seq = hits.fetch_add(1, Ordering::SeqCst) + 1;
                        seen.lock().unwrap().push(body.clone());
                        let reply = format!("R{seq}");
                        let usage = json!({"prompt_tokens": 5, "completion_tokens": 2});
                        if body["stream"] == true {
                            let c1 = json!({"id": "chatcmpl-1", "model": SAVED_MODEL, "object": "chat.completion.chunk", "choices": [{"index": 0, "delta": {"role": "assistant", "content": reply}, "finish_reason": "stop"}], "usage": usage});
                            return (
                                [("content-type", "text/event-stream")],
                                format!("data: {c1}\n\ndata: [DONE]\n\n"),
                            )
                                .into_response();
                        }
                        Json(json!({
                            "id": "chatcmpl-1",
                            "model": SAVED_MODEL,
                            "object": "chat.completion",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": reply}, "finish_reason": "stop"}],
                            "usage": usage
                        }))
                        .into_response()
                    }
                }),
            );
        let upstream = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let out = plain_command(home)
            .args([
                "plugin",
                "add",
                "--gateway",
                &origin,
                "--key-env",
                "MAGPIE_PLUGIN_P13_KEY",
                "--model",
                SAVED_MODEL,
                "--json",
            ])
            .output()
            .await
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );

        let max_arg = max_entries.to_string();
        let (mut gw, addr) =
            start_gateway(plain_command(home), &["--session-max-entries", &max_arg]).await;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let model = format!("plugin/{SAVED_MODEL}");

        let mut ids = Vec::new();
        for (i, word) in words.iter().enumerate() {
            let (status, _, resp) = send_responses(
                &client,
                &addr,
                json!({
                    "model": model,
                    "stream": i % 2 == 0,
                    "conversation": "cap",
                    "input": word
                }),
            )
            .await;
            assert_eq!(status, 200, "max_entries={max_entries} {word}: {resp}");
            ids.push(resp["id"].as_str().unwrap().to_owned());
        }

        // Switch from conversation to previous_response_id on the 5th response ID.
        let (status, _, probe) = send_responses(
            &client,
            &addr,
            json!({
                "model": model,
                "previous_response_id": ids[4],
                "input": "probe"
            }),
        )
        .await;
        assert_eq!(status, 200, "max_entries={max_entries} {probe}");

        // Evicted first response ID must fail with session_history_evicted and 0 upstream calls.
        let before_evicted = hits.load(Ordering::SeqCst);
        let (status, headers, err) = send_responses(
            &client,
            &addr,
            json!({
                "model": model,
                "previous_response_id": ids[0],
                "input": "stale"
            }),
        )
        .await;
        assert_eq!(status, 400, "max_entries={max_entries} {err}");
        assert_eq!(
            headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
            Some("false")
        );
        assert_eq!(err["error"]["code"], "session_history_evicted");
        assert_eq!(hits.load(Ordering::SeqCst), before_evicted);

        // Continue conversation after side probe; probe must not leak into conversation.
        let (status, _, after) = send_responses(
            &client,
            &addr,
            json!({
                "model": model,
                "conversation": "cap",
                "input": "purple"
            }),
        )
        .await;
        assert_eq!(status, 200, "max_entries={max_entries} {after}");

        let captured = seen.lock().unwrap().clone();
        assert_eq!(captured.len(), 7);
        let m_orange = captured[4]["messages"].to_string();
        for token in [
            "red", "R1", "green", "R2", "blue", "R3", "yellow", "R4", "orange",
        ] {
            assert!(
                m_orange.contains(token),
                "max_entries={max_entries} missing {token} in orange turn: {m_orange}"
            );
        }
        let m_probe = captured[5]["messages"].to_string();
        for token in [
            "red", "R1", "green", "R2", "blue", "R3", "yellow", "R4", "orange", "R5", "probe",
        ] {
            assert!(
                m_probe.contains(token),
                "max_entries={max_entries} missing {token} in probe turn: {m_probe}"
            );
        }
        let m_purple = captured[6]["messages"].to_string();
        assert!(
            m_purple.contains("orange")
                && m_purple.contains("purple")
                && !m_purple.contains("probe"),
            "max_entries={max_entries} probe leaked into conversation: {m_purple}"
        );

        gw.kill().await.unwrap();
        upstream.abort();
    }

    // 2. Direct Bun 1.5.0 Chat-only community plugin under --session-max-entries 1 and 2.
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        return;
    }
    for max_entries in [1usize, 2usize] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        install_chat_plugin(home).await;
        let max_arg = max_entries.to_string();
        let (mut gw, addr) =
            start_gateway(bun_command(home), &["--session-max-entries", &max_arg]).await;
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();

        let mut ids = Vec::new();
        for (i, word) in words.iter().enumerate() {
            let (status, _, resp) = send_responses(
                &client,
                &addr,
                json!({
                    "model": DIRECT_MODEL,
                    "stream": i % 2 == 0,
                    "conversation": "cap",
                    "input": word
                }),
            )
            .await;
            assert_eq!(
                status, 200,
                "direct max_entries={max_entries} {word}: {resp}"
            );
            ids.push(resp["id"].as_str().unwrap().to_owned());
        }
        let (status, _, probe) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "stream": true,
                "previous_response_id": ids[4],
                "input": "probe"
            }),
        )
        .await;
        assert_eq!(
            status, 200,
            "direct max_entries={max_entries} probe: {probe}"
        );

        let before_evicted = read_requests(home).len();
        let (status, headers, err) = send_responses(
            &client,
            &addr,
            json!({
                "model": DIRECT_MODEL,
                "previous_response_id": ids[0],
                "input": "stale"
            }),
        )
        .await;
        assert_eq!(status, 400, "direct max_entries={max_entries} {err}");
        assert_eq!(
            headers.get("x-should-retry").and_then(|v| v.to_str().ok()),
            Some("false")
        );
        assert_eq!(err["error"]["code"], "session_history_evicted");
        assert_eq!(read_requests(home).len(), before_evicted);

        let reqs = read_requests(home);
        assert_eq!(reqs.len(), 6);
        let m_probe = reqs[5]["body"]["messages"].to_string();
        for token in ["red", "green", "blue", "yellow", "orange", "probe"] {
            assert!(
                m_probe.contains(token),
                "direct max_entries={max_entries} missing {token} in probe turn: {m_probe}"
            );
        }

        #[cfg(unix)]
        assert_all_bun_exited(home).await;
        gw.kill().await.unwrap();
    }
}
