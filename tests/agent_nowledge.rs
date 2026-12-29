//! Rust command integration for the reviewed Nowledge Mem archive.
//! Set `MAGPIE_TEST_NOWLEDGE_PACKAGE` to the local `.tgz` fixture to run it.
use axum::{
    Json, Router,
    extract::State,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Command,
    sync::{Arc, Mutex},
};

const PIN: &str = "403de1e6505512e09bac75d10383d654057eea11e4a8f534732ede8e52e9f7a6";
const SRI: &str = "sha512-oFgPfKu5HC/RNIx30g8w1NXt0VgvmR2KbyZuU9/F6n01oRyzxARsg7kdzKj2Afiyv769mK1p410sAuu0vDp/TA==";

fn cli(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nowledge_archive_uses_explicit_local_service_and_preserves_manual_purpose() {
    let Some(package) = std::env::var_os("MAGPIE_TEST_NOWLEDGE_PACKAGE") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let package_dir = home.join(".config/magpie-rust/plugin-packages").join(PIN);
    std::fs::create_dir_all(package_dir.parent().unwrap()).unwrap();
    let report = cli(
        home,
        &[
            "plugin",
            "host",
            "unpack",
            Path::new(&package).to_str().unwrap(),
            "--integrity",
            SRI,
            "--dir",
            package_dir.to_str().unwrap(),
            "--json",
        ],
    );
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let catalog = cli(
        home,
        &[
            "provider",
            "add",
            "demo",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key",
            "local",
            "--models",
            "alpha",
        ],
    );
    assert!(
        catalog.status.success(),
        "{}",
        String::from_utf8_lossy(&catalog.stderr)
    );

    let state = Arc::new(Mutex::new(json!({
        "enabled": false, "providers": {"original": {"provider_type":"openai","model":"old","api_base":"http://127.0.0.1/old"}},
        "purposes": {"default":{"provider":"original","model":"old"},"ai_now":{"provider":"original","model":"old"},"background":{"provider":"original","model":"old"}}
    })));
    let app = Router::new()
        .route("/remote-llm/config", get(config).post(config_write))
        .route("/remote-llm/purpose", post(purpose))
        .route("/remote-llm/enabled", post(enabled))
        .route("/remote-llm/provider/remove", post(remove))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let service = format!("127.0.0.1:{}", addr.port());
    let args = [
        "agent",
        "nowledge-mem",
        "connect",
        "--service",
        &service,
        "--listen",
        "127.0.0.1:8787",
        "--model",
        "demo/alpha",
    ];
    let id = "magpie:nowledge-agent";
    let original = state.lock().unwrap().clone();
    state.lock().unwrap()["providers"][id] =
        json!({"provider_type":"magpie","model":"old","api_base":"http://127.0.0.1:8787/v1"});
    let occupied = state.lock().unwrap().clone();
    assert!(!cli(home, &args).status.success());
    assert_eq!(*state.lock().unwrap(), occupied);
    *state.lock().unwrap() = original.clone();
    let out = cli(home, &args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let connected = state.lock().unwrap().clone();
    assert_eq!(connected["enabled"], true);
    for purpose in ["default", "background", "ai_now"] {
        assert_eq!(
            connected["purposes"][purpose],
            json!({"provider":id,"model":"demo/alpha"})
        );
    }
    state.lock().unwrap()["purposes"]["background"]["model"] = json!("manual");
    let changed = state.lock().unwrap().clone();
    assert!(
        !cli(
            home,
            &["agent", "nowledge-mem", "disconnect", "--service", &service]
        )
        .status
        .success()
    );
    assert_eq!(*state.lock().unwrap(), changed);
    *state.lock().unwrap() = connected;
    state.lock().unwrap()["purposes"]["ai_now"] = json!({"provider":"manual","model":"keep"});
    let out = cli(
        home,
        &["agent", "nowledge-mem", "disconnect", "--service", &service],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut expected = original.clone();
    expected["purposes"]["ai_now"] = json!({"provider":"manual","model":"keep"});
    assert_eq!(*state.lock().unwrap(), expected);
    let empty = json!({"enabled":false,"providers":{},"purposes":{"default":{"provider":null,"model":null},"background":{"provider":null,"model":null},"ai_now":{"provider":null,"model":null}}});
    *state.lock().unwrap() = empty.clone();
    assert!(cli(home, &args).status.success());
    assert!(cli(home, &args).status.success());
    assert!(
        cli(
            home,
            &["agent", "nowledge-mem", "disconnect", "--service", &service]
        )
        .status
        .success()
    );
    assert_eq!(*state.lock().unwrap(), empty);
    for changed_default in [true, false] {
        let mut before = original.clone();
        before["enabled"] = json!(!changed_default);
        *state.lock().unwrap() = before.clone();
        assert!(cli(home, &args).status.success());
        if changed_default {
            let chosen = json!({"provider":"manual","model":"keep"});
            state.lock().unwrap()["purposes"]["default"] = chosen.clone();
            before["purposes"]["default"] = chosen;
        } else {
            state.lock().unwrap()["enabled"] = json!(false);
        }
        before["enabled"] = json!(changed_default);
        assert!(
            cli(
                home,
                &["agent", "nowledge-mem", "disconnect", "--service", &service]
            )
            .status
            .success()
        );
        assert_eq!(*state.lock().unwrap(), before);
    }
}

async fn config(State(state): State<Arc<Mutex<Value>>>) -> Json<Value> {
    Json(state.lock().unwrap().clone())
}
async fn config_write(
    State(state): State<Arc<Mutex<Value>>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    let provider = body["provider"].as_str().unwrap().to_owned();
    let mut s = state.lock().unwrap();
    if s["purposes"]["default"]["provider"].is_null() {
        s["purposes"]["default"] = json!({"provider":provider,"model":body["model"]});
    }
    s["providers"][provider] = body;
    Json(s.clone())
}
async fn purpose(State(state): State<Arc<Mutex<Value>>>, Json(body): Json<Value>) -> Json<Value> {
    let name = body["purpose"].as_str().unwrap().to_owned();
    let mut s = state.lock().unwrap();
    s["purposes"][name] = json!({"provider":body["provider"],"model":body["model"]});
    Json(s.clone())
}
async fn enabled(State(state): State<Arc<Mutex<Value>>>, Json(body): Json<Value>) -> Json<Value> {
    let mut s = state.lock().unwrap();
    s["enabled"] = body["enabled"].clone();
    Json(s.clone())
}
async fn remove(State(state): State<Arc<Mutex<Value>>>, Json(body): Json<Value>) -> Json<Value> {
    let mut s = state.lock().unwrap();
    if s["purposes"]["default"]["provider"] == body["provider"] {
        s["purposes"]["default"] = json!({"provider":null,"model":null});
    }
    s["providers"]
        .as_object_mut()
        .unwrap()
        .remove(body["provider"].as_str().unwrap());
    Json(s.clone())
}
