//! UOS AI's SQLite model catalogue and native gateway bridge.
use axum::{Json, Router, routing::post};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, BufReader};

const PIN: &str = "9f596e1d0c8b0fbbed60c3dd2a2e2c307cbf40793dd8089775364a99f67cb74a";
const SRI: &str = "sha512-ewMuHmHOjQtNhQKMCA3Lprq1hdmcUNnvPqCRv2uo2ccsaAQZnRxIC+jRIJBvibS2mRjyFuwTQ52SGE5H96y9YA==";
const PROVIDER: &str = "magpie-gateway-0000-4000-8000-000000000001";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let path = std::env::var_os("PATH").expect("PATH");
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", path)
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
    for stream in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("TEST_PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}

fn json_out(home: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&cli(home, args, true)).unwrap()
}

fn unpack(home: &Path, dist: &Path) {
    let archive = [
        "agent-uos-ai.tgz",
        "magpie-community-agent-uos-ai-0.1.1.tgz",
    ]
    .iter()
    .map(|n| dist.join(n))
    .find(|p| p.is_file())
    .expect("UOS AI archive");
    let dir = home.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    let report: Value = serde_json::from_str(&cli(
        home,
        &[
            "plugin",
            "host",
            "unpack",
            archive.to_str().unwrap(),
            "--integrity",
            SRI,
            "--dir",
            dir.to_str().unwrap(),
            "--json",
        ],
        true,
    ))
    .unwrap();
    assert_eq!(report["source"]["sha256"], PIN);
    assert_eq!(report["source"]["entry"], "./index.mjs");
}

fn sqlite(home: &Path, db: &Path, sql: &str) {
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let path = std::env::var_os("PATH").expect("PATH");
    let mut out = Command::new("sqlite3")
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .args(["-init", "/dev/null", db.to_str().unwrap()])
        .stdin(std::process::Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = out.stdin.take().unwrap();
    use std::io::Write;
    input.write_all(sql.as_bytes()).unwrap();
    drop(input);
    let result = out.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "sqlite3: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}

fn db_json(home: &Path, db: &Path, query: &str) -> Value {
    let path = std::env::var_os("PATH").expect("PATH");
    let out = Command::new("sqlite3")
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .args(["-init", "/dev/null", "-json", db.to_str().unwrap(), query])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "sqlite3: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| json!([]))
}

async fn gateway(home: &Path) -> (tokio::process::Child, String) {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", std::env::var_os("PATH").unwrap())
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
            let line = lines.next_line().await.unwrap().expect("gateway closed");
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

fn attributed(home: &Path) -> bool {
    cli(home, &["tail", "-n", "30", "--json"], true)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|row| row["agent"] == "uos-ai" && row["client"] == "UOS AI")
}

#[tokio::test]
async fn native_uos_ai_sqlite_round_trip() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = PathBuf::from(dist);
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let doctor = json_out(h, &["doctor", "--clients-only", "--json"]);
    assert!(
        doctor["client_paths"]
            .as_object()
            .unwrap()
            .values()
            .all(|p| Path::new(p.as_str().unwrap()).starts_with(h))
    );

    let db = h.join(".local/share/deepin/uos-ai-assistant/db/app");
    sqlite(
        h,
        &db,
        r#"
CREATE TABLE provider (id TEXT PRIMARY KEY, name TEXT NOT NULL, auth TEXT, provider TEXT NOT NULL, additional TEXT);
CREATE TABLE models (id TEXT PRIMARY KEY, provider TEXT NOT NULL, model TEXT NOT NULL, params TEXT, additional TEXT);
INSERT INTO provider VALUES ('user-provider','Personal','{"api_key":"TEST_PRIVATE"}','openai_compatible','{"provider_host":"http://user.invalid/v1"}');
INSERT INTO models VALUES ('user-model','user-provider','{"arch":1,"ability":1,"model_id":"user/local","name":"user/local"}','{}','{}');
"#,
    );
    let original = db_json(
        h,
        &db,
        "SELECT id,name,auth,provider,additional FROM provider ORDER BY id;",
    );
    let up = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = up.local_addr().unwrap();
    let app = Router::new().route("/v1/chat/completions", post(|headers:axum::http::HeaderMap,Json(body): Json<Value>| async move {
        assert_eq!(headers["authorization"],"Bearer synthetic");
        assert_eq!(body["model"], "alpha");
        Json(json!({"id":"uos-chat","object":"chat.completion","model":"alpha","choices":[{"index":0,"message":{"role":"assistant","content":"uos-receipt"},"finish_reason":"stop"}]}))
    }));
    tokio::spawn(async move {
        axum::serve(up, app).await.unwrap();
    });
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
            "alpha",
        ],
        true,
    );
    unpack(h, &dist);
    let (_gateway, addr) = gateway(h).await;
    let args = |verb| ["agent", "uos-ai", verb, "--listen", addr.as_str()];
    let status = ["agent", "uos-ai", "status"];
    let disconnect = ["agent", "uos-ai", "disconnect"];
    assert_eq!(json_out(h, &args("preview"))["state"], "preview");
    assert_eq!(
        db_json(h, &db, "SELECT id FROM provider ORDER BY id;"),
        json!([{"id":"user-provider"}])
    );
    let first = json_out(h, &args("connect"));
    assert_eq!(first["state"], "configured");
    let backup = Path::new(first["backup"].as_str().unwrap());
    assert_eq!(
        db_json(
            h,
            backup,
            "SELECT id,name,auth,provider,additional FROM provider ORDER BY id;"
        ),
        original
    );
    let stored = db_json(
        h,
        &db,
        &format!("SELECT model FROM models WHERE provider='{PROVIDER}'"),
    );
    let m: Value = serde_json::from_str(stored[0]["model"].as_str().unwrap()).unwrap();
    assert_eq!(m["model_id"], "demo/alpha");
    assert_eq!(json_out(h, &args("connect"))["changed"], false);
    assert_eq!(json_out(h, &status)["state"], "configured");
    let rows = db_json(
        h,
        &db,
        &format!("SELECT id,name,provider,additional FROM provider WHERE id='{PROVIDER}';"),
    );
    assert_eq!(rows[0]["name"], "magpie");
    assert_eq!(rows[0]["provider"], "openai_compatible");
    assert_eq!(
        rows[0]["additional"],
        format!(r#"{{"provider_host":"http://{addr}/agent/uos-ai/v1"}}"#)
    );
    let reply: Value = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap()
        .post(format!("http://{addr}/agent/uos-ai/v1/chat/completions"))
        .bearer_auth("magpie-uos-ai")
        .json(&json!({"model":m["model_id"],"messages":[{"role":"user","content":"uos-ticket"}]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reply["choices"][0]["message"]["content"], "uos-receipt");
    tokio::time::timeout(Duration::from_secs(3), async {
        while !attributed(h) {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    sqlite(
        h,
        &db,
        &format!("UPDATE models SET params='manual' WHERE provider='{PROVIDER}';"),
    );
    assert_eq!(json_out(h, &status)["state"], "conflict");
    for a in [&args("connect")[..], &args("preview")[..], &disconnect[..]] {
        cli(h, a, false);
    }
    assert_eq!(
        db_json(
            h,
            &db,
            "SELECT count(*) AS n FROM models WHERE params='manual'"
        )[0]["n"],
        1
    );
    sqlite(
        h,
        &db,
        &format!("UPDATE models SET params='{{}}' WHERE provider='{PROVIDER}';"),
    );
    fs::remove_dir_all(h.join(".config/magpie-rust/plugin-packages").join(PIN)).unwrap();
    assert_eq!(json_out(h, &disconnect)["state"], "disconnected");
    assert_eq!(
        db_json(
            h,
            &db,
            "SELECT id,name,auth,provider,additional FROM provider ORDER BY id;"
        ),
        original
    );
}

#[test]
fn rolled_back_and_committed_transactions_are_recoverable() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let db = h.join(".local/share/deepin/uos-ai-assistant/db/app");
    let journal = h.join(".magpie-rust-uos-ai.restore.json");
    let connect = ["agent", "uos-ai", "connect", "--listen", "127.0.0.1:9921"];
    let status = ["agent", "uos-ai", "status"];
    let disconnect = ["agent", "uos-ai", "disconnect"];
    unpack(h, Path::new(&dist));
    cli(
        h,
        &[
            "provider",
            "add",
            "demo",
            "--models",
            "alpha",
            "--base-url",
            "http://127.0.0.1:1",
            "--api-key",
            "synthetic",
        ],
        true,
    );
    // Inject an SQLite constraint failure after the provider INSERT.
    sqlite(h,&db,"CREATE TABLE provider(id TEXT PRIMARY KEY,name TEXT NOT NULL,auth TEXT,provider TEXT NOT NULL,additional TEXT);
 CREATE TABLE models(id TEXT PRIMARY KEY,provider TEXT NOT NULL,model TEXT NOT NULL CHECK(model='fail'),params TEXT,additional TEXT);");
    cli(h, &connect, false);
    assert!(journal.exists());
    let pending = fs::read(&journal).unwrap();
    assert_eq!(
        db_json(h, &db, "SELECT count(*) AS n FROM provider")[0]["n"],
        0
    );
    assert_eq!(json_out(h, &status)["state"], "unmanaged");
    assert_eq!(fs::read(&journal).unwrap(), pending);
    sqlite(
        h,
        &db,
        "DROP TABLE models; CREATE TABLE models(id TEXT PRIMARY KEY,provider TEXT NOT NULL,model TEXT NOT NULL,params TEXT,additional TEXT);",
    );
    assert_eq!(json_out(h, &connect)["models"], 1);
    // Simulate termination after COMMIT and before journal finalization.
    fs::write(&journal, &pending).unwrap();
    assert_eq!(json_out(h, &status)["state"], "configured");
    assert_eq!(fs::read(&journal).unwrap(), pending);
    let existing = db_json(h, &db, "SELECT id FROM models")[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(json_out(h, &disconnect)["state"], "disconnected");
    assert!(!journal.exists());
    // A different provider may already own an ID the plan wants.
    sqlite(
        h,
        &db,
        &format!("INSERT INTO models VALUES('{existing}','mine','user','{{}}','{{}}');"),
    );
    cli(h, &connect, false);
    assert_eq!(
        db_json(h, &db, "SELECT provider FROM models")[0]["provider"],
        "mine"
    );
    assert_eq!(
        db_json(h, &db, "SELECT count(*) AS n FROM provider")[0]["n"],
        0
    );
    assert!(!journal.exists());
}
