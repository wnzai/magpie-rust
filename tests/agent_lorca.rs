//! Lorca adapter with the original package (MAGPIE_TEST_AGENT_DIST, a folder
//! with agent-lorca.tgz) and a real loopback gateway. A synthetic upstream
//! stands in for the provider; Lorca is simulated from the written
//! credentials.json the way it uses a custom provider: GET {base_url}/models
//! with the provider's key, then one chat. Lorca itself is never started.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const PIN: &str = "3a0d305ae77c63eb840a1b7e70e30a72b5a2341a5567c38077da4d390b5aa424";
const SRI: &str = "sha512-7TlrjzrWOxo9YTQYMPkqQjxp5B8oyjv9rmR7bSmVCJLNjvye2GKUZafE/QqSjkalEp/JHKZQdDj/w0s0ME0hTg==";
/// Lorca's file: a built-in key, another custom provider and a setting.
const USER: &str = "{
  \"anthropic\": {\"api_key\": \"TEST_PRIVATE\"},
  \"custom\": {
    \"custom:gemini\": {\"name\": \"Gemini\", \"api\": \"chat-completions\", \"base_url\": \"https://example.invalid/v1\", \"api_key\": \"TEST_PRIVATE\", \"models\": [], \"created_at\": 1}
  },
  \"theme\": \"dark\"
}
";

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
async fn original_lorca_package_writes_its_provider_and_chats_through_the_gateway() {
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
            let echo = body["messages"].to_string().contains("LORCA_TICKET_64");
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":if echo {"Receipt-L64"} else {"no"}},"finish_reason":"stop"}],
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
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(&dist).join("agent-lorca.tgz");
    let args = [
        "plugin",
        "host",
        "unpack",
        tar.to_str().unwrap(),
        "--integrity",
        SRI,
        "--dir",
        pkg.to_str().unwrap(),
        "--json",
    ];
    let report: Value = serde_json::from_str(&cli(h, &args, true)).unwrap();
    assert_eq!(report["source"]["sha256"], PIN);
    assert_eq!(report["source"]["review_only"], true);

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
    let agent = |verb: &str, ok: bool| cli(h, &["agent", "lorca", verb, "--listen", &addr], ok);
    let status =
        || -> Value { serde_json::from_str(&cli(h, &["agent", "lorca", "status"], true)).unwrap() };

    let cfg = h.join(".lorca/credentials.json");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(&cfg, USER).unwrap();
    let preview: Value = serde_json::from_str(&agent("preview", true)).unwrap();
    assert_eq!(preview["state"], "preview");
    assert!(
        preview["restart"]
            .as_str()
            .unwrap()
            .contains("quit and reopen Lorca")
    );
    assert_eq!(fs::read_to_string(&cfg).unwrap(), USER);
    cli(
        h,
        &[
            "agent",
            "lorca",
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
    assert_eq!(doc["custom"]["custom:gemini"]["api_key"], "TEST_PRIVATE");
    let entry = doc["custom"]["custom:magpie"].clone();
    let base = entry["base_url"].as_str().unwrap().to_owned();
    assert_eq!(base, format!("http://{addr}/agent/lorca/v1"));
    assert_eq!(entry["name"], "Magpie");
    assert_eq!(entry["api"], "chat-completions");
    let key = entry["api_key"].as_str().unwrap().to_owned();
    assert_eq!(key, "magpie-lorca");
    let created = entry["created_at"].clone();
    assert!(created.as_u64().is_some());
    assert_eq!(status()["state"], "configured");

    // What Lorca does with the provider: list models, then send one chat.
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
    assert_eq!(declared, ["demo/alpha", "demo/beta"]);
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .header("user-agent", "lorca/0.1")
        .json(
            &json!({"model":declared[0],"messages":[{"role":"user","content":"LORCA_TICKET_64"}]}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-L64");
    let tail = cli(h, &["tail", "-n", "5", "--json"], true);
    assert!(
        tail.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["agent"] == "lorca" && row["client"] == "Lorca"),
        "{tail}"
    );

    // Lorca edits its own settings meanwhile; then the catalog changes.
    let later = fs::read_to_string(&cfg)
        .unwrap()
        .replace("\"theme\": \"dark\"", "\"theme\": \"light\"");
    fs::write(&cfg, later).unwrap();
    provider("beta");
    assert_eq!(status()["state"], "stale");
    agent("connect", true);
    let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    let entry = &doc["custom"]["custom:magpie"];
    assert_eq!(entry["created_at"], created);
    assert_eq!(entry["models"].as_array().unwrap().len(), 1);
    assert_eq!(doc["theme"], "light");
    assert_eq!(status()["state"], "configured");

    // Disconnect works after the package is gone and keeps the later edit.
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "lorca", "disconnect"], true);
    assert_eq!(
        fs::read_to_string(&cfg).unwrap(),
        USER.replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
    );
    drop(gw);
}

/// Picker preferences imported from Magpie's settings.json apply to Lorca's
/// declared models the way the gateway applies them to /agent/lorca/v1/models.
/// Rules for other clients never leak into Lorca's file.
#[tokio::test]
async fn lorca_declares_only_the_models_its_picker_rules_show() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let src = h.join("magpie-export");
    fs::create_dir_all(&src).unwrap();
    let providers = src.join("providers.json");
    let settings = src.join("settings.json");
    fs::write(
        &providers,
        json!({"providers":[
            {"id":"first","anthropic":"http://127.0.0.1:1","models":["a","b","c"]},
            {"id":"second","responses":"http://127.0.0.1:1","models":["d","e"]}
        ]})
        .to_string(),
    )
    .unwrap();
    // Lorca picks first/a, second/d and first/c in that order. Other clients'
    // rules hide or empty what Lorca keeps.
    let rules = |lorca: Value| {
        json!({"pickedModels":{"lorca":lorca},
               "orderedModels":{"lorca":["second/d","first/a"]},
               "hiddenModels":{"claude":["first/a"]},
               "visible":{"codex":[]},
               "unknown":"TEST_PRIVATE"})
        .to_string()
    };
    fs::write(&settings, rules(json!(["first/a", "second/d", "first/c"]))).unwrap();
    let import = [
        "import-magpie",
        "--from",
        providers.to_str().unwrap(),
        "--json",
    ];
    cli(h, &import, true);

    let pkg = h.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(&dist).join("agent-lorca.tgz");
    let args = [
        "plugin",
        "host",
        "unpack",
        tar.to_str().unwrap(),
        "--integrity",
        SRI,
        "--dir",
        pkg.to_str().unwrap(),
        "--json",
    ];
    let report: Value = serde_json::from_str(&cli(h, &args, true)).unwrap();
    assert_eq!(report["source"]["sha256"], PIN);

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
    let status =
        || -> Value { serde_json::from_str(&cli(h, &["agent", "lorca", "status"], true)).unwrap() };
    let cfg = h.join(".lorca/credentials.json");
    let declared = || -> Vec<String> {
        let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        doc["custom"]["custom:magpie"]["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    };

    cli(h, &["agent", "lorca", "connect", "--listen", &addr], true);
    // Only Lorca's picked models, in Lorca's order; first/b and second/e stay out.
    assert_eq!(declared(), ["second/d", "first/a", "first/c"]);
    let text = fs::read_to_string(&cfg).unwrap();
    for absent in ["first/b", "second/e", "TEST_PRIVATE"] {
        assert!(!text.contains(absent), "{absent}");
    }
    // The gateway shows Lorca the same list, and the unfiltered list is wider.
    let http = reqwest::Client::new();
    let ids = async |path: &str| -> Vec<String> {
        let body: Value = http
            .get(format!("http://{addr}{path}"))
            .bearer_auth("magpie-lorca")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(ids("/agent/lorca/v1/models").await, declared());
    assert_eq!(ids("/v1/models").await.len(), 5);
    assert_eq!(status()["state"], "configured");

    // Lorca's own later setting, then Lorca drops second/d from its picker.
    let later = fs::read_to_string(&cfg)
        .unwrap()
        .replacen('{', "{\n  \"theme\": \"light\",", 1);
    fs::write(&cfg, &later).unwrap();
    let created =
        serde_json::from_str::<Value>(&later).unwrap()["custom"]["custom:magpie"]["created_at"]
            .clone();
    fs::write(&settings, rules(json!(["first/a", "first/c"]))).unwrap();
    cli(h, &[&import[..], &["--overwrite"]].concat(), true);
    let stale = status();
    assert_eq!(stale["state"], "stale");
    assert_eq!(stale["refresh_required"], true);
    // The file is untouched until connect refreshes it.
    assert_eq!(fs::read_to_string(&cfg).unwrap(), later);
    cli(h, &["agent", "lorca", "connect", "--listen", &addr], true);
    assert_eq!(declared(), ["first/a", "first/c"]);
    let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(doc["theme"], "light");
    assert_eq!(doc["custom"]["custom:magpie"]["created_at"], created);
    assert_eq!(status()["state"], "configured");

    // An empty pick list keeps the models array, then disconnect keeps the setting.
    fs::write(&settings, rules(json!([]))).unwrap();
    cli(h, &[&import[..], &["--overwrite"]].concat(), true);
    assert_eq!(status()["state"], "stale");
    cli(h, &["agent", "lorca", "connect", "--listen", &addr], true);
    assert!(declared().is_empty());
    assert!(fs::read_to_string(&cfg).unwrap().contains("\"models\": []"));
    cli(h, &["agent", "lorca", "disconnect"], true);
    let left: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(left, json!({"theme": "light"}));
    drop(gw);
}
