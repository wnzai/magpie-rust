use axum::{
    Router,
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::Value;
use std::{
    path::Path,
    process::{Command as StdCommand, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::{sleep, timeout},
};
fn clean(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for k in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "OPENCODE_CONFIG",
        "GEMINI_CLI_HOME",
    ] {
        c.env_remove(k);
    }
    c.env("HOME", home).arg("--home").arg(home);
    c
}
fn cli(home: &Path, args: &[&str]) -> String {
    let mut c = StdCommand::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for k in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "XDG_CONFIG_HOME",
        "OPENCODE_CONFIG",
        "GEMINI_CLI_HOME",
    ] {
        c.env_remove(k);
    }
    let o = c
        .env("HOME", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}
struct Gw {
    child: Child,
    addr: std::net::SocketAddr,
}
impl Gw {
    fn url(&self, p: &str) -> String {
        format!("http://{}{}", self.addr, p)
    }
}
impl Drop for Gw {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}
async fn start(home: &Path, up: std::net::SocketAddr) -> Gw {
    let mut c = clean(home)
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &format!("http://{up}"),
            "--openai-api-key",
            "sk-ci-secret",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut l = BufReader::new(c.stderr.take().unwrap()).lines();
    let a = timeout(Duration::from_secs(10), async {
        while let Some(x) = l.next_line().await.unwrap() {
            if let Ok(v) = serde_json::from_str::<Value>(&x) {
                if v["event"] == "listening" {
                    return v["address"].as_str().unwrap().parse().unwrap();
                }
            }
        }
        panic!("gateway stopped")
    })
    .await
    .unwrap();
    tokio::spawn(async move { while l.next_line().await.unwrap().is_some() {} });
    Gw { child: c, addr: a }
}
async fn mock(
    delay: Duration,
    h: Arc<AtomicUsize>,
    sse: bool,
) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |_r: Request<Body>| {
            let h = Arc::clone(&h);
            async move {
                h.fetch_add(1, Ordering::Relaxed);
                sleep(delay).await;
                if sse {
                    Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "text/event-stream")
                        .body(Body::from("data: [DONE]\n\n"))
                        .unwrap()
                } else {
                    axum::Json(serde_json::json!({"id":"x","object":"chat.completion"}))
                        .into_response()
                }
            }
        }),
    );
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    (
        a,
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() }),
    )
}
async fn snap(c: &reqwest::Client, u: String) -> Value {
    c.get(u).send().await.unwrap().json().await.unwrap()
}
fn sums(v: &Value) -> (u64, u64) {
    let s = |k| {
        v["in_flight_breakdown"][k]
            .as_object()
            .map(|m| m.values().map(|x| x.as_u64().unwrap_or(0)).sum())
            .unwrap_or(0)
    };
    (s("by_provider"), s("by_client"))
}
#[tokio::test]
async fn slow_json_visible_and_cli_live() {
    let h = TempDir::new().unwrap();
    let (up, _) = mock(
        Duration::from_millis(450),
        Arc::new(AtomicUsize::new(0)),
        false,
    )
    .await;
    let g = start(h.path(), up).await;
    let c = reqwest::Client::new();
    let r = tokio::spawn(
        c.post(g.url("/v1/chat/completions"))
            .header("user-agent", "Codex")
            .body("{}")
            .send(),
    );
    let mut seen = false;
    for _ in 0..20 {
        let v = snap(&c, g.url("/api/status")).await;
        let (p, cl) = sums(&v);
        if v["in_flight"].as_u64().unwrap_or(0) > 0 {
            assert!(p > 0 && cl > 0);
            seen = true;
            break;
        }
        sleep(Duration::from_millis(20)).await
    }
    assert!(seen);
    let _: Value = serde_json::from_str(&cli(h.path(), &["status", "--json"])).unwrap();
    r.await.unwrap().unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(snap(&c, g.url("/api/status")).await["in_flight"], 0)
}
#[tokio::test]
async fn sse_disconnect_releases() {
    let h = TempDir::new().unwrap();
    let (up, _) = mock(
        Duration::from_millis(20),
        Arc::new(AtomicUsize::new(0)),
        true,
    )
    .await;
    let g = start(h.path(), up).await;
    let c = reqwest::Client::new();
    let r = c
        .post(g.url("/v1/chat/completions"))
        .header("accept", "text/event-stream")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    drop(r);
    for _ in 0..20 {
        if snap(&c, g.url("/api/status")).await["in_flight"] == 0 {
            return;
        }
        sleep(Duration::from_millis(50)).await
    }
    panic!("leaked")
}
#[tokio::test]
async fn concurrent_polling_no_torn_reads() {
    let h = TempDir::new().unwrap();
    let (up, _) = mock(
        Duration::from_millis(80),
        Arc::new(AtomicUsize::new(0)),
        false,
    )
    .await;
    let g = start(h.path(), up).await;
    let c = reqwest::Client::new();
    let mut j = Vec::new();
    for _ in 0..32 {
        let cc = c.clone();
        let u = g.url("/v1/chat/completions");
        j.push(tokio::spawn(async move {
            cc.post(u).body("{}").send().await.unwrap();
        }))
    }
    for _ in 0..60 {
        let v = snap(&c, g.url("/api/status")).await;
        let (p, cl) = sums(&v);
        assert_eq!(v["in_flight"].as_u64().unwrap_or(0), p);
        assert_eq!(p, cl);
        sleep(Duration::from_millis(5)).await
    }
    for x in j {
        x.await.unwrap()
    }
}
#[test]
fn stopped_cli_defaults() {
    let h = TempDir::new().unwrap();
    let s: Value = serde_json::from_str(&cli(h.path(), &["status", "--json"])).unwrap();
    let q: Value = serde_json::from_str(&cli(h.path(), &["quota", "--json", "--offline"])).unwrap();
    assert_eq!(s["in_flight"], 0);
    assert_eq!(q["in_flight"], 0)
}
