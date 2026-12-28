//! MiniMax Design adapter with both original packages (MAGPIE_TEST_AGENT_DIST,
//! a folder with agent-minimax-design.tgz and agent-minimax-design-mac.tgz)
//! and a real loopback gateway. A synthetic upstream stands in for the
//! provider; Design is simulated from the written hub-config.json the way it
//! uses a custom provider: GET {baseUrl}/models with the entry's key, then one
//! chat. Exercises the edition native to each runner.
#![cfg(any(windows, target_os = "macos"))]
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const WIN: (&str, &str, &str) = (
    "agent-minimax-design.tgz",
    "2e27acb39a08d9f9bb1e9d8c3f3baad105f3c965b6509807a9fc665c0603675b",
    "sha512-4fW3FAdBYLsnXdKvqkW995JRJWGWDlThu/0WuLOQTip6Y9A51kaeLnoPXganJr3GAxzdj5mmm72qBzvdsFrFRQ==",
);
const MAC: (&str, &str, &str) = (
    "agent-minimax-design-mac.tgz",
    "56e24716387c35b434f3496655c0f46a98888c89d699dbf65c7ac89425fe0848",
    "sha512-XslXkbu5Kq6/HR8u8c8yKKyj/vdS27jEKJ9/yTqPES1KqTXg9ojeyub/rAx61zzld8MP8CzhZaTzIUKKVIVOfg==",
);
/// Design's own file: another custom model and settings Design manages.
const USER: &str = "{\n  \"config\": {\n    \"customModels\": {\n      \"user-custom-other\": {\"protocol\": \"anthropic\", \"apiKey\": \"TEST_PRIVATE\", \"models\": [{\"id\": \"x\", \"contextWindow\": 10, \"maxOutputTokens\": 5}]}\n    },\n    \"homeAgentModelId\": \"user-custom-other/x\"\n  },\n  \"theme\": \"dark\"\n}\n";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    run(home, args, ok).0
}

fn run(home: &Path, args: &[&str], ok: bool) -> (String, String) {
    let mut process = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    process.env_clear();
    #[cfg(windows)]
    process
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .env("APPDATA", home.join("Roaming Test"))
        .env("USERPROFILE", home)
        .env("TEMP", home);
    let out = process
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("TEST_PRIVATE"));
    }
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn unpack(home: &Path, dist: &OsStr, (file, pin, sri): (&str, &str, &str)) -> std::path::PathBuf {
    let pkg = home.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(dist).join(file);
    let args = [
        "plugin",
        "host",
        "unpack",
        tar.to_str().unwrap(),
        "--integrity",
        sri,
        "--dir",
        pkg.to_str().unwrap(),
        "--json",
    ];
    let report: Value = serde_json::from_str(&cli(home, &args, true)).unwrap();
    assert_eq!(report["source"]["sha256"], pin);
    assert_eq!(report["source"]["review_only"], true);
    pkg
}

/// Gives the provider's models the limits Design needs, as an import would.
fn set_caps(home: &Path, models: &[&str]) {
    let path = home.join(".config/magpie-rust/magpie.json");
    let mut reg: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let demo = &mut reg["providers"]["demo"];
    demo["models"] = json!(models);
    demo["model_caps"] = models
        .iter()
        .map(|m| {
            (
                m.to_string(),
                json!({"context": 100000, "output": 8192, "levels": ["low", "high"]}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into();
    fs::write(&path, serde_json::to_vec_pretty(&reg).unwrap()).unwrap();
}

#[tokio::test]
async fn original_minimax_design_packages_choose_the_edition_and_chat_through_the_gateway() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = upstream.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            // The public placeholder never reaches the provider.
            assert_eq!(headers["authorization"], "Bearer synthetic");
            assert_eq!(body["model"], "alpha");
            let echo = body["messages"].to_string().contains("MMD_TICKET_63");
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":if echo {"Receipt-M63"} else {"no"}},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}))
        }),
    );
    tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });
    let provider = |models: &str| {
        let args = [
            "provider",
            "add",
            "demo",
            "--base-url",
            &format!("http://{up_addr}"),
            "--api-key",
            "synthetic",
            "--models",
            models,
        ];
        cli(h, &args, true);
    };
    provider("alpha,beta");
    set_caps(h, &["alpha", "beta"]);

    let mut process = tokio::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    process.env_clear();
    #[cfg(windows)]
    process
        .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
        .env("USERPROFILE", h)
        .env("TEMP", h);
    let mut gw = process
        .env("HOME", h)
        .env("TMPDIR", h)
        .env("PATH", h)
        .arg("--home")
        .arg(h)
        .args(["serve", "--listen", "127.0.0.1:0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(gw.stderr.take().unwrap()).lines();
    let ready: Value = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let line = lines.next_line().await.unwrap().unwrap();
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "listening"
            {
                return v;
            }
        }
    })
    .await
    .unwrap();
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let addr = ready["address"].as_str().unwrap().to_owned();
    let agent =
        |verb: &str, ok: bool| run(h, &["agent", "minimax-design", verb, "--listen", &addr], ok);

    let (wrong, right, edition, file) = if cfg!(windows) {
        (
            MAC,
            WIN,
            "@magpie-community/agent-minimax-design",
            "Roaming Test/@hilo/desktop/hub-config.json",
        )
    } else {
        (
            WIN,
            MAC,
            "@magpie-community/agent-minimax-design-mac",
            "Library/Application Support/@hilo/desktop/hub-config.json",
        )
    };
    let other = unpack(h, &dist, wrong);
    let (_, err) = agent("preview", false);
    assert!(err.contains(&format!("{edition}@0.1.0")), "{err}");
    fs::remove_dir_all(other).unwrap();
    let pkg = unpack(h, &dist, right);
    let cfg = h.join(file);
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(&cfg, USER).unwrap();
    let preview: Value = serde_json::from_str(&agent("preview", true).0).unwrap();
    assert_eq!(preview["edition"], edition);
    assert!(
        preview["restart"]
            .as_str()
            .unwrap()
            .contains("Quit MiniMax Design")
    );
    assert_eq!(fs::read_to_string(&cfg).unwrap(), USER);
    cli(
        h,
        &[
            "agent",
            "minimax-design",
            "connect",
            "--listen",
            &addr,
            "--model",
            "demo/alpha",
        ],
        false,
    );
    agent("connect", true);
    let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(
        doc["config"]["customModels"]["user-custom-other"]["apiKey"],
        "TEST_PRIVATE"
    );
    let entry = &doc["config"]["customModels"]["user-custom-magpie"];
    let base = entry["baseUrl"].as_str().unwrap().to_owned();
    assert_eq!(base, format!("http://{addr}/agent/minimax-design/v1"));
    assert_eq!(entry["protocol"], "openai-compatible");
    let key = entry["apiKey"].as_str().unwrap().to_owned();
    assert_eq!(key, "magpie-minimax-design");
    assert_eq!(
        entry["models"],
        json!([
            {"id":"demo/alpha","contextWindow":100000,"maxOutputTokens":8192,"reasoningLevels":["low","high"]},
            {"id":"demo/beta","contextWindow":100000,"maxOutputTokens":8192,"reasoningLevels":["low","high"]}
        ])
    );

    // What Design does with the entry: list models, then send one chat.
    let http = reqwest::Client::new();
    let models: Value = http
        .get(format!("{base}/models"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let served: Vec<&str> = models["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    let declared: Vec<&str> = entry["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(served, declared);
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"model":declared[0],"messages":[{"role":"user","content":"MMD_TICKET_63"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-M63");
    let tail = cli(h, &["tail", "-n", "5", "--json"], true);
    assert!(
        tail.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["agent"] == "minimax-design" && row["client"] == "MiniMax Design"),
        "{tail}"
    );

    // A changed catalog is reported stale and refreshed in place.
    provider("alpha");
    set_caps(h, &["alpha"]);
    let status: Value =
        serde_json::from_str(&cli(h, &["agent", "minimax-design", "status"], true)).unwrap();
    assert_eq!(status["state"], "stale");
    let old = fs::read(&cfg).unwrap();
    agent("preview", true);
    assert_eq!(fs::read(&cfg).unwrap(), old);
    agent("connect", true);
    let status: Value =
        serde_json::from_str(&cli(h, &["agent", "minimax-design", "status"], true)).unwrap();
    assert_eq!(status["state"], "configured");

    // Design edits its own settings meanwhile; they stay after disconnect,
    // which works after the package is gone.
    let later = fs::read_to_string(&cfg)
        .unwrap()
        .replace("\"theme\": \"dark\"", "\"theme\": \"light\"");
    fs::write(&cfg, later).unwrap();
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "minimax-design", "disconnect"], true);
    assert_eq!(
        fs::read_to_string(&cfg).unwrap(),
        USER.replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
    );
    drop(gw);
}
