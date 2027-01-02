//! Caller budgets over a large, partly damaged usage ledger. Budget checks read
//! cached per-batch totals, so this pins them to exact per-event accounting:
//! history seeded before start-up (with corrupt, non-UTF-8 and half-written
//! rows), 64 concurrent requests, `/api/status` budgets and `quota --json`.
use std::{
    io::Write,
    net::SocketAddr,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};

const SEED_ROWS: u64 = 12_000;
const CONCURRENT: usize = 64;
const TOKENS_PER_REQ: u64 = 30;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn isolate(cmd: &mut Command, home: &Path) {
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    for k in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "OPENCODE_CONFIG",
        "GEMINI_CLI_HOME",
    ] {
        cmd.env_remove(k);
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1");
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new(bin());
    isolate(&mut cmd, home);
    let out = cmd.args(args).output().expect("run magpie-rust");
    assert!(
        out.status.success(),
        "magpie-rust {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn add_key(home: &Path, name: &str, daily_tokens: u64) -> String {
    let out = run_ok(
        home,
        &[
            "key",
            "add",
            name,
            "--daily-tokens",
            &daily_tokens.to_string(),
        ],
    );
    out.lines()
        .find_map(|l| l.split("save it now): ").nth(1))
        .expect("raw key printed once")
        .trim()
        .to_owned()
}

fn row(ms: u128, caller: &str, input: u64, output: u64) -> String {
    json!({
        "time_unix_ms": ms,
        "provider": "p1",
        "agent": "curl",
        "client": "curl",
        "caller": caller,
        "model": "gpt-5.5",
        "route": "/v1/chat/completions",
        "status": 200,
        "failed": false,
        "failover": false,
        "input_bytes": 10,
        "output_bytes": 10,
        "input_tokens": input,
        "output_tokens": output,
        "estimated_input_tokens": 0,
        "estimated_output_tokens": 0,
        "usage_reported": true,
        "usage_complete": true,
    })
    .to_string()
}

struct Gateway {
    addr: SocketAddr,
    child: tokio::process::Child,
}

impl Gateway {
    async fn start(home: &Path) -> Self {
        let mut std_cmd = Command::new(bin());
        isolate(&mut std_cmd, home);
        std_cmd
            .args(["serve", "--listen", "127.0.0.1:0"])
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut cmd = tokio::process::Command::from(std_cmd);
        cmd.kill_on_drop(true);
        let mut child = cmd.spawn().expect("spawn gateway");
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let addr = tokio::time::timeout(Duration::from_secs(10), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v["event"] == "listening"
                {
                    return v["address"].as_str().unwrap().parse().unwrap();
                }
            }
            panic!("gateway exited before listening");
        })
        .await
        .expect("gateway startup timed out");
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self { addr, child }
    }

    async fn stop(mut self) {
        // Only this test's own child: SIGTERM lets the ledger flush.
        #[cfg(unix)]
        if let Some(pid) = self.child.id() {
            send_sigterm(pid);
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), self.child.wait()).await;
        let _ = self.child.start_kill();
    }
}

#[cfg(unix)]
fn send_sigterm(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status();
}

fn budget_used(status: &Value, name: &str) -> u64 {
    status["budgets"]
        .as_array()
        .and_then(|b| {
            b.iter()
                .find(|b| b["kind"] == "caller_daily_tokens" && b["name"] == name)
        })
        .and_then(|b| b["used"].as_u64())
        .unwrap_or_else(|| panic!("no {name} budget in {}", status["budgets"]))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn caller_budgets_stay_exact_over_large_damaged_ledger_under_concurrency() {
    let home = tempfile::tempdir().unwrap();
    let mock = Router::new().route(
        "/v1/chat/completions",
        post(|Json(body): Json<Value>| async move {
            Json(json!({
                "id": "chatcmpl_budget",
                "object": "chat.completion",
                "model": body["model"],
                "choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}],
                "usage": {"prompt_tokens": 20, "completion_tokens": TOKENS_PER_REQ - 20}
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    run_ok(
        home.path(),
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "openai",
            "--base-url",
            &format!("http://{mock_addr}"),
            "--api-key",
            "upstream-secret",
        ],
    );

    // Seed history across 20 days, spread over many window batches, plus rows
    // a reader must skip: corrupt JSON, invalid UTF-8 and a half-written tail.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let day_start = now / 86_400_000 * 86_400_000;
    let mut alice_today = 0u64;
    let mut bob_today = 0u64;
    let mut data = Vec::new();
    for i in 0..SEED_ROWS {
        // Always seed both callers today, even just after UTC midnight.
        let ms = if i >= SEED_ROWS - 3 {
            now
        } else {
            now - 20 * 86_400_000
                + u128::from(i) * (20 * 86_400_000 - 5_000) / u128::from(SEED_ROWS)
        };
        let caller = if i % 3 == 0 { "bob" } else { "alice" };
        let (input, output) = (5 + i % 11, 1 + i % 4);
        if ms >= day_start {
            *if caller == "bob" {
                &mut bob_today
            } else {
                &mut alice_today
            } += input + output;
        }
        data.extend_from_slice(row(ms, caller, input, output).as_bytes());
        data.push(b'\n');
        if i == 4_000 {
            data.extend_from_slice(b"{\"time_unix_ms\": not json\n");
        }
        if i == 8_000 {
            data.extend_from_slice(b"\xff\xfe\x00garbage\n");
        }
    }
    let half = row(now - 1_000, "alice", 999_999, 999_999);
    data.extend_from_slice(&half.as_bytes()[..half.len() / 2]);
    assert!(alice_today > 0 && bob_today > 0, "seed must cover today");

    let bob_key = add_key(home.path(), "bob", bob_today);
    let alice_key = add_key(home.path(), "alice", u64::MAX / 4);
    let dir = home.path().join(".config/magpie-rust");
    std::fs::File::create(dir.join("usage.jsonl"))
        .unwrap()
        .write_all(&data)
        .unwrap();

    let gw = Gateway::start(home.path()).await;
    let client = reqwest::Client::new();
    let url = format!("http://{}/v1/chat/completions", gw.addr);
    let status_url = format!("http://{}/api/status", gw.addr);
    let get_status = |key: String| {
        let client = client.clone();
        let status_url = status_url.clone();
        async move {
            let resp = client
                .get(&status_url)
                .header("x-magpie-key", key)
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            resp.json::<Value>().await.unwrap()
        }
    };

    let before = get_status(alice_key.clone()).await;
    assert_eq!(budget_used(&before, "alice"), alice_today);
    assert_eq!(budget_used(&before, "bob"), bob_today);

    // Bob's seeded usage already equals the limit: the first request is refused.
    let refused = client
        .post(&url)
        .header("authorization", format!("Bearer {bob_key}"))
        .json(&json!({"model": "p1/gpt-5.5", "messages": [{"role": "user", "content": "hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 429);
    let body: Value = refused.json().await.unwrap();
    assert_eq!(body["error"]["limit_name"], "daily_tokens");

    // 64 concurrent requests plus concurrent status polls.
    let mut tasks = Vec::new();
    for i in 0..CONCURRENT {
        let client = client.clone();
        let url = url.clone();
        let key = alice_key.clone();
        tasks.push(tokio::spawn(async move {
            client
                .post(&url)
                .header("authorization", format!("Bearer {key}"))
                .json(&json!({"model": "p1/gpt-5.5", "messages": [{"role": "user", "content": format!("r{i}")}]}))
                .send()
                .await
                .unwrap()
                .status()
        }));
    }
    let polls: Vec<_> = (0..16)
        .map(|_| tokio::spawn(get_status(alice_key.clone())))
        .collect();
    for t in tasks {
        assert_eq!(t.await.unwrap(), 200);
    }
    for p in polls {
        let used = budget_used(&p.await.unwrap(), "alice");
        assert!(used >= alice_today && used <= alice_today + CONCURRENT as u64 * TOKENS_PER_REQ);
    }

    let after = get_status(alice_key.clone()).await;
    assert_eq!(
        budget_used(&after, "alice"),
        alice_today + CONCURRENT as u64 * TOKENS_PER_REQ
    );
    assert_eq!(budget_used(&after, "bob"), bob_today);
    gw.stop().await;
    server.abort();

    // The persisted ledger keeps every valid seeded row plus the new requests.
    let quota: Value = serde_json::from_str(&run_ok(home.path(), &["quota", "--json"])).unwrap();
    let alice_seeded = SEED_ROWS - SEED_ROWS.div_ceil(3);
    assert_eq!(
        quota["by_caller"]["alice"]["requests"],
        alice_seeded + CONCURRENT as u64
    );
    // A budget refusal happens before forwarding and is never metered.
    assert_eq!(quota["by_caller"]["bob"]["requests"], SEED_ROWS.div_ceil(3));

    // A restart rebuilds the same budget totals from disk.
    let gw = Gateway::start(home.path()).await;
    let restarted = {
        let resp = reqwest::Client::new()
            .get(format!("http://{}/api/status", gw.addr))
            .header("x-magpie-key", &alice_key)
            .send()
            .await
            .unwrap();
        resp.json::<Value>().await.unwrap()
    };
    assert_eq!(
        budget_used(&restarted, "alice"),
        alice_today + CONCURRENT as u64 * TOKENS_PER_REQ
    );
    gw.stop().await;
}
