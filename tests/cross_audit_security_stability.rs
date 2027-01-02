//! Cross-module regressions through a real CLI, gateway, and loopback upstream.
use axum::{
    Router,
    body::Body,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::{sleep, timeout},
};

const SECRET: &str = "synthetic-provider-secret-778899";
const MARKER: &str = "[REDACTED_UPSTREAM_KEY]";
const OK: &str = r#"{"type":"message","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":20,"output_tokens":10}}"#;

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear();
    for k in ["SystemRoot", "WINDIR", "PATH", "TEMP", "TMP", "TMPDIR"] {
        if let Some(value) = std::env::var_os(k) {
            cmd.env(k, value);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home);
    cmd
}

async fn run(home: &Path, args: &[&str]) -> String {
    let out = command(home).args(args).output().await.unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn registry(home: &Path, url: &str) {
    let dir = home.join(".config/magpie-rust");
    fs::create_dir_all(&dir).unwrap();
    let config = json!({"schema_version":1,
        "providers":{"p":{"name":"p","protocol":"anthropic","base_url":url,"api_key":SECRET,"models":["gpt-4o"]}},
        "groups":{"g":{"name":"g","strategy":"failover","targets":[{"provider":"p","model":"gpt-4o"}]}}});
    fs::write(dir.join("magpie.json"), config.to_string()).unwrap();
}

struct Gateway {
    child: Child,
    client: reqwest::Client,
    base: String,
    key: String,
}

impl Gateway {
    async fn start(home: &Path, args: &[&str], limits: &[&str]) -> Self {
        let key = run(home, &[&["key", "add", "test"][..], limits].concat())
            .await
            .split_whitespace()
            .find(|s| s.starts_with("mgp_"))
            .unwrap()
            .to_owned();
        let mut child = command(home)
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--share",
                "--duplicate-window-ms",
                "0",
            ])
            .args(args)
            .kill_on_drop(true)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let base = timeout(Duration::from_secs(15), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && let Some(addr) = v["address"].as_str()
                {
                    return format!("http://{addr}");
                }
                eprintln!("{line}");
            }
            panic!("gateway failed to start")
        })
        .await
        .unwrap();
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self {
            child,
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            base,
            key,
        }
    }

    fn post(&self, model: &str) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/v1/messages", self.base))
            .json(&json!({
                "model":model,"max_tokens":16,"messages":[{"role":"user","content":"hello"}]
            }))
    }

    async fn stop(mut self) {
        self.child.kill().await.unwrap();
    }
}

fn json_response(status: u16, body: impl Into<String>) -> Response {
    (
        StatusCode::from_u16(status).unwrap(),
        [("content-type", "application/json")],
        body.into(),
    )
        .into_response()
}

async fn upstream(
    home: &Path,
    reply: impl Fn(Request, usize) -> Response + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    registry(home, &url);
    let hits = Arc::new(AtomicUsize::default());
    let count = hits.clone();
    let reply = Arc::new(reply);
    let app = Router::new().fallback(move |req: Request| {
        let count = count.clone();
        let reply = reply.clone();
        async move {
            if req.method() != "POST" {
                return StatusCode::NO_CONTENT.into_response();
            }
            let n = count.fetch_add(1, Ordering::SeqCst);
            reply(req, n)
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, hits)
}

#[tokio::test]
async fn keyless_share_checks_browser_and_management_headers() {
    let home = tempfile::tempdir().unwrap();
    let (_, hits) = upstream(home.path(), |_, _| json_response(200, OK)).await;
    let g = Gateway::start(home.path(), &[], &[]).await;
    for (name, value) in [
        ("origin", "https://evil.example"),
        ("origin", "null"),
        ("sec-fetch-site", "cross-site"),
        ("host", "evil.rebind.example"),
    ] {
        for req in [
            g.post("p/gpt-4o"),
            g.client.get(format!("{}/api/status", g.base)),
        ] {
            assert_eq!(
                req.header(name, value).send().await.unwrap().status(),
                403,
                "{name}"
            );
        }
    }
    for (name, value) in [
        ("origin", "http://localhost"),
        ("sec-fetch-site", "same-origin"),
        ("host", "localhost"),
    ] {
        assert_eq!(
            g.post("p/gpt-4o")
                .header(name, value)
                .header(name, value)
                .send()
                .await
                .unwrap()
                .status(),
            403,
            "{name}"
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    for req in [
        g.post("p/gpt-4o"),
        g.post("p/gpt-4o")
            .bearer_auth(&g.key)
            .header("host", "lan.example")
            .header("origin", "https://client.example"),
    ] {
        assert_eq!(req.send().await.unwrap().text().await.unwrap(), OK);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    g.stop().await;
}

fn reflected(status: u16, kind: &str) -> Response {
    let body=json!({"type":"error","error":{"type":"rate_limit_error","message":format!("bad Bearer {SECRET}")}}).to_string();
    let mut r = match kind {
        "event" | "bare" => {
            let wire = if kind == "event" {
                format!("event: error\ndata: {body}\n\n")
            } else {
                format!(": hello\n\n{body}\n")
            };
            let split = wire.find(SECRET).unwrap() + 8;
            let stream = async_stream::stream! {
                yield Ok::<_,std::io::Error>(wire[..split].to_owned());
                sleep(Duration::from_millis(10)).await;
                yield Ok(wire[split..].to_owned());
            };
            (
                [("content-type", "text/event-stream")],
                Body::from_stream(stream),
            )
                .into_response()
        }
        _ => json_response(status, body),
    };
    for (k, v) in [
        ("retry-after", "99999"),
        ("retry-after-ms", "99999000"),
        ("etag", "stale"),
        ("www-authenticate", "Bearer realm=example"),
    ] {
        r.headers_mut().append(k, v.parse().unwrap());
    }
    r.headers_mut().append(
        "www-authenticate",
        format!("Bearer error_description=\"{SECRET}\"")
            .parse()
            .unwrap(),
    );
    r
}

async fn check_redacted(r: reqwest::Response, status: u16) {
    assert_eq!(r.status(), status);
    let headers = format!("{:?}", r.headers());
    assert!(
        !headers.contains(SECRET) && headers.contains(MARKER),
        "{headers}"
    );
    assert!(!r.headers().contains_key("etag"));
    let length = r.content_length();
    let body = r.text().await.unwrap();
    assert!(!body.contains(SECRET) && body.contains(MARKER), "{body}");
    if let Some(len) = length {
        assert_eq!(len, body.len() as u64);
    }
}

#[tokio::test]
async fn wrapped_errors_sse_and_http_headers_are_safe_with_or_without_privacy() {
    for privacy in [false, true] {
        for (kind, status) in [
            ("wrapped", 200),
            ("event", 200),
            ("bare", 200),
            ("http", 401),
            ("http", 500),
        ] {
            let home = tempfile::tempdir().unwrap();
            upstream(home.path(), move |req, _| {
                assert_eq!(req.headers()["x-api-key"], SECRET);
                reflected(status, kind)
            })
            .await;
            let g =
                Gateway::start(home.path(), if privacy { &["--privacy"] } else { &[] }, &[]).await;
            let r = g.post("p/gpt-4o").bearer_auth(&g.key).send().await.unwrap();
            if kind == "wrapped" {
                assert_eq!(r.headers()["retry-after"], "600");
                assert_eq!(r.headers()["retry-after-ms"], "600000");
            }
            check_redacted(r, status).await;
            g.stop().await;
        }
    }
}

#[tokio::test]
async fn legacy_errors_scrub_configured_keys() {
    for (path, flag, status) in [
        ("/v1/chat/completions", "--openai-api-key", 401),
        ("/v1/messages", "--anthropic-api-key", 500),
    ] {
        let home = tempfile::tempdir().unwrap();
        let (url, hits) = upstream(home.path(), move |req, n| {
            if n == 1 {
                if path == "/v1/messages" {
                    assert_eq!(req.headers()["x-api-key"], SECRET);
                } else {
                    assert_eq!(req.headers()["authorization"], format!("Bearer {SECRET}"));
                }
            }
            reflected(status, "http")
        })
        .await;
        fs::remove_file(home.path().join(".config/magpie-rust/magpie.json")).unwrap();
        let g = Gateway::start(home.path(), &["--upstream", &url, flag, SECRET], &[]).await;
        let r = g
            .client
            .post(format!("{}{path}", g.base))
            .bearer_auth(&g.key)
            .json(&json!({"model":"legacy","messages":[{"role":"user","content":"hi"}]}))
            .send()
            .await
            .unwrap();
        check_redacted(r, status).await;
        // The explicit bridge actually injects the configured upstream key.
        let bridge = if path == "/v1/messages" {
            "/bridge/v1/chat/completions"
        } else {
            "/bridge/v1/messages"
        };
        let r = g.client.post(format!("{}{bridge}",g.base)).bearer_auth(&g.key)
            .json(&json!({"model":"legacy","max_tokens":16,"messages":[{"role":"user","content":"hi"}]}))
            .send().await.unwrap();
        assert_eq!(r.status(), status);
        assert!(!format!("{:?}", r.headers()).contains(SECRET));
        assert!(!r.text().await.unwrap().contains(SECRET));
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        g.stop().await;
    }
}

#[tokio::test]
async fn concurrent_caller_budget_reserves_until_completion() {
    for monthly in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let (_, hits) = upstream(home.path(), move |_, n| {
            let body = if n == 0 && !monthly {
                OK.replace(":20", ":960")
            } else {
                OK.to_owned()
            };
            let stream = async_stream::stream! {
                sleep(Duration::from_millis(100)).await;
                yield Ok::<_,std::io::Error>(body);
            };
            (
                [("content-type", "application/json")],
                Body::from_stream(stream),
            )
                .into_response()
        })
        .await;
        let limits = if monthly {
            ["--monthly-usd", "0.0001"]
        } else {
            ["--daily-tokens", "1000"]
        };
        let g = Gateway::start(home.path(), &[], &limits).await;
        let send = || g.post("p/gpt-4o").bearer_auth(&g.key);
        if !monthly {
            assert!(
                send()
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
                    .contains("960")
            );
        }
        let wave = futures_util::future::join_all((0..20).map(|_| send().send())).await;
        let mut accepted = 0;
        for r in wave {
            let r = r.unwrap();
            if r.status() == 200 {
                accepted += 1;
                assert_eq!(r.text().await.unwrap(), OK);
            } else {
                assert_eq!(r.status(), 429);
                assert!(r.text().await.unwrap().contains(if monthly {
                    "caller_monthly_usd_exceeded"
                } else {
                    "caller_daily_tokens_exceeded"
                }));
            }
        }
        assert_eq!(accepted, 1);
        assert_eq!(hits.load(Ordering::SeqCst), if monthly { 1 } else { 2 });
        assert_eq!(send().send().await.unwrap().status(), 429);
        g.stop().await;
    }
}

#[tokio::test]
async fn cooldown_rolls_back_task_requests_and_bytes() {
    let home = tempfile::tempdir().unwrap();
    let (_, hits) = upstream(home.path(), move |_, n| {
        if n > 0 {
            return json_response(200, OK);
        }
        let mut r = json_response(
            429,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"busy"}}"#,
        );
        r.headers_mut().insert("retry-after", "2".parse().unwrap());
        r
    })
    .await;
    let g = Gateway::start(
        home.path(),
        &["--max-task-requests", "3", "--retry-after-cap-secs", "2"],
        &[],
    )
    .await;
    let send = || g.post("group/g").header("x-magpie-task-id", "cool");
    assert_eq!(g.post("group/g").send().await.unwrap().status(), 429);
    for _ in 0..5 {
        let r = send().send().await.unwrap();
        assert_eq!(r.status(), 429);
        assert!(r.headers().contains_key("retry-after"));
        assert_eq!(
            r.json::<Value>().await.unwrap()["error"]["code"],
            "all_accounts_in_cooldown"
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    sleep(Duration::from_millis(2100)).await;
    let bytes = send()
        .build()
        .unwrap()
        .body()
        .unwrap()
        .as_bytes()
        .unwrap()
        .len();
    for i in 1..=3 {
        let r = send().send().await.unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["x-magpie-task-requests"], i.to_string());
        assert_eq!(
            r.headers()["x-magpie-task-input-bytes"],
            (i * bytes).to_string()
        );
        assert_eq!(r.text().await.unwrap(), OK);
    }
    let r = send().send().await.unwrap();
    assert_eq!(r.status(), 400);
    assert!(r.text().await.unwrap().contains("task_requests_exceeded"));
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    g.stop().await;
}

#[tokio::test]
async fn connect_failure_refunds_task_once_across_attempts() {
    for legacy in [true, false] {
        let home = tempfile::tempdir().unwrap();
        let port = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", port.local_addr().unwrap());
        drop(port);
        let mut args = vec!["--max-task-requests", "1", "--max-attempts", "2"];
        if legacy {
            args.extend(["--upstream", &url]);
        } else {
            registry(home.path(), &url);
        }
        let g = Gateway::start(home.path(), &args, &[]).await;
        for _ in 0..4 {
            let r = g
                .post(if legacy { "legacy" } else { "p/gpt-4o" })
                .header("x-magpie-task-id", "retry")
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), 502);
            assert!(r.text().await.unwrap().contains("upstream_connect_failed"));
        }
        g.stop().await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn linked_registry_preserves_mode_only_without_probe_credentials() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    for secret in [false, true] {
        let home = tempfile::tempdir().unwrap();
        registry(home.path(), "http://127.0.0.1:1");
        let link = home.path().join(".config/magpie-rust/magpie.json");
        let target = home.path().join("shared.json");
        let mut config: Value = serde_json::from_slice(&fs::read(&link).unwrap()).unwrap();
        let provider = &mut config["providers"]["p"];
        provider.as_object_mut().unwrap().remove("api_key");
        provider["api_key_env"] = json!("SYNTHETIC_KEY");
        if secret {
            provider["quota_groups"] = json!([{"name":"probe","url":"https://example.invalid","headers":{"Authorization":"Bearer synthetic-quota"}}]);
        }
        fs::rename(&link, &target).unwrap();
        fs::write(&target, config.to_string()).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        symlink("../../shared.json", &link).unwrap();
        run(home.path(), &["group", "add", "extra", "models=p/gpt-4o"]).await;
        assert!(link.is_symlink());
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            if secret { 0o600 } else { 0o644 }
        );
        assert_eq!(
            fs::read_to_string(target)
                .unwrap()
                .contains("synthetic-quota"),
            secret
        );
    }
}

#[tokio::test]
async fn streaming_disconnect_releases_the_reservation() {
    let home = tempfile::tempdir().unwrap();
    let (_, hits) = upstream(home.path(), |_, n| {
        if n != 0 {
            return json_response(200, OK);
        }
        let events = async_stream::stream! {
            yield Ok::<_,std::io::Error>("event: ping\ndata: {\"type\":\"ping\"}\n\n");
            sleep(Duration::from_secs(30)).await;
        };
        (
            [("content-type", "text/event-stream")],
            Body::from_stream(events),
        )
            .into_response()
    })
    .await;
    let g = Gateway::start(home.path(), &[], &["--daily-tokens", "50"]).await;
    let send = || g.post("p/gpt-4o").bearer_auth(&g.key);
    let mut first=send().json(&json!({"model":"p/gpt-4o","stream":true,"max_tokens":100,"messages":[{"role":"user","content":"hi"}]})).send().await.unwrap();
    assert_eq!(first.status(), 200);
    assert!(first.chunk().await.unwrap().is_some());
    assert_eq!(send().send().await.unwrap().status(), 429);
    drop(first);
    timeout(Duration::from_secs(5), async {
        loop {
            let r = send().send().await.unwrap();
            if r.status() == 200 {
                assert_eq!(r.text().await.unwrap(), OK);
                break;
            }
            assert_eq!(r.status(), 429);
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    g.stop().await;
}

#[tokio::test]
async fn embedding_usage_does_not_dilute_cache_hits() {
    let home = tempfile::tempdir().unwrap();
    let (url,_)=upstream(home.path(),|req,_|{
        let usage=if req.uri().path()=="/v1/embeddings" {json!({"prompt_tokens":900,"total_tokens":900})}
            else {json!({"prompt_tokens":100,"completion_tokens":1,"prompt_tokens_details":{"cached_tokens":80}})};
        json_response(200,json!({"usage":usage}).to_string())
    }).await;
    fs::remove_file(home.path().join(".config/magpie-rust/magpie.json")).unwrap();
    let g = Gateway::start(home.path(), &["--upstream", &url], &[]).await;
    for path in ["/v1/chat/completions", "/v1/embeddings"] {
        let r=g.client.post(format!("{}{path}",g.base)).json(&json!({"model":"legacy","input":"test","messages":[{"role":"user","content":"hi"}]})).send().await.unwrap();
        assert_eq!(r.status(), 200);
        r.bytes().await.unwrap();
    }
    let quota = g
        .client
        .get(format!("{}/api/quota", g.base))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    for bucket in [
        &quota["totals"],
        quota["by_provider"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap(),
    ] {
        assert_eq!(bucket["input_tokens"], 1000, "{bucket}");
        assert_eq!(bucket["embedding_input_tokens"], 900);
        assert_eq!(bucket["cache_hit_rate_pct"], 80.0);
    }
    g.stop().await;
}
