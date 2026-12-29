//! Kilo Code, Wave, ChatCut and OpenFish adapters with the original packages
//! (MAGPIE_TEST_AGENT_DIST, a folder with agent-<id>.tgz archives)
//! and a real loopback gateway. A synthetic upstream stands in for the
//! provider. Each client is simulated from the file connect wrote, the way
//! it uses it: Kilo's openai-compatible provider lists models and chats at
//! options.baseURL; Wave posts to the mode's ai:endpoint. ChatCut and OpenFish use baseUrl. No client app is started.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const KILO_PIN: &str = "08060ea1697acfc4765f60891cedacfdf0d3905e03c9695c6597ee3deb769a74";
const KILO_SRI: &str = "sha512-F7Da9SFD90zAnRnEWbQmbzZWHc1UMU3/f3o4B/wPO83O5N3Uy/hryKrwZSxIXyqyuW/xF5Bo1Lxa/CgNgwbP0A==";
const WAVE_PIN: &str = "2ec74bf7806e382afedd0c84914c52f7fa221cddf4c5185514f3decf6fbeeb01";
const WAVE_SRI: &str = "sha512-SvDEO9LON2CBg2ky0kNcZmf5wNmJzlAX4vBeGyK7lhTI7sA6wmEdYjn25PuQg+ZK/R7BbxWXZHV5SZZ3MGsAHg==";

/// Kilo's global config with a comment, another provider and MCP servers.
const KILO_USER: &str = "{\n  // keep me\n  \"$schema\": \"https://app.kilo.ai/config.json\",\n  \"provider\": {\n    \"other\": {\"options\": {\"apiKey\": \"TEST_PRIVATE\"}}\n  },\n  \"mcp\": {\"fs\": {\"type\": \"local\", \"command\": [\"x\"]}},\n  \"model\": \"other/fast\"\n}\n";
/// Wave's AI modes with one of the user's own.
const WAVE_USER: &str =
    "{\n  \"local\": {\"display:name\": \"Local\", \"ai:apitoken\": \"TEST_PRIVATE\"}\n}\n";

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

fn json_out(home: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&cli(home, args, true)).unwrap()
}

fn unpack(h: &Path, dist: &Path, name: &str, pin: &str, sri: &str) -> std::path::PathBuf {
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = dist.join(name);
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
    let report = json_out(h, &args);
    assert_eq!(report["source"]["sha256"], pin);
    assert_eq!(report["source"]["review_only"], true);
    pkg
}

/// A synthetic OpenAI upstream that echoes a ticket and checks the
/// placeholder key never reaches it.
async fn upstream() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic");
            let text = body["messages"].to_string();
            let reply = if text.contains("KILO_TICKET") || text.contains("REEVE_TICKET") || text.contains("AEMEATH_TICKET") || text.contains("FINCH_TICKET") || text.contains("PROFILE_TICKET") {
                "Receipt-K"
            } else if text.contains("WAVE_TICKET") {
                "Receipt-W"
            } else {
                "no"
            };
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":reply},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":5,"completion_tokens":2,"total_tokens":7}}))
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

async fn gateway(h: &Path) -> (tokio::process::Child, String) {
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
    (gw, addr)
}

fn attributed(h: &Path, agent: &str, client: &str) -> bool {
    // The async ledger may still be flushing after the last response byte.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let tail = cli(h, &["tail", "-n", "10", "--json"], true);
        if tail
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| row["agent"] == agent && row["client"] == client)
        {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
}

fn parse(path: &Path) -> Value {
    // Kilo's file is JSONC; strip the one comment line this test writes.
    let text: String = fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn original_kilo_and_wave_packages_route_through_the_gateway() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = Path::new(&dist);
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let up = upstream().await;
    let provider = |models: &str| {
        let base = format!("http://{up}");
        let args = [
            "provider",
            "add",
            "demo",
            "--base-url",
            &base,
            "--api-key",
            "synthetic",
            "--models",
            models,
        ];
        cli(h, &args, true);
    };
    provider("alpha,beta");
    let kilo_pkg = unpack(h, dist, "agent-kilo.tgz", KILO_PIN, KILO_SRI);
    let wave_pkg = unpack(h, dist, "agent-wave.tgz", WAVE_PIN, WAVE_SRI);
    let (gw, addr) = gateway(h).await;
    let http = reqwest::Client::new();

    // Kilo: preview writes nothing, connect lists every gateway model.
    let kilo = h.join(".config/kilo/kilo.jsonc");
    fs::create_dir_all(kilo.parent().unwrap()).unwrap();
    fs::write(&kilo, KILO_USER).unwrap();
    let k = |verb: &str, model: &str| -> Value {
        json_out(
            h,
            &["agent", "kilo", verb, "--model", model, "--listen", &addr],
        )
    };
    assert_eq!(k("preview", "demo/alpha")["state"], "preview");
    assert_eq!(fs::read_to_string(&kilo).unwrap(), KILO_USER);
    cli(h, &["agent", "kilo", "connect", "--listen", &addr], false);
    k("connect", "demo/alpha");
    let doc = parse(&kilo);
    assert_eq!(doc["model"], "magpie/demo/alpha");
    assert_eq!(
        doc["provider"]["other"]["options"]["apiKey"],
        "TEST_PRIVATE"
    );
    let p = &doc["provider"]["magpie"];
    assert_eq!(p["npm"], "@ai-sdk/openai-compatible");
    let base = p["options"]["baseURL"].as_str().unwrap().to_owned();
    let key = p["options"]["apiKey"].as_str().unwrap().to_owned();
    assert_eq!(base, format!("http://{addr}/agent/kilo/v1"));
    assert_eq!(key, "magpie-kilo");
    assert!(fs::read_to_string(&kilo).unwrap().contains("// keep me"));
    assert_eq!(
        json_out(h, &["agent", "kilo", "status"])["state"],
        "configured"
    );

    // What Kilo does with it: list models, then chat with the picked one.
    let listed: Value = http
        .get(format!("{base}/models"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let served: Vec<&str> = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    let declared: Vec<&str> = p["models"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(served, declared);
    let model = doc["model"]
        .as_str()
        .unwrap()
        .strip_prefix("magpie/")
        .unwrap();
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(&key)
        .header("user-agent", "opencode/1.0 kilo")
        .json(&json!({"model": model, "messages":[{"role":"user","content":"KILO_TICKET"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-K");
    assert!(attributed(h, "kilo", "Kilo Code"));

    // Wave: one mode beside the user's.
    let wave = h.join(".config/waveterm/waveai.json");
    fs::create_dir_all(wave.parent().unwrap()).unwrap();
    fs::write(&wave, WAVE_USER).unwrap();
    let w = |verb: &str, model: &str| -> Value {
        json_out(
            h,
            &["agent", "wave", verb, "--model", model, "--listen", &addr],
        )
    };
    assert_eq!(w("preview", "demo/beta")["state"], "preview");
    assert_eq!(fs::read_to_string(&wave).unwrap(), WAVE_USER);
    w("connect", "demo/beta");
    let doc: Value = serde_json::from_str(&fs::read_to_string(&wave).unwrap()).unwrap();
    assert_eq!(doc["local"]["ai:apitoken"], "TEST_PRIVATE");
    let mode = &doc["magpie"];
    assert_eq!(mode["ai:apitype"], "openai-chat");
    let endpoint = mode["ai:endpoint"].as_str().unwrap();
    assert_eq!(
        endpoint,
        format!("http://{addr}/agent/wave/v1/chat/completions")
    );
    let reply: Value = http
        .post(endpoint)
        .bearer_auth(mode["ai:apitoken"].as_str().unwrap())
        .header("user-agent", "waveterm/0.12")
        .json(&json!({"model": mode["ai:model"], "stream": false,
                      "messages":[{"role":"user","content":"WAVE_TICKET"}]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-W");
    assert!(attributed(h, "wave", "Wave"));
    assert_eq!(
        json_out(h, &["agent", "wave", "status"])["state"],
        "configured"
    );

    // The catalog changes and the user edits elsewhere: stale, then refresh.
    let later = fs::read_to_string(&kilo).unwrap().replacen(
        "\"mcp\"",
        "\"theme\": \"dark\",\n  \"mcp\"",
        1,
    );
    fs::write(&kilo, &later).unwrap();
    provider("alpha,beta,gamma");
    assert_eq!(json_out(h, &["agent", "kilo", "status"])["state"], "stale");
    assert_eq!(fs::read_to_string(&kilo).unwrap(), later);
    assert_eq!(k("connect", "demo/gamma")["changed"], true);
    let doc = parse(&kilo);
    assert_eq!(doc["theme"], "dark");
    assert_eq!(doc["model"], "magpie/demo/gamma");
    assert_eq!(
        doc["provider"]["magpie"]["models"]
            .as_object()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        json_out(h, &["agent", "kilo", "status"])["state"],
        "configured"
    );
    assert_eq!(w("connect", "demo/gamma")["changed"], true);
    let doc: Value = serde_json::from_str(&fs::read_to_string(&wave).unwrap()).unwrap();
    assert_eq!(doc["magpie"]["ai:model"], "demo/gamma");

    // Disconnect works after the packages are gone and keeps later edits.
    fs::remove_dir_all(kilo_pkg).unwrap();
    fs::remove_dir_all(wave_pkg).unwrap();
    cli(h, &["agent", "kilo", "disconnect"], true);
    cli(h, &["agent", "wave", "disconnect"], true);
    assert_eq!(
        fs::read_to_string(&kilo).unwrap(),
        KILO_USER.replacen("\"mcp\"", "\"theme\": \"dark\",\n  \"mcp\"", 1)
    );
    assert_eq!(fs::read_to_string(&wave).unwrap(), WAVE_USER);
    assert_eq!(
        json_out(h, &["agent", "kilo", "status"])["state"],
        "unmanaged"
    );
    drop(gw);
}

/// Without the reviewed package, preview and connect write nothing.
#[test]
fn refuses_without_the_reviewed_package() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for agent in ["kilo", "wave", "chatcut", "openfish"] {
        for verb in ["preview", "connect"] {
            let args = [
                "agent",
                agent,
                verb,
                "--model",
                "demo/a",
                "--listen",
                "127.0.0.1:9",
            ];
            cli(h, &args, false);
        }
        assert!(
            !h.join(format!(".magpie-rust-{agent}.restore.json"))
                .exists()
        );
        cli(h, &["agent", agent, "disconnect"], true);
    }
    assert!(!h.join(".config/kilo").exists());
    assert!(!h.join(".config/waveterm").exists());
}

#[tokio::test]
async fn original_chatcut_and_openfish_packages() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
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
            "alpha,beta",
        ],
        true,
    );
    let (_gw, addr) = gateway(h).await;
    for (agent, label, file, pin, sri) in [
        (
            "chatcut",
            "ChatCut",
            ".config/chatcut/magpie.json",
            "f1795c192a09dcc300b28d9c66bccb06e9a49660ed8caffb04531bcc1b6cb7a5",
            "sha512-bXFeqZ/6GI8An4qei+V8OxggPJcPozZlQ0zTiFs4zesJGv64vDZRfG8sVNho4BPhkgssR8nJQ5YWdlhBVcBC8A==",
        ),
        (
            "openfish",
            "OpenFish",
            ".openfish/config.json",
            "d94a5933421592ed430e0016fd1c54a53b67064ff845d6102c2c4a75ca4172cf",
            "sha512-r4FsjDGDsyAQOH6oxy0CXYCVCUap16S81Jo/taLqUSSIpE0bJm+UF55KplgqXE9Fwc6JjAM6Ld/OPYsz1ZVPtQ==",
        ),
    ] {
        let pkg = unpack(h, Path::new(&dist), &format!("agent-{agent}.tgz"), pin, sri);
        let path = h.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let slot = format!("custom@{addr}");
        let original = json!({"extra":23,"provider":{"id":"custom","model":"prior","apiKey":"TEST_PRIVATE","headers":{"Authorization":"TEST_PRIVATE"},"activeProfile":"work","utilityProfile":"tools","keys":{&slot:"TEST_PRIVATE","other":"keep"}}});
        fs::write(&path, original.to_string()).unwrap();
        let bind = |verb: &str, m: &str, a: &str, ok| {
            cli(h, &["agent", agent, verb, "--model", m, "--listen", a], ok)
        };
        bind("connect", "demo/missing", &addr, false);
        bind("preview", "demo/alpha", &addr, true);
        assert_eq!(fs::read_to_string(&path).unwrap(), original.to_string());
        std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..3)
                .map(|_| scope.spawn(|| bind("connect", "demo/alpha", &addr, true)))
                .collect();
            for job in jobs {
                job.join().unwrap();
            }
        });
        assert_eq!(
            json_out(h, &["agent", agent, "status"])["state"],
            "configured"
        );
        let mut doc = parse(&path);
        let cfg = if agent == "openfish" {
            let p = &doc["provider"];
            for field in ["activeProfile", "utilityProfile", "headers"] {
                assert_eq!(p.get(field), Some(&Value::Null));
            }
            assert_eq!(p["keys"][&slot], p["apiKey"]);
            assert_eq!(p["keys"]["other"], "keep");
            assert_eq!(p["utilityModel"], "demo/alpha");
            p
        } else {
            assert_eq!(doc["version"], 1);
            assert!(doc.get("contextWindow").is_some());
            &doc
        };
        assert_eq!(cfg["model"], "demo/alpha");
        assert_eq!(cfg["baseUrl"], format!("http://{addr}/agent/{agent}/v1"));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let models: Value = client
            .get(format!("{}/models", cfg["baseUrl"].as_str().unwrap()))
            .bearer_auth(cfg["apiKey"].as_str().unwrap())
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            models["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["id"] == cfg["model"])
        );
        let reply: Value = client
            .post(format!(
                "{}/chat/completions",
                cfg["baseUrl"].as_str().unwrap()
            ))
            .bearer_auth(cfg["apiKey"].as_str().unwrap())
            .json(
                &json!({"model":cfg["model"],"messages":[{"role":"user","content":"WAVE_TICKET"}]}),
            )
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-W");
        assert!(attributed(h, agent, label));
        let replace_models = |models: &str| {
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
                    models,
                ],
                true,
            );
        };
        replace_models("beta");
        let stale = json_out(h, &["agent", agent, "status"]);
        assert_eq!(stale["state"], "stale");
        assert_eq!(stale["model_missing"], true);
        replace_models("alpha,beta");
        let connected = doc.clone();
        if agent == "openfish" {
            doc["provider"]["headers"] = json!({"x":"changed"});
        } else {
            doc["model"] = json!("mine");
        }
        fs::write(&path, doc.to_string()).unwrap();
        assert_eq!(
            json_out(h, &["agent", agent, "status"])["state"],
            "conflict"
        );
        bind("connect", "demo/beta", &addr, false);
        cli(h, &["agent", agent, "disconnect"], false);
        assert_eq!(parse(&path), doc);
        fs::write(&path, connected.to_string()).unwrap();
        bind("connect", "demo/beta", "[::1]:80", true);
        let mut changed = parse(&path);
        if agent == "openfish" {
            assert_eq!(changed["provider"]["keys"][&slot], "TEST_PRIVATE");
            assert_eq!(
                changed["provider"]["keys"]["custom@[::1]"],
                "magpie-openfish"
            );
            assert_eq!(changed["provider"]["utilityModel"], "demo/beta");
        } else {
            assert_eq!(changed["model"], "demo/beta");
        }
        changed["extra"] = json!(42);
        fs::write(&path, changed.to_string()).unwrap();
        fs::write(
            pkg.join(format!("{agent}.agent.js")),
            "throw new Error('tampered')",
        )
        .unwrap();
        bind("connect", "demo/alpha", &addr, false);
        assert_eq!(parse(&path), changed);
        fs::remove_dir_all(pkg).unwrap();
        cli(h, &["agent", agent, "disconnect"], true);
        let mut expected = original;
        expected["extra"] = json!(42);
        assert_eq!(parse(&path), expected);
    }
}

#[test]
fn openfish_refuses_an_unrelated_home_before_writing() {
    let h = tempfile::tempdir().unwrap();
    for dir in ["", "TEST_PRIVATE"] {
        for action in ["connect", "preview", "status", "disconnect"] {
            let mut c = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            c.env_clear()
                .env("HOME", h.path())
                .env("OPENFISH_HOME", dir)
                .current_dir(h.path())
                .arg("--home")
                .arg(h.path())
                .args(["agent", "openfish", action]);
            if matches!(action, "connect" | "preview") {
                c.args(["--model", "demo/alpha"]);
            }
            let result = c.output().unwrap();
            let err = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success()
                    && err.contains("OPENFISH_HOME")
                    && !err.contains("TEST_PRIVATE"),
                "{err}"
            );
            assert!(!h.path().join(".openfish").exists());
        }
    }
}

#[tokio::test]
async fn original_reeve_loopback() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    unpack(
        h,
        Path::new(&dist),
        "agent-reeve.tgz",
        "2ae1a1d3fbb09c05816362518f57d40ad5a13d3b3c64e9717a17765bca295444",
        "sha512-/KwRQtPaMu1HhgGElYEeGRNF2XRwDNxKZmTshPBR9MqGlcZMuZTYCvnE5YGnuwRKTjyI5DFbosvlh4fYbEXrYw==",
    );
    let up = upstream().await;
    let provider = |models: &str| {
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
                models,
            ],
            true,
        )
    };
    provider("alpha,beta");
    cli(
        h,
        &[
            "price",
            "set",
            "demo/alpha",
            "--input",
            "0.3",
            "--output",
            "1.2",
        ],
        true,
    );
    let (_gw, addr) = gateway(h).await;
    let path = h.join(".config/reeve/models.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let run = |verb, model, ok| {
        cli(
            h,
            &["agent", "reeve", verb, "--model", model, "--listen", &addr],
            ok,
        )
    };
    let original = r#"{"defaultModel":"own", "models":{"own": {"source":"reeve","id":"own","apiKey":"TEST_PRIVATE"},"other":{"id":"other"}}}"#;
    for bad in [
        original.replace("own", "demo/alpha"),
        original.replace("other", "demo/beta"),
    ] {
        fs::write(&path, &bad).unwrap();
        run("preview", "demo/alpha", false);
        run("connect", "demo/alpha", false);
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
    fs::write(&path, original).unwrap();
    run("preview", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    run("connect", "demo/alpha", true);
    let first = fs::read_to_string(&path).unwrap();
    run("connect", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(doc["models"]["demo/alpha"]["inputPrice"], 0.3);
    assert_eq!(doc["models"]["demo/beta"]["provider"], "openai-compatible");
    let base = doc["gateway"]["baseUrl"].as_str().unwrap();
    assert_eq!(base, format!("http://{addr}/agent/reeve/v1"));
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = json!({
        "model":doc["defaultModel"],
        "messages":[{"role":"user","content":"REEVE_TICKET"}]
    });
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(doc["gateway"]["apiKey"].as_str().unwrap())
        .json(&request)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-K");
    assert!(attributed(h, "reeve", "Reeve"));
    let add = |s: &str| s.replace(r#""own": {"#, r#""added":{"id":"added"},"own": {"#);
    fs::write(&path, add(&first)).unwrap();
    provider("beta,gamma");
    assert_eq!(json_out(h, &["agent", "reeve", "status"])["state"], "stale");
    let collision = add(&first).replace("added", "demo/gamma");
    fs::write(&path, &collision).unwrap();
    run("preview", "demo/beta", false);
    run("connect", "demo/beta", false);
    assert_eq!(fs::read_to_string(&path).unwrap(), collision);
    fs::write(&path, add(&first)).unwrap();
    run("connect", "demo/beta", true);
    let refreshed = fs::read_to_string(&path).unwrap();
    assert!(!refreshed.contains("demo/alpha"));
    assert!(refreshed.contains("demo/gamma"));
    let changed = refreshed.replace("openai-compatible", "manual");
    fs::write(&path, &changed).unwrap();
    assert_eq!(
        json_out(h, &["agent", "reeve", "status"])["state"],
        "conflict"
    );
    cli(h, &["agent", "reeve", "disconnect"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    fs::write(&path, refreshed).unwrap();
    cli(h, &["agent", "reeve", "disconnect"], true);
    assert_eq!(fs::read_to_string(path).unwrap(), add(original));
}

fn set_agent_caps(home: &Path, models: &[&str]) {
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
async fn original_finch_loopback() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    unpack(
        h,
        Path::new(&dist),
        "agent-finch.tgz",
        "7c02ab739a4f80656e8278d24ccc0cc1be828e81563c85cc4f74cc420114730f",
        "sha512-pUPsNtveaFCHzrnjKNhHLRCaSJQlNy5317EL9t0Qu4gomAhQ2CONGrUeq576rmh6MZ/ufXb5F7RO5qclY21Fnw==",
    );
    let up = upstream().await;
    let provider = |models: &str| {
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
                models,
            ],
            true,
        )
    };
    provider("alpha,beta");
    set_agent_caps(h, &["alpha", "beta"]);
    let (_gw, addr) = gateway(h).await;
    let path = h.join(".finch/config/integrations/magpie.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let run = |verb, model, ok| {
        cli(
            h,
            &["agent", "finch", verb, "--model", model, "--listen", &addr],
            ok,
        )
    };
    let original = r#"{"other":"TEST_PRIVATE"}"#;
    fs::write(&path, original).unwrap();
    run("preview", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    run("connect", "demo/alpha", true);
    let first = fs::read_to_string(&path).unwrap();
    run("connect", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(doc["models"][0]["contextLength"], 100000);
    assert_eq!(doc["models"][0]["defaultReasoningEffort"], "high");
    let base = doc["baseUrl"].as_str().unwrap();
    assert_eq!(base, format!("http://{addr}/agent/finch/v1"));
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = json!({
        "model":doc["defaultModel"],
        "messages":[{"role":"user","content":"FINCH_TICKET"}]
    });
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(doc["apiKey"].as_str().unwrap())
        .json(&request)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-K");
    assert!(attributed(h, "finch", "Finch"));

    provider("beta,gamma");
    set_agent_caps(h, &["beta", "gamma"]);
    assert_eq!(json_out(h, &["agent", "finch", "status"])["state"], "stale");
    run("connect", "demo/beta", true);
    let next = fs::read_to_string(&path).unwrap();
    assert!(!next.contains("demo/alpha") && next.contains("demo/gamma"));
    let changed = next.replace("demo/beta", "manual");
    fs::write(&path, &changed).unwrap();
    cli(h, &["agent", "finch", "disconnect"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    fs::write(&path, next).unwrap();
    cli(h, &["agent", "finch", "disconnect"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[tokio::test]
async fn original_aemeath_loopback() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    unpack(
        h,
        Path::new(&dist),
        "agent-aemeath.tgz",
        "8e84fb264ea01b8cb4f2f007b83c911c0f5406ba5e2f833224719303df32fd50",
        "sha512-647n+Nzh1bJDJYl0MhxmdJOm2UZlYfN5SDVFDmQtzGWHePMQRhGeBC/67H+Ha0sacdLuzhjMdMwSMiZ7cQuwuw==",
    );
    let up = upstream().await;
    let provider = |models: &str| {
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
                models,
            ],
            true,
        )
    };
    provider("alpha,beta");
    set_agent_caps(h, &["alpha", "beta"]);
    let (_gw, addr) = gateway(h).await;
    let path = h.join(".agents/aemeath.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let run = |verb, model, ok| {
        cli(
            h,
            &[
                "agent", "aemeath", verb, "--model", model, "--listen", &addr,
            ],
            ok,
        )
    };
    let original = r#"{"api":{"user_agent":"TEST_PRIVATE"},"models":{"default":"local","providers":{"Magpie":{"extra":5,"driver":"local"}}}}"#;
    fs::write(&path, original).unwrap();
    run("preview", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    run("connect", "demo/alpha", true);
    let first = fs::read_to_string(&path).unwrap();
    run("connect", "demo/alpha", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    let doc: Value = serde_json::from_str(&first).unwrap();
    assert_eq!(
        doc["models"]["providers"]["Magpie"]["models"][0]["reasoning_effort"],
        "high"
    );
    assert_eq!(doc["models"]["providers"]["Magpie"]["extra"], 5);
    let base = doc["models"]["providers"]["Magpie"]["baseUrl"]
        .as_str()
        .unwrap();
    assert_eq!(base, format!("http://{addr}/agent/aemeath/v1"));
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let request = json!({
        "model":doc["models"]["default"].as_str().unwrap().strip_prefix("Magpie/").unwrap(),
        "messages":[{"role":"user","content":"AEMEATH_TICKET"}]
    });
    let reply: Value = http
        .post(format!("{base}/chat/completions"))
        .bearer_auth(
            doc["models"]["providers"]["Magpie"]["apiKey"]
                .as_str()
                .unwrap(),
        )
        .json(&request)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-K");
    assert!(attributed(h, "aemeath", "Aemeath"));

    provider("beta,gamma");
    set_agent_caps(h, &["beta", "gamma"]);
    assert_eq!(
        json_out(h, &["agent", "aemeath", "status"])["state"],
        "stale"
    );
    run("connect", "demo/beta", true);
    let next = fs::read_to_string(&path).unwrap();
    assert!(!next.contains("demo/alpha") && next.contains("demo/gamma"));
    let changed = next.replace("demo/beta", "manual");
    fs::write(&path, &changed).unwrap();
    cli(h, &["agent", "aemeath", "disconnect"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    fs::write(&path, next).unwrap();
    cli(h, &["agent", "aemeath", "disconnect"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
}

#[tokio::test]
async fn freehand_and_best_agent_restore_profiles_and_local_keys() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let upstream_addr = upstream().await;
    for (agent, client, client_file, pin, sri) in [
        (
            "freehand",
            "FreeHand",
            ".freehand/config.json",
            "e544f55604f7da3e5dc3b93c20b8572684c0f803b679b012ad8c850cc3ce1ea1",
            "sha512-Xdc26IQSzyn5KmlgKLqdlh+nalsRvyDShTKKGB3THiOJdSynmWd7hgSbPGHrNOrMAe5TQazT2j7m30ZkPLzf8w==",
        ),
        (
            "best-agent",
            "Best Agent",
            ".best-agent/provider.json",
            "1706926a7348e67bdbeb0904b74d58fe8c777fa4a0f82b830bca4a0e67deb1ee",
            "sha512-qsvOV3iy1snwF0xzLFGhtlouTN1grUZzFn0058EE/j6gTLB97yjyD+xgwpN0R6qk6G2CwxTmVXFExsdWHhFa2w==",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let pkg = unpack(h, Path::new(&dist), &format!("agent-{agent}.tgz"), pin, sri);
        let original = if agent == "freehand" {
            json!({"model":"vendor/old","gateway":{"api_base":"https://old.invalid/v1","api_key_env":"OLD_KEY","nested":{"keep":true}},"connections":{"work":{"name":"work","config":{"model":"work/old"}}},"mcp_servers":{"keep":{"command":"local"}},"user_added":{"after":false}})
        } else {
            json!({"kind":"anthropic","providerId":"old","baseURL":"https://old.invalid/v1","apiKey":"TEST_PRIVATE","compatibilityMode":"old","credentialRef":"old-ref","keychainRef":"old-key","transportProfile":"old","accountId":"old","reasoningEffort":"low","maxPromptTokens":100,"contextWindowTokens":200,"maxOutputTokens":50,"user_added":{"after":false}})
        };
        let cfg = h.join(client_file);
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        fs::write(&cfg, serde_json::to_vec_pretty(&original).unwrap()).unwrap();

        cli(
            h,
            &[
                "provider",
                "add",
                "demo",
                "--base-url",
                &format!("http://{upstream_addr}"),
                "--api-key",
                "synthetic",
                "--models",
                "alpha,beta",
            ],
            true,
        );
        let (_gw, addr) = gateway(h).await;
        let bind = |verb, model| {
            json_out(
                h,
                &["agent", agent, verb, "--model", model, "--listen", &addr],
            )
        };
        bind("preview", "demo/alpha");
        assert_eq!(
            fs::read(&cfg).unwrap(),
            serde_json::to_vec_pretty(&original).unwrap()
        );
        bind("connect", "demo/alpha");
        bind("connect", "demo/beta");
        let mut doc = parse(&cfg);
        assert_eq!(doc["model"], "demo/beta");
        let base = if agent == "freehand" {
            assert_eq!(doc["connections"]["magpie"]["config"]["model"], "demo/beta");
            assert_eq!(doc["connections"]["work"], original["connections"]["work"]);
            assert_eq!(doc["gateway"]["api_key_env"], "MAGPIE_GATEWAY_KEY");
            &doc["gateway"]["api_base"]
        } else {
            assert_eq!(doc["apiKey"], "magpie-best-agent");
            assert_eq!(doc["credentialRef"], Value::Null);
            &doc["baseURL"]
        };
        assert_eq!(base, &format!("http://{addr}/agent/{agent}/v1"));
        let reply:Value=reqwest::Client::builder().no_proxy().build().unwrap()
            .post(format!("{}/chat/completions",base.as_str().unwrap()))
            .bearer_auth(format!("magpie-{agent}"))
            .json(&json!({"model":doc["model"],"messages":[{"role":"user","content":"PROFILE_TICKET"}]}))
            .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
        assert_eq!(reply["choices"][0]["message"]["content"], "Receipt-K");
        assert!(attributed(h, agent, client), "{agent}");
        doc["user_added"]["after"] = json!(true);
        let changed = doc.to_string().replace("demo/beta", "user/model");
        fs::write(&cfg, &changed).unwrap();
        cli(h, &["agent", agent, "disconnect"], false);
        assert_eq!(fs::read_to_string(&cfg).unwrap(), changed);
        fs::write(&cfg, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        assert_eq!(
            json_out(h, &["agent", agent, "status"])["state"],
            "configured"
        );
        fs::remove_dir_all(pkg).unwrap();
        cli(h, &["agent", agent, "disconnect"], true);
        let mut expected = original;
        expected["user_added"]["after"] = json!(true);
        assert_eq!(parse(&cfg), expected);
    }
}

#[tokio::test]
async fn original_deepzora_and_reasonix_desktop_loopback() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_DESKTOP_TOML_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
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
            "alpha,beta",
        ],
        true,
    );
    let (_gateway, addr) = gateway(h).await;
    for (agent, label, folder, version, pin, sri) in [
        (
            "deepzora",
            "Deepzora",
            ".deepzora",
            "0.2.1",
            "3adf792606c6e89867e542047750c8a6570e50000625af6e4d75e28f425b08d6",
            "sha512-Isck70EV9eYXqkXxYQMiFSp1QrIZBTjOWOB0kZOpsaUyfO1YfFsvKf0Xc+y7U6rTtC8llqbg4ol0giE7atOaFg==",
        ),
        (
            "reasonix-desktop",
            "Reasonix Desktop",
            ".reasonix",
            "0.1.1",
            "1b72318885e21f19c7c9daa15d9970dcc75c40ed238d543882b08c71a8218c11",
            "sha512-ZVCuI8UBdnI95ZLOpCuPyrK+wGoZ0kaEur+VT41HneJJ4NmFKgZJyp8EuorDsWvziuY5JfwYDWYzTufRsRsX1g==",
        ),
    ] {
        let pkg = h.join(".config/magpie-rust/plugin-packages").join(pin);
        fs::create_dir_all(pkg.parent().unwrap()).unwrap();
        let archive =
            Path::new(&dist).join(format!("magpie-community-agent-{agent}-{version}.tgz"));
        let report = json_out(
            h,
            &[
                "plugin",
                "host",
                "unpack",
                archive.to_str().unwrap(),
                "--integrity",
                sri,
                "--dir",
                pkg.to_str().unwrap(),
                "--json",
            ],
        );
        assert_eq!(report["source"]["sha256"], pin);
        assert_eq!(report["source"]["version"], version);
        let path = h.join(folder).join("config.toml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "# local\ndefault_model = 'old/a' # selection\n[desktop]\nprovider_access = ['old'] # allow\n[[providers]]\nname = 'old'\nmodels = ['a','b'] # keep\n";
        fs::write(&path, original).unwrap();
        let override_key = if agent == "deepzora" {
            "DEEPZORA_HOME"
        } else {
            "REASONIX_HOME"
        };
        let mismatched = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .env("HOME", h)
            .env(override_key, h.join("elsewhere"))
            .arg("--home")
            .arg(h)
            .args([
                "agent",
                agent,
                "connect",
                "--model",
                "demo/alpha",
                "--listen",
                &addr,
            ])
            .output()
            .unwrap();
        assert!(!mismatched.status.success());
        assert!(String::from_utf8_lossy(&mismatched.stderr).contains(override_key));
        let bind = |verb: &str, model: &str, ok| {
            cli(
                h,
                &["agent", agent, verb, "--listen", &addr, "--model", model],
                ok,
            )
        };
        bind("preview", "demo/alpha", true);
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        bind("connect", "demo/alpha", true);
        assert_eq!(
            json_out(h, &["agent", agent, "status"])["state"],
            "configured"
        );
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
                "beta",
            ],
            true,
        );
        assert_eq!(
            json_out(h, &["agent", agent, "status"])["model_missing"],
            true
        );
        bind("connect", "demo/alpha", false);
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
                "alpha,beta",
            ],
            true,
        );
        let wired = fs::read_to_string(&path).unwrap();
        let doc = wired.parse::<toml_edit::DocumentMut>().unwrap();
        assert_eq!(
            doc["default_model"].as_str(),
            Some("magpie-agent/demo/alpha")
        );
        assert_eq!(
            doc["desktop"]["provider_access"][1].as_str(),
            Some("magpie-agent")
        );
        let provider = &doc["providers"][1];
        assert!(provider.get("api_key").is_none() && provider.get("api_key_env").is_none());
        assert!(wired.contains("models = ['a','b'] # keep"));
        assert!(wired.contains("# selection") && wired.contains("# allow"));
        assert!(!h.join(folder).join("magpie-agent.json").exists());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let request = json!({"model":provider["default"].as_str().unwrap(),"messages":[{"role":"user","content":"WAVE_TICKET"}]});
        let reply: Value = client
            .post(format!(
                "{}/chat/completions",
                provider["base_url"].as_str().unwrap()
            ))
            .json(&request)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            reply["choices"][0]["message"]["content"], "Receipt-W",
            "{reply}"
        );
        assert!(attributed(h, agent, label));
        let drift = wired.replace("kind = \"openai\"", "kind = \"other\"");
        fs::write(&path, &drift).unwrap();
        bind("connect", "demo/beta", false);
        cli(h, &["agent", agent, "disconnect"], false);
        assert_eq!(fs::read_to_string(&path).unwrap(), drift);
        fs::write(&path, &wired).unwrap();
        bind("connect", "demo/beta", true);
        fs::write(pkg.join("index.mjs"), "changed").unwrap();
        bind("connect", "demo/alpha", false);
        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("# keep", "# still mine");
        fs::write(&path, changed).unwrap();
        cli(h, &["agent", agent, "disconnect"], true);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            original.replace("# keep", "# still mine")
        );
    }
}
