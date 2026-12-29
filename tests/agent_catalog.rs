//! Integration coverage for the reviewed Cowork and Junie archives.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const COWORK_PIN: &str = "674e7a3a20e200ca0f2b6e9d1d1e32589a9423b37fd39f2f8baf997e857fd09e";
const COWORK_SRI: &str = "sha512-pfw8aHbNaQaWIXvknSHOR6XchERnrv+Fca5XuGastkDc3GChZ5+yBfrDpmMRsPBbSNJB73YVWwWA5b7/QUo3MA==";
const JUNIE_PIN: &str = "c2c4da417b1d26819bbe9f0280de9e0654f8e2ac457d7eb4f6baf1fee73d134d";
const JUNIE_SRI: &str = "sha512-CymaKknizVQNkM7a76csfhP3MoG03j3Vgoz5AJSPFrcVBM7ysYiE/1m4NAPr8qbLpHCW5jwiUR/lbrrnWDhRmQ==";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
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
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for b in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(b).contains("TEST_PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}
fn unpack(home: &Path, dist: &Path, name: &str, pin: &str, sri: &str) {
    let dir = home.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    let report = cli(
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
    );
    let v: Value = serde_json::from_str(&report).unwrap();
    assert_eq!(v["source"]["sha256"], pin);
    assert_eq!(v["source"]["review_only"], true);
}
async fn upstream() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route("/v1/chat/completions", post(|Json(body): Json<Value>| async move {
        Json(json!({"id":"catalog-test","object":"chat.completion","created":1,"model":body["model"],"choices":[{"index":0,"message":{"role":"assistant","content":"catalog-reply"},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}))
    }));
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    addr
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
    let address = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "listening"
            {
                return v["address"].as_str().unwrap().to_owned();
            }
        }
        panic!("gateway exited before listening")
    })
    .await
    .unwrap();
    tokio::spawn(async move { while lines.next_line().await.unwrap().is_some() {} });
    (child, address)
}
fn json_out(home: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&cli(home, args, true)).unwrap()
}

#[tokio::test]
async fn real_catalog_packages_round_trip_and_attribute_loopback() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let dist = Path::new(&dist);
    cli(
        home,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            &format!("http://{}", upstream().await),
            "--api-key",
            "synthetic",
            "--models",
            "alpha,beta",
        ],
        true,
    );
    unpack(home, dist, "agent-cowork.tgz", COWORK_PIN, COWORK_SRI);
    unpack(home, dist, "agent-junie.tgz", JUNIE_PIN, JUNIE_SRI);
    let (_gw, addr) = gateway(home).await;
    let doctor = cli(home, &["doctor", "--clients-only", "--json"], true);
    assert!(doctor.contains("clients"));
    let cowork_ide = home.join(".codely/ide-settings.json");
    let cowork_store = home.join(".codely/settings.json");
    fs::create_dir_all(cowork_ide.parent().unwrap()).unwrap();
    fs::write(&cowork_ide, "{\"user\":true}\n").unwrap();
    fs::write(
        &cowork_store,
        "{\"customModels\":[{\"model\":\"user/model\"}]}\n",
    )
    .unwrap();
    assert_eq!(
        json_out(
            home,
            &[
                "agent",
                "cowork",
                "preview",
                "--model",
                "demo/alpha",
                "--listen",
                &addr
            ]
        )["state"],
        "preview"
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&cowork_ide).unwrap()).unwrap(),
        json!({"user":true})
    );
    assert_eq!(
        json_out(
            home,
            &[
                "agent",
                "cowork",
                "connect",
                "--model",
                "demo/alpha",
                "--listen",
                &addr
            ]
        )["state"],
        "configured"
    );
    let cowork_doc: Value =
        serde_json::from_str(&fs::read_to_string(&cowork_store).unwrap()).unwrap();
    assert!(
        cowork_doc["customModels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["model"] == "user/model")
    );
    let cowork_applied = fs::read_to_string(&cowork_ide).unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let reply: Value = client
        .post(format!("http://{addr}/agent/cowork/v1/chat/completions"))
        .bearer_auth("magpie-cowork")
        .json(&json!({"model":"demo/alpha","messages":[{"role":"user","content":"COWORK_TICKET"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "catalog-reply");
    fs::write(&cowork_ide, "{\"user\":true,\"edited\":true}\n").unwrap();
    cli(home, &["agent", "cowork", "disconnect"], false);
    assert!(home.join(".magpie-rust-cowork.restore.json").exists());
    // Restore only after the user-owned edit is reconciled.
    assert_eq!(
        json_out(home, &["agent", "cowork", "status"])["state"],
        "conflict"
    );
    let mut later: Value = serde_json::from_str(&cowork_applied).unwrap();
    later["theme"] = json!("custom");
    fs::write(&cowork_ide, later.to_string()).unwrap();
    assert_eq!(
        json_out(home, &["agent", "cowork", "status"])["state"],
        "configured"
    );
    cli(home, &["agent", "cowork", "disconnect"], true);
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&cowork_ide).unwrap()).unwrap(),
        json!({"user":true,"theme":"custom"})
    );
    assert_eq!(
        json_out(
            home,
            &[
                "agent",
                "junie",
                "connect",
                "--model",
                "demo/beta",
                "--listen",
                &addr
            ]
        )["state"],
        "configured"
    );
    let profile = fs::read_dir(home.join(".junie/magpie/models"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let before = fs::read_to_string(&profile).unwrap();
    fs::write(&profile, before.clone() + "\n// user edit\n").unwrap();
    let reply: Value = client
        .post(format!("http://{addr}/agent/junie/v1/chat/completions"))
        .bearer_auth("magpie-junie")
        .json(&json!({"model":"demo/beta","messages":[{"role":"user","content":"JUNIE_TICKET"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "catalog-reply");
    cli(home, &["agent", "junie", "disconnect"], false);
    assert!(profile.exists());
    assert!(fs::read_to_string(&profile).unwrap().contains("user edit"));
    fs::write(&profile, before).unwrap();
    // Simulate interruption before the final file was created.
    fs::remove_file(home.join(".junie/settings.json")).unwrap();
    assert_eq!(
        json_out(home, &["agent", "junie", "status"])["state"],
        "restore_pending"
    );
    cli(home, &["agent", "junie", "disconnect"], true);
    assert!(!profile.exists());
}
