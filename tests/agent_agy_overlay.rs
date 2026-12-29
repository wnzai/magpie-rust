use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};
fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", home)
        .env("APPDATA", home.join("Roaming"))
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
async fn upstream() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: axum::http::HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer synthetic");
            assert!(!headers.contains_key("x-goog-api-key"));
            assert_eq!(body["model"], "alpha");
            assert!(body["messages"].to_string().contains("overlay-ticket"));
            Json(json!({"id":"c1","object":"chat.completion","created":1,"model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":"receipt"},"finish_reason":"stop"}],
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
    let tail = cli(h, &["tail", "-n", "10", "--json"], true);
    tail.lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|row| row["agent"] == agent && row["client"] == client)
}

#[tokio::test]
async fn agy_overlay() {
    exercise("agy","4cc4187c7d61034d0e23055fa64e8e7a07efc888fcbd7ea97870dcad26c05c6b","sha512-HDRFC1yh+EnAuz3lirwcItvc4wHF24GCcQRb0dHI50xko1RazbA93IKGQsfngrCD6rl2ykVbqm24vM8BdAtQTg==").await;
}

#[tokio::test]
async fn meowcode_overlay() {
    exercise("meowcode","b2d187c415971773afec555a5976656495a7b732758b31ef46eb4b6a89ed1db5","sha512-LkpXiLHOYFbDQTTFqK4sp3J3fMX1FVA7gsdI8/SWbXrrN9XSN+ek1CQV8erESdnV5EEt9y1XEIGmoV8sucqw0g==").await;
}

async fn exercise(id: &str, pin: &str, sri: &str) {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = Path::new(&dist);
    assert!(dist.is_absolute());
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    unpack(h, dist, &format!("agent-{id}.tgz"), pin, sri);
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
    let agy = id == "agy";
    let dir = h.join(if agy {
        ".gemini/antigravity-cli"
    } else {
        "Roaming/MeowCode/agent"
    });
    let path = dir.join(if agy {
        "magpie-settings.json"
    } else {
        "magpie.json"
    });
    let base = dir.join("settings.json");
    let run = |verb, ok| {
        cli(
            h,
            &[
                "agent",
                id,
                verb,
                "--model",
                "demo/alpha",
                "--listen",
                &addr,
            ],
            ok,
        )
    };
    let status = || json_out(h, &["agent", id, "status"])["state"].clone();
    let disconnect = |ok| cli(h, &["agent", id, "disconnect"], ok);
    run("preview", true);
    assert!(!dir.exists());
    fs::create_dir_all(&dir).unwrap();
    let original = r#"{ "theme":"TEST_PRIVATE","providerId":"local","customModelsConfig":{"customModels":{"local":{"modelName":"mine","apiProvider":"vendor","extra":1},"magpie/obsolete":{"modelName":"old"}}} }
"#;
    fs::write(&base, original).unwrap();
    run("preview", true);
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(&base).unwrap(), original);
    run("connect", true);
    assert_eq!(status(), "configured");
    let first = fs::read_to_string(&path).unwrap();
    run("connect", true);
    assert_eq!(fs::read_to_string(&path).unwrap(), first);
    assert_eq!(fs::read_to_string(&base).unwrap(), original);
    let doc: Value = serde_json::from_str(&first).unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let root = format!("http://{addr}/agent/{id}");
    let req = if agy {
        assert_eq!(doc["model"], "magpie/demo/alpha");
        assert_eq!(doc["modelProvider"], "gemini");
        let models = &doc["customModelsConfig"]["customModels"];
        assert_eq!(
            models["local"],
            json!({"modelName":"mine","apiProvider":"vendor","extra":1})
        );
        assert!(models.get("magpie/obsolete").is_none());
        for model in ["demo/alpha", "demo/beta"] {
            assert_eq!(
                models[format!("magpie/{model}")],
                json!({"apiProvider":"API_PROVIDER_GOOGLE_GEMINI","modelName":model})
            );
        }
        http.post(format!("{root}/v1beta/models/demo/alpha:generateContent"))
            .header("x-goog-api-key", "magpie-agy")
            .json(&json!({"contents":[{"role":"user","parts":[{"text":"overlay-ticket"}]}]}))
    } else {
        assert_eq!(doc["providerId"], "magpie/demo/alpha");
        let key = doc["magpieKey"].as_str().unwrap();
        assert!(!key.is_empty());
        let providers = doc["providers"].as_array().unwrap();
        assert_eq!(providers.len(), 2);
        for model in ["demo/alpha", "demo/beta"] {
            let p = providers.iter().find(|p| p["model"] == model).unwrap();
            assert_eq!(p["id"], format!("magpie/{model}"));
            assert_eq!(p["name"], "Magpie");
            assert_eq!(p["baseUrl"], format!("{root}/v1"));
            assert_eq!(p["protocol"], "openai-chat-completions");
            assert_eq!(p["authStyle"], "none");
            assert_eq!(p["enabled"], true);
            assert_eq!(p["extraHeaders"]["Authorization"], format!("Bearer {key}"));
        }
        let p = providers
            .iter()
            .find(|p| p["id"] == doc["providerId"])
            .unwrap();
        http.post(format!(
            "{}/chat/completions",
            p["baseUrl"].as_str().unwrap()
        ))
        .header(
            "Authorization",
            p["extraHeaders"]["Authorization"].as_str().unwrap(),
        )
        .json(&json!({"model":p["model"],"messages":[{"role":"user","content":"overlay-ticket"}]}))
    };
    let reply: Value = req
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        if agy {
            &reply["candidates"][0]["content"]["parts"][0]["text"]
        } else {
            &reply["choices"][0]["message"]["content"]
        },
        "receipt"
    );
    assert!(attributed(
        h,
        id,
        if agy { "Antigravity CLI" } else { "MeowCode" }
    ));
    if agy {
        fs::write(
            &base,
            r#"{"customModelsConfig":{"customModels":{"new":{"modelName":"new"}}}}"#,
        )
        .unwrap();
        assert_eq!(status(), "stale");
        run("connect", true);
        assert_eq!(status(), "configured");
        fs::write(&base, original).unwrap();
        run("connect", true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let exe = h.join("agy");
            fs::write(
                &exe,
                r#"#!/bin/sh
printf '%s|%s|%s|%s|%s|%s' "$GEMINI_API_KEY" "$GOOGLE_GEMINI_BASE_URL" "$1" "$2" "$3" "$4"
"#,
            )
            .unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(
                cli(h, &["agent", "agy", "run"], true),
                format!(
                    "magpie-agy|{root}|--settings|{}|--model|magpie/demo/alpha",
                    path.display()
                )
            );
            assert_eq!(
                cli(h, &["agent", "agy", "run", "--", "remote-control"], true),
                "||remote-control|||"
            );
            cli(h, &["agent", "agy", "run", "--", "--settings=other"], false);
        }
    }
    let mut drift = doc.clone();
    drift["manual"] = json!(true);
    fs::write(&path, drift.to_string()).unwrap();
    assert_eq!(status(), "configured");
    drift[if agy { "model" } else { "providerId" }] = json!("manual");
    let edited = drift.to_string();
    fs::write(&path, &edited).unwrap();
    assert_eq!(status(), "conflict");
    disconnect(false);
    run("connect", false);
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    let mut updated = doc.clone();
    updated["manual"] = json!(true);
    fs::write(&path, updated.to_string()).unwrap();
    disconnect(true);
    assert_eq!(status(), "unmanaged");
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        json!({"manual":true})
    );
    assert_eq!(fs::read_to_string(&base).unwrap(), original);
    fs::write(&path, first).unwrap();
    run("connect", false);
    assert_eq!(status(), "unmanaged");
}
