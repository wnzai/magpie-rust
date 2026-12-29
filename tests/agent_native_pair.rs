//! Native nanobot and UEBox integrations against the published community archives.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const NANOBOT_PIN: &str = "b8843cdee000061aa48dcee290c2d6a6e2f72c72aac46f47a93a508144749b47";
const NANOBOT_SRI: &str = "sha512-P/i+4Jjv2Q+WNarua9R1CEZ2arFoP6KOz1M88JZwSWun2xhYnsVTbbBHVVFET3THY3Wf8OEguxSF0n7QB1Q0xQ==";
const UEBOX_PIN: &str = "694c06c16bec70752adb06e0d7e5b27fbc64027283a8366379f7cdaf96542fdd";
const UEBOX_SRI: &str = "sha512-CeJnLhHVvi8mEeRa//le209KhbzBwQdGZVDa08x+7+7yRGjy+Zd6eDEFSQumZqcew6z3rZXnENPFY0VUEp2fgA==";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("APPDATA", home.join("Roaming"))
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for b in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(b).contains("TEST_PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}
fn json_out(home: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&cli(home, args, true)).unwrap()
}

fn unpack(home: &Path, dist: &Path, name: &str, pin: &str, sri: &str) {
    let dir = home.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    let report: Value = serde_json::from_str(&cli(
        home,
        &[
            "plugin",
            "host",
            "unpack",
            dist.join(name).to_str().unwrap(),
            "--integrity",
            sri,
            "--dir",
            dir.to_str().unwrap(),
            "--json",
        ],
        true,
    ))
    .unwrap();
    assert_eq!(report["source"]["sha256"], pin);
    assert_eq!(report["source"]["entry"], "./index.mjs");
}

async fn gateway(home: &Path) -> (tokio::process::Child, String) {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(["serve", "--listen", "127.0.0.1:0"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let ready: Value = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let line = lines
                .next_line()
                .await
                .unwrap()
                .expect("gateway closed before listening");
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "listening"
            {
                break v;
            }
        }
    })
    .await
    .unwrap();
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    (child, ready["address"].as_str().unwrap().to_owned())
}

async fn upstream() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/v1/chat/completions", post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic");
            assert_eq!(body["model"], "alpha");
            Json(json!({"id":"chat-1","object":"chat.completion","model":"alpha","choices":[{"index":0,"message":{"role":"assistant","content":"native-chat-receipt"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}))
        }))
        .route("/v1/responses", post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic");
            assert_eq!(body["model"], "alpha");
            Json(json!({"id":"resp-1","object":"response","status":"completed","model":"alpha","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"native-responses-receipt"}]}],"usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5}}))
        }));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

fn attributed(home: &Path, agent: &str, client: &str) -> bool {
    cli(home, &["tail", "-n", "20", "--json"], true)
        .lines()
        .filter_map(|x| serde_json::from_str::<Value>(x).ok())
        .any(|x| x["agent"] == agent && x["client"] == client)
}

#[tokio::test]
async fn native_nanobot_and_uebox_pair_round_trip() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = Path::new(&dist);
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let doctor = json_out(h, &["doctor", "--clients-only", "--json"]);
    let paths = doctor["client_paths"].as_object().unwrap();
    assert_eq!(paths.len(), 4);
    assert!(
        paths
            .values()
            .all(|p| Path::new(p.as_str().unwrap()).starts_with(h))
    );
    let up = upstream().await;
    cli(
        h,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            &format!("http://{up}"),
            "--api-key",
            "synthetic",
            "--models",
            "alpha",
        ],
        true,
    );
    unpack(h, dist, "agent-nanobot.tgz", NANOBOT_PIN, NANOBOT_SRI);
    unpack(h, dist, "agent-uebox.tgz", UEBOX_PIN, UEBOX_SRI);
    let (_gateway, addr) = gateway(h).await;
    exercise_nanobot(h, &addr).await;
    exercise_uebox(h, &addr).await;
}

async fn exercise_nanobot(h: &Path, addr: &str) {
    let path = h.join(".nanobot/config.json");
    let original = r#"{"providers":{"local":{"apiKey":"TEST_PRIVATE"}},"agents":{"defaults":{"modelPreset":"local"}},"userSetting":true}
"#;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, original).unwrap();
    let args = |verb| {
        [
            "agent",
            "nanobot",
            verb,
            "--model",
            "demo/alpha",
            "--listen",
            addr,
        ]
    };
    assert_eq!(json_out(h, &args("preview"))["state"], "preview");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(json_out(h, &args("connect"))["state"], "configured");
    let first = fs::read_to_string(&path).unwrap();
    assert_eq!(json_out(h, &args("connect"))["changed"], false);
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(
        doc["providers"]["magpie"]["apiBase"],
        format!("http://{addr}/agent/nanobot/v1")
    );
    let reply: Value = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://{addr}/agent/nanobot/v1/chat/completions"))
        .bearer_auth("magpie-nanobot")
        .json(
            &json!({"model":"demo/alpha","messages":[{"role":"user","content":"nanobot-ticket"}]}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reply["choices"][0]["message"]["content"],
        "native-chat-receipt"
    );
    assert!(attributed(h, "nanobot", "nanobot"));
    let mut conflict = doc.clone();
    conflict["providers"]["magpie"]["apiBase"] = json!("http://manual.invalid");
    fs::write(&path, serde_json::to_string(&conflict).unwrap()).unwrap();
    assert_eq!(
        json_out(h, &["agent", "nanobot", "status"])["state"],
        "conflict"
    );
    let _ = cli(h, &["agent", "nanobot", "disconnect"], false);
    let mut edited = doc;
    edited["manual"] = json!(true);
    fs::write(&path, serde_json::to_string(&edited).unwrap()).unwrap();
    assert_eq!(
        json_out(h, &["agent", "nanobot", "disconnect"])["state"],
        "disconnected"
    );
    let restored: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(restored["providers"]["local"]["apiKey"], "TEST_PRIVATE");
    assert_eq!(restored["manual"], true);
}

async fn exercise_uebox(h: &Path, addr: &str) {
    let path = if cfg!(target_os = "windows") {
        h.join("Roaming/unreal-box/models.json")
    } else if cfg!(target_os = "macos") {
        h.join("Library/Application Support/unreal-box/models.json")
    } else {
        h.join(".config/unreal-box/models.json")
    };
    let original = r#"{"version":3,"providers":[{"id":"local","apiKey":"TEST_PRIVATE"}],"roles":{"default":"local"}}
"#;
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, original).unwrap();
    let args = |verb| ["agent", "uebox", verb, "--listen", addr];
    assert_eq!(json_out(h, &args("preview"))["state"], "preview");
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(json_out(h, &args("connect"))["state"], "configured");
    let first = fs::read_to_string(&path).unwrap();
    assert_eq!(json_out(h, &args("connect"))["changed"], false);
    let doc: Value = serde_json::from_str(&first).unwrap();
    let p = &doc["providers"][0];
    assert_eq!(p["id"], "local");
    let reply: Value = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://{addr}/agent/uebox/v1/responses"))
        .bearer_auth("magpie-uebox")
        .json(&json!({"model":"demo/alpha","input":"uebox-ticket"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reply["output"][0]["content"][0]["text"],
        "native-responses-receipt"
    );
    assert!(attributed(h, "uebox", "UEBox"));
    let mut selected = doc.clone();
    selected["roles"]["chat"] = json!({"providerId":"magpie","modelId":"demo/alpha"});
    fs::write(&path, selected.to_string()).unwrap();
    assert_eq!(json_out(h, &["agent", "uebox", "status"])["selected"], true);
    cli(h, &["agent", "uebox", "disconnect"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), selected.to_string());
    let mut conflict = doc.clone();
    conflict["providers"][1]["apiKey"] = json!("manual");
    fs::write(&path, serde_json::to_string(&conflict).unwrap()).unwrap();
    assert_eq!(
        json_out(h, &["agent", "uebox", "status"])["state"],
        "conflict"
    );
    let _ = cli(h, &["agent", "uebox", "disconnect"], false);
    fs::write(&path, &first).unwrap();
    assert_eq!(
        json_out(h, &["agent", "uebox", "disconnect"])["state"],
        "disconnected"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}
