//! Original PiG and Pine archives, static JS contracts and a loopback Responses server.
//! Set MAGPIE_TEST_AGENT_DIST to the directory containing agent-{pig,pine}.tgz.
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

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

async fn upstream() -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app=Router::new().route("/v1/responses",post(|headers:axum::http::HeaderMap,Json(body):Json<Value>|async move{
assert_eq!(headers["authorization"],"Bearer synthetic");
assert!(matches!(body["model"].as_str(),Some("alpha"|"beta")));
Json(json!({"object":"response","id":"resp_1","status":"completed","model":body["model"],
"output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":body["input"]}]}],
"usage":{"input_tokens":4,"output_tokens":2,"total_tokens":6}}))
}));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    addr
}

#[tokio::test]
async fn original_pig() {
    exercise("pig").await;
}

#[tokio::test]
async fn original_pine() {
    exercise("pine").await;
}

async fn exercise(agent: &str) {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = Path::new(&dist);
    let up = upstream().await;
    let (client, dir, start, pin, sri) = match agent {
        "pig" => (
            "PiG",
            ".pig/agent",
            "settings.json",
            "313b0e2e4151f3029a8cd56d47b04f4cab4a975cc7d965341bbcd5a00fdbbe51",
            PIG_SRI,
        ),
        "pine" => (
            "Pine",
            ".pine",
            "pine.json",
            "810a3d9badc2bfd353727660756e63826ab3d62ad66a56519f22d6886ac2517d",
            "sha512-av5gbADhUi73Y/10y7PC+cmIJM7OVS+gKVaoNL9o/+zqpDeCr+sYEmcAmYnsmlfuYK3qB9WpEzWMWe6Gsy4PJw==",
        ),
        _ => unreachable!(),
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    cli(
        h,
        &[
            "provider",
            "add",
            "demo",
            "--protocol",
            "openai-responses",
            "--base-url",
            &format!("http://{up}"),
            "--api-key",
            "synthetic",
            "--models",
            "alpha,beta",
        ],
        true,
    );
    unpack(h, dist, &format!("agent-{agent}.tgz"), pin, sri);
    let (_gw, addr) = gateway(h).await;
    let models = h.join(dir).join("models.json");
    let startup = h.join(dir).join(start);
    let backup = h.join(format!(".magpie-rust-{agent}.restore.json"));
    let args = |verb, model| ["agent", agent, verb, "--model", model, "--listen", &addr];
    let status = || json_out(h, &["agent", agent, "status"])["state"].clone();
    let disconnect = ["agent", agent, "disconnect"];
    assert_eq!(status(), "unmanaged");
    assert_eq!(
        json_out(h, &args("preview", "demo/beta"))["state"],
        "preview"
    );
    assert!(!models.exists() && !startup.exists() && !backup.exists());
    fs::create_dir_all(models.parent().unwrap()).unwrap();
    let original = r#"{"providers":{"local":{"apiKey":"TEST_PRIVATE"}}}"#;
    let prefs = if agent == "pig" {
        r#"{"defaultProvider":"local","defaultModel":"old","theme":"dark"}"#
    } else {
        r#"{"defaults":{"model":"local/old","theme":"dark"}}"#
    };
    fs::write(&models, original).unwrap();
    fs::write(&startup, prefs).unwrap();
    cli(h, &args("connect", "demo/missing"), false);
    json_out(h, &args("preview", "demo/beta"));
    assert_eq!(fs::read_to_string(&models).unwrap(), original);
    assert_eq!(fs::read_to_string(&startup).unwrap(), prefs);
    assert!(!backup.exists());
    std::thread::scope(|scope| {
        let first = scope.spawn(|| json_out(h, &args("connect", "demo/alpha")));
        json_out(h, &args("connect", "demo/beta"));
        first.join().unwrap();
    });
    assert_eq!(status(), "configured");
    let doc = read(&models);
    assert_eq!(doc["providers"]["local"]["apiKey"], "TEST_PRIVATE");
    let p = &doc["providers"]["magpie"];
    assert_eq!(p["name"], "Magpie");
    assert_eq!(p["api"], "openai-responses");
    assert_eq!(p["apiKey"], format!("magpie-{agent}"));
    let base = p["baseUrl"].as_str().unwrap();
    assert_eq!(base, format!("http://{addr}/agent/{agent}/v1"));
    let key = p["apiKey"].as_str().unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let list: Value = http
        .get(format!("{base}/models"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let ids = |items: &Value| {
        items
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&p["models"]), ids(&list["data"]));
    assert_eq!(
        ids(&p["models"]),
        vec![json!("demo/alpha"), json!("demo/beta")]
    );
    for m in p["models"].as_array().unwrap() {
        assert_eq!(m["input"], json!(["text"]));
        assert_eq!(m["reasoning"], false);
        assert!(m["name"].as_str().is_some_and(|s| !s.is_empty()));
    }
    let selected = |prefs: &Value| {
        if agent == "pig" {
            assert_eq!(prefs["defaultProvider"], "magpie");
            assert_eq!(prefs["theme"], "dark");
            prefs["defaultModel"].as_str().unwrap().to_owned()
        } else {
            assert_eq!(prefs["defaults"]["theme"], "dark");
            prefs["defaults"]["model"]
                .as_str()
                .unwrap()
                .strip_prefix("magpie/")
                .unwrap()
                .to_owned()
        }
    };
    assert!(ids(&p["models"]).contains(&json!(selected(&read(&startup)))));
    json_out(h, &args("connect", "demo/beta"));
    let model = selected(&read(&startup));
    assert_eq!(model, "demo/beta");
    let reply: Value = http
        .post(format!("{base}/responses"))
        .bearer_auth(key)
        .json(&json!({"model":model,"input":agent,"stream":false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["output"][0]["content"][0]["text"], agent);
    assert!(attributed(h, agent, client), "{agent}");
    let applied = fs::read_to_string(&startup).unwrap();
    fs::write(&startup, applied.replace("demo/beta", "local/edited")).unwrap();
    let snapshot = || [&models, &startup, &backup].map(|path| fs::read(path).unwrap());
    let before = snapshot();
    assert_eq!(status(), "conflict");
    for command in [&args("connect", "demo/alpha")[..], &disconnect[..]] {
        cli(h, command, false);
        assert_eq!(snapshot(), before);
    }
    fs::write(&startup, applied).unwrap();
    cli(h, &disconnect, true);
    assert_eq!(fs::read_to_string(&models).unwrap(), original);
    assert_eq!(fs::read_to_string(&startup).unwrap(), prefs);
    assert!(!backup.exists());
    assert_eq!(status(), "unmanaged");
    #[cfg(unix)]
    for path in [&startup, &models] {
        let target = h.join("external");
        fs::rename(path, &target).unwrap();
        std::os::unix::fs::symlink(&target, path).unwrap();
        cli(h, &args("connect", "demo/alpha"), false);
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(&models).unwrap(), original);
        assert_eq!(fs::read_to_string(&startup).unwrap(), prefs);
        assert!(!backup.exists());
        fs::remove_file(path).unwrap();
        fs::rename(&target, path).unwrap();
    }
}

#[test]
fn pig_directory_resolution_is_pinned_until_disconnect() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let pin = "313b0e2e4151f3029a8cd56d47b04f4cab4a975cc7d965341bbcd5a00fdbbe51";
    unpack(h, Path::new(&dist), "agent-pig.tgz", pin, PIG_SRI);
    cli(
        h,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key",
            "demo",
            "--models",
            "alpha",
        ],
        true,
    );
    let run = |action: &str, vars: &[(&str, &Path)], ok: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear()
            .current_dir(h)
            .env("HOME", h)
            .env("TMPDIR", h)
            .arg("--home")
            .arg(h)
            .args(["agent", "pig", action]);
        for (key, path) in vars {
            cmd.env(key, path);
        }
        if action == "connect" {
            cmd.args(["--model", "demo/alpha", "--listen", "127.0.0.1:8787"]);
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let xdg = h.join(".config");
    let agent = xdg.join("pig/agent");
    let vars = [("XDG_CONFIG_HOME", xdg.as_path())];
    run("connect", &vars, true);
    assert!(agent.join("models.json").is_file() && agent.join("settings.json").is_file());
    run("disconnect", &[], false);
    assert!(agent.join("models.json").is_file() && !h.join(".pig").exists());
    run("disconnect", &vars, true);
    assert!(!agent.join("models.json").exists() && !agent.join("settings.json").exists());
    run("connect", &[("PIG_USE_PI_DIRS", Path::new("1"))], false);
    run("connect", &[("PIG_HOME", h.parent().unwrap())], false);
    run(
        "connect",
        &[("PIG_CODING_AGENT_DIR", &h.join("../elsewhere"))],
        false,
    );
}

const PIG_SRI: &str = "sha512-FYxASEQzhhhkCI/pMVFQnc3n+z3OVSvgOSApxe9zCj7ztk+Bo67oVm8XE0HKcKg6fN7XR+5oev4Y2lSH5DlXhA==";
