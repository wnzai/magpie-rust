//! Native Zycode configuration against the published community archive.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const PIN: &str = "7b9b141c03f513e321b823f84360351619293e0ca4d156d2175fc90b2636daad";
const SRI: &str = "sha512-mZWKtIl8wE6bERGpLMuhmwiW9jyJQHvNqJYZSgt3pJzKPaKreLNQOgxyRIcdfOV6Zay5Ptzqkzh3jKuZerjbXg==";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    command
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("APPDATA", home.join("Roaming"))
        .env("PATH", home);
    if home.join("custom").exists() {
        command
            .env("ZYCODE_HOME", " ~/custom ")
            .env("PI_HOME", "~/old");
    } else if home.join("old").exists() {
        command.env("ZYCODE_HOME", " ").env("PI_HOME", "~/old");
    }
    let out = command.arg("--home").arg(home).args(args).output().unwrap();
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
async fn native_zycode_round_trip() {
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
    unpack(h, dist, "agent-zycode.tgz", PIN, SRI);
    let (_gateway, addr) = gateway(h).await;
    let args = |verb| {
        [
            "agent",
            "zycode",
            verb,
            "--model",
            "demo/alpha",
            "--listen",
            &addr[..],
        ]
    };
    let status = ["agent", "zycode", "status"];
    let disconnect = ["agent", "zycode", "disconnect"];
    let default = h.join(".zycode");
    cli(h, &args("preview"), false);
    cli(h, &args("connect"), false);
    assert!(!default.exists());
    let legacy = h.join(".pi-python");
    fs::create_dir(&legacy).unwrap();
    let config = legacy.join("agent.toml");
    let env = legacy.join("local.env");
    let original = "# personal settings
[model]
id = 'local'
temperature = 0.4
";
    let keys = "OTHER=TEST_PRIVATE
export MAGPIE_ZYCODE_API_KEY='previous'
";
    fs::write(&config, original).unwrap();
    fs::write(&env, keys).unwrap();
    cli(h, &args("preview"), false);
    cli(h, &args("connect"), false);
    assert_eq!(fs::read_to_string(&env).unwrap(), keys);
    let keys = "OTHER=TEST_PRIVATE\n";
    fs::write(&env, keys).unwrap();
    assert_eq!(json_out(h, &args("preview"))["state"], "preview");
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    assert_eq!(fs::read_to_string(&env).unwrap(), keys);
    assert_eq!(json_out(h, &args("connect"))["state"], "configured");
    assert!(!default.exists());
    assert_eq!(json_out(h, &status)["state"], "configured");
    assert_eq!(json_out(h, &args("connect"))["changed"], false);
    let backup = h.join(".magpie-rust-zycode.restore.json");
    assert!(
        !fs::read_to_string(&backup)
            .unwrap()
            .contains("TEST_PRIVATE")
    );
    let first = fs::read_to_string(&config).unwrap();
    let doc = first.parse::<toml_edit::DocumentMut>().unwrap();
    let model = &doc["model"];
    assert_eq!(model["provider"].as_str(), Some("openai"));
    assert_eq!(model["temperature"].as_float(), Some(0.4));
    assert_eq!(model["api_key_env"].as_str(), Some("MAGPIE_ZYCODE_API_KEY"));
    let url = model["base_url"].as_str().unwrap();
    assert_eq!(url, format!("http://{addr}/agent/zycode/v1"));
    let id = model["id"].as_str().unwrap();
    assert_eq!(id, "demo/alpha");
    let connected = fs::read_to_string(&env).unwrap();
    assert!(connected.contains("OTHER=TEST_PRIVATE"));
    let key = connected
        .lines()
        .find_map(|line| line.strip_prefix("MAGPIE_ZYCODE_API_KEY="))
        .unwrap();
    assert_eq!(key, "magpie-zycode");
    let reply: Value = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("{url}/chat/completions"))
        .bearer_auth(key)
        .json(&json!({"model":id,"messages":[{"role":"user","content":"zycode-ticket"}]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        reply["choices"][0]["message"]["content"],
        "native-chat-receipt"
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        while !attributed(h, "zycode", "zycode") {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();

    // A new home appearing must not move the old recovery record.
    fs::create_dir(&default).unwrap();
    for op in [
        &args("preview")[..],
        &args("connect")[..],
        &status[..],
        &disconnect[..],
    ] {
        cli(h, op, false);
    }
    assert!(!default.join("agent.toml").exists());
    assert_eq!(fs::read_to_string(&config).unwrap(), first);
    fs::remove_dir(&default).unwrap();
    let moved = [
        "agent",
        "zycode",
        "connect",
        "--model",
        "demo/alpha",
        "--listen",
        "127.0.0.1:9012",
    ];
    cli(h, &moved, true);
    assert!(
        fs::read_to_string(&config)
            .unwrap()
            .contains(":9012/agent/zycode")
    );
    assert_eq!(fs::read_to_string(&env).unwrap(), connected);
    cli(h, &args("connect"), true);
    assert_eq!(fs::read_to_string(&config).unwrap(), first);

    let edited = first.replace(url, "http://manual.invalid");
    fs::write(&config, &edited).unwrap();
    assert_eq!(json_out(h, &status)["state"], "conflict");
    cli(h, &disconnect, false);
    assert_eq!(fs::read_to_string(&config).unwrap(), edited);
    assert_eq!(fs::read_to_string(&env).unwrap(), connected);
    fs::write(&config, format!("{first}\n[ui]\ntheme = 'dark'\n")).unwrap();
    fs::write(&env, format!("{connected}EXTRA=yes\n")).unwrap();
    fs::remove_dir_all(h.join(".config/magpie-rust/plugin-packages").join(PIN)).unwrap();
    assert_eq!(json_out(h, &disconnect)["state"], "disconnected");
    let restored = fs::read_to_string(&config)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert_eq!(restored["model"]["id"].as_str(), Some("local"));
    assert_eq!(restored["model"].as_table().unwrap().len(), 2);
    assert_eq!(restored["model"]["temperature"].as_float(), Some(0.4));
    assert_eq!(restored["ui"]["theme"].as_str(), Some("dark"));
    assert_eq!(
        fs::read_to_string(&env).unwrap(),
        format!("{keys}EXTRA=yes\n")
    );

    unpack(h, dist, "agent-zycode.tgz", PIN, SRI);
    for name in [".zycode", "old", "custom"] {
        let dir = h.join(name);
        fs::create_dir(&dir).unwrap();
        assert_eq!(json_out(h, &args("connect"))["state"], "configured");
        assert!(dir.join("agent.toml").is_file());
        assert!(dir.join("local.env").is_file());
        assert_eq!(json_out(h, &disconnect)["state"], "disconnected");
        assert!(!dir.join("agent.toml").exists());
        assert!(!dir.join("local.env").exists());
    }
}
