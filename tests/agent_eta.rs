//! Eta adapter with the original package (MAGPIE_TEST_AGENT_DIST, a folder
//! with agent-eta.tgz) and a real loopback gateway. A synthetic upstream
//! stands in for the provider; the Eta side is simulated from the written
//! magpie.json the way Eta reads it: GET {baseUrl}/v1/models, then one chat.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const PIN: &str = "3197216413607e9fc2ff173542cef2539751e2473d9080b938f0ea3b7b51ee7a";
const SRI: &str = "sha512-Su0oIljKkPkfQpnYVbmARmCxKbSrub81qSRlykf3Gbhvrw02sWgKjh6GmSUApR55brJT8jpRCc+zpSTm0GRa3w==";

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
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("TEST_PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}

#[tokio::test]
async fn original_eta_package_reads_models_and_chats_through_the_gateway() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    // Synthetic upstream: answers one chat and records the model it was asked.
    let upstream = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = upstream.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic");
            assert_eq!(body["model"], "alpha");
            let echo = body["messages"].to_string().contains("ETA_TICKET_61");
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":if echo {"Receipt-E61"} else {"no"}},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}))
        }),
    );
    tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });
    cli(
        h,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            &format!("http://{up_addr}"),
            "--api-key",
            "synthetic",
            "--models",
            "alpha",
        ],
        true,
    );
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(&dist).join("agent-eta.tgz");
    let report = cli(
        h,
        &[
            "plugin",
            "host",
            "unpack",
            tar.to_str().unwrap(),
            "--integrity",
            SRI,
            "--dir",
            pkg.to_str().unwrap(),
            "--json",
        ],
        true,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&report).unwrap()["source"]["sha256"],
        PIN
    );

    let mut gw = tokio::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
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

    let cfg = h.join(".config/eta/magpie.json");
    cli(h, &["agent", "eta", "preview", "--listen", &addr], true);
    assert!(!cfg.exists());
    cli(
        h,
        &[
            "agent",
            "eta",
            "connect",
            "--listen",
            &addr,
            "--model",
            "demo/alpha",
        ],
        false,
    );
    cli(h, &["agent", "eta", "connect", "--listen", &addr], true);
    let conn: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(conn["version"], 1);
    let base = conn["baseUrl"].as_str().unwrap();
    assert_eq!(base, format!("http://{addr}"));

    // What Eta does with the file: list the catalog, then send one chat.
    let http = reqwest::Client::new();
    let key = conn["apiKey"].as_str().unwrap();
    let hello: Value = http
        .get(format!("{base}/api/hello"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hello["name"], "magpie");
    assert_eq!(hello["version"], env!("CARGO_PKG_VERSION"));
    let models: Value = http
        .get(format!("{base}/v1/models"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = models["data"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(id, "demo/alpha");
    let reply: Value = http
        .post(format!("{base}/v1/chat/completions"))
        .bearer_auth(key)
        .header("x-magpie-session", "synthetic-eta-session")
        .json(&json!({"model":id,"messages":[{"role":"user","content":"ETA_TICKET_61"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-E61");

    let tail = cli(h, &["tail", "-n", "5", "--json"], true);
    assert!(
        tail.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["agent"] == "eta" && row["client"] == "Eta"),
        "{tail}"
    );
    // Disconnect works after the package is gone and keeps a later user field.
    let later = fs::read_to_string(&cfg)
        .unwrap()
        .replacen('{', "{\"theme\":\"dark\",", 1);
    fs::write(&cfg, later).unwrap();
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "eta", "disconnect"], true);
    let left: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(left, json!({"theme":"dark"}));
    drop(gw);
}
