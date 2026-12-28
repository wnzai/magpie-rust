//! Pi-Desktop adapter with the original package (MAGPIE_TEST_AGENT_DIST, a
//! folder with agent-pi-desktop.tgz) and a real loopback gateway. A synthetic
//! upstream stands in for the provider; Pi-Desktop is simulated from the
//! written manifest.json the way it uses a provider card: GET
//! {baseUrl}/models with the card's key, then one chat.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const PIN: &str = "f43dbb8397a41599728dfdd19ed61c25f999ad0c03cca290bae21391d92d4679";
const SRI: &str = "sha512-XD0EichDBIXb0K+xLSx2glcyRhlMNcHQWco3hMp0UU2q4iWJJ8IKYy4dQudnTzyj5o+8wa702jJADdP6a6JzUg==";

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
async fn original_pi_desktop_package_declares_models_and_chats_through_the_gateway() {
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
            let echo = body["messages"].to_string().contains("PI_TICKET_62");
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":if echo {"Receipt-P62"} else {"no"}},"finish_reason":"stop"}],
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
            "alpha,beta",
        ],
        true,
    );
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(&dist).join("agent-pi-desktop.tgz");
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

    let cfg = h.join(".config/magpie-pi-desktop/plugin/manifest.json");
    let agent =
        |verb: &str, ok: bool| cli(h, &["agent", "pi-desktop-app", verb, "--listen", &addr], ok);
    let preview: Value = serde_json::from_str(&agent("preview", true)).unwrap();
    assert_eq!(preview["state"], "preview");
    assert!(!cfg.exists());
    cli(
        h,
        &[
            "agent",
            "pi-desktop-app",
            "connect",
            "--listen",
            &addr,
            "--model",
            "demo/alpha",
        ],
        false,
    );
    let wired: Value = serde_json::from_str(&agent("connect", true)).unwrap();
    assert!(
        wired["restart"]
            .as_str()
            .unwrap()
            .contains("Load local plugin")
    );
    let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(doc["version"], "0.2.0");
    assert_eq!(doc["main"], "manifest.json");
    let card = &doc["contributes"]["providers"][0];
    let base = card["baseUrl"].as_str().unwrap().to_owned();
    assert_eq!(base, format!("http://{addr}/agent/pi-desktop-app/v1"));
    assert_eq!(doc["magpie"]["baseUrl"], base);
    let key = doc["magpie"]["apiKey"].as_str().unwrap().to_owned();
    assert_eq!(key, "magpie-pi-desktop-app");

    // What Pi-Desktop does with a card: list the models, then send one chat.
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
    let declared: Vec<&str> = card["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(declared, served);
    assert_eq!(declared, ["demo/alpha", "demo/beta"]);
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .json(&json!({"model":declared[0],"messages":[{"role":"user","content":"PI_TICKET_62"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-P62");
    let tail = cli(h, &["tail", "-n", "5", "--json"], true);
    assert!(
        tail.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["agent"] == "pi-desktop-app" && row["client"] == "Pi-Desktop"),
        "{tail}"
    );

    // A changed model list is refreshed by hand: connect refuses and says how.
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
    let refused = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", h)
        .env("PATH", h)
        .arg("--home")
        .arg(h)
        .args(["agent", "pi-desktop-app", "connect", "--listen", &addr])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("disconnect, then connect"));
    let status: Value =
        serde_json::from_str(&cli(h, &["agent", "pi-desktop-app", "status"], true)).unwrap();
    assert_eq!(status["state"], "configured");

    // Disconnect works after the package is gone and keeps a later user field.
    let later = fs::read_to_string(&cfg)
        .unwrap()
        .replacen('{', "{\"note\":\"mine\",", 1);
    fs::write(&cfg, later).unwrap();
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "pi-desktop-app", "disconnect"], true);
    let left: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(left, json!({"note":"mine"}));
    drop(gw);
}
