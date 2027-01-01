use axum::{Json, Router, body::Body, http::Uri};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::{sleep, timeout},
};

fn cli(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .arg("--home")
        .arg(home)
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    cmd
}

async fn start(home: &Path, app: Router, args: &[&str], idle_env: Option<&str>) -> (Child, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut cmd = cli(home);
    if let Some(idle) = idle_env {
        cmd.env("MAGPIE_RUST_STREAM_IDLE_SECS", idle);
    }
    let mut child = cmd
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &url,
            "--duplicate-window-ms",
            "0",
        ])
        .args(args)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let addr = timeout(Duration::from_secs(10), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "listening"
            {
                return v["address"].as_str().unwrap().to_owned();
            }
            eprintln!("{line}");
        }
        panic!("gateway failed to start")
    })
    .await
    .unwrap();
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    (child, format!("http://{addr}"))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

async fn add(home: &Path, args: &[&str]) -> String {
    let out = cli(home)
        .args(["key", "add"])
        .args(args)
        .output()
        .await
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .find(|s| s.starts_with("mgp_"))
        .unwrap()
        .to_owned()
}

fn encode(data: &[u8], encoding: &str) -> Vec<u8> {
    match encoding {
        "gzip" => {
            let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
            gz.write_all(data).unwrap();
            gz.finish().unwrap()
        }
        "zstd" => zstd::encode_all(data, 1).unwrap(),
        _ => data.to_vec(),
    }
}

async fn forbidden(req: reqwest::RequestBuilder) {
    let resp = req.send().await.unwrap();
    let status = resp.status();
    let url = resp.url().clone();
    let body = resp.text().await.unwrap();
    assert_eq!(status, 403, "{url} {body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["error"]["code"],
        "caller_model_forbidden",
        "{url}"
    );
}

#[tokio::test]
async fn caller_models_cover_legacy_and_bridge_before_forwarding() {
    let home = tempfile::tempdir().unwrap();
    let restricted = add(home.path(), &["r", "--models", "allowed-only"]).await;
    let ordinary = add(home.path(), &["ordinary"]).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = Router::new().fallback(move |uri: Uri| async move {
        count.fetch_add(1, Ordering::SeqCst);
        Json(match uri.path() {
            "/v1/chat/completions" => json!({
                "id":"chatcmpl-1","object":"chat.completion","model":"m",
                "choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":1,"completion_tokens":1}
            }),
            "/v1/messages" => json!({
                "id":"msg_1","type":"message","role":"assistant","model":"m",
                "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn",
                "usage":{"input_tokens":1,"output_tokens":1}
            }),
            _ => json!({"ok":true})
        })
    });
    let (_gw, base) = start(
        home.path(),
        app,
        &[
            "--share",
            "--require-key-local",
            "--anthropic-api-key",
            "mock-key",
        ],
        None,
    )
    .await;
    let http = client();
    let paths = [
        "/v1/embeddings",
        "/v1/images/generations",
        "/v1/audio/speech",
        "/v1/complete",
        "/bridge/v1/messages",
        "/bridge/v1/chat/completions",
        "/bridge/v1/responses",
        "/v1/messages",
        "/v1/chat/completions",
        "/v1/responses",
    ];
    for path in paths {
        for data in [
            r#"{"model":"forbidden-model"}"#,
            "{}",
            "",
            "not json",
            r#"{"model":false}"#,
            r#"{"model":"other","model":"allowed-only"}"#,
            r#"["allowed-only"]"#,
        ] {
            for encoding in if data.contains("forbidden-model") {
                &["identity", "gzip", "zstd"][..]
            } else {
                &["identity"][..]
            } {
                forbidden(
                    http.post(format!("{base}{path}"))
                        .bearer_auth(&restricted)
                        .header("content-type", "application/json")
                        .header("content-encoding", *encoding)
                        .body(encode(data.as_bytes(), encoding)),
                )
                .await;
            }
        }
    }
    forbidden(
        http.get(format!("{base}/v1/models"))
            .bearer_auth(&restricted),
    )
    .await;
    forbidden(
        http.post(format!("{base}/v1/audio/transcriptions"))
            .bearer_auth(&restricted)
            .header("content-type", "multipart/form-data; boundary=foo")
            .body("--foo\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nforbidden-model\r\n--foo--\r\n"),
    ).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    for path in paths {
        for (key, model, encoding) in [
            (&restricted, "allowed-only", "identity"),
            (&restricted, "allowed-only", "gzip"),
            (&restricted, "allowed-only", "zstd"),
            (&ordinary, "forbidden-model", "identity"),
        ] {
            let data = if path.ends_with("/responses") {
                json!({"model":model,"input":"hi"})
            } else {
                json!({"model":model,"messages":[{"role":"user","content":"hi"}],"max_tokens":8})
            };
            let resp = http
                .post(format!("{base}{path}"))
                .bearer_auth(key)
                .header("content-type", "application/json")
                .header("content-encoding", encoding)
                .body(encode(data.to_string().as_bytes(), encoding))
                .send()
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                200,
                "{path} {encoding} {}",
                resp.text().await.unwrap()
            );
        }
    }
    assert_eq!(hits.load(Ordering::SeqCst), paths.len() * 4);
    let bridge = http
        .post(format!("{base}/agent/claude/bridge/v1/messages"))
        .bearer_auth(&restricted)
        .json(&json!({"model":"allowed-only","messages":[{"role":"user","content":"hi"}],"max_tokens":8}))
        .send()
        .await
        .unwrap();
    assert_eq!(bridge.status(), 200, "{}", bridge.text().await.unwrap());
    assert_eq!(
        http.post(format!("{base}/v1/embeddings"))
            .bearer_auth(ordinary)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn legacy_passthrough_binding_cannot_authorize_an_unlisted_model() {
    let home = tempfile::tempdir().unwrap();
    let key = add(home.path(), &["r", "--models", "passthrough"]).await;
    let path = home.path().join(".config/magpie-rust/magpie.json");
    let mut registry: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    registry["agent_routes"] = json!({"claude":"passthrough"});
    std::fs::write(path, registry.to_string()).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = Router::new().fallback(move || async move {
        count.fetch_add(1, Ordering::SeqCst);
        Json(json!({"ok":true}))
    });
    let (_gw, base) = start(home.path(), app, &["--share", "--require-key-local"], None).await;
    forbidden(
        client()
            .post(format!("{base}/v1/messages"))
            .header("x-magpie-agent", "claude")
            .bearer_auth(key)
            .json(&json!({"model":"forbidden-model"})),
    )
    .await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

async fn thinking(
    headers: &str,
    idle: Option<&str>,
    env: Option<&str>,
    delay_headers: bool,
) -> (u16, String, Duration) {
    let home = tempfile::tempdir().unwrap();
    let pause = Duration::from_millis(3500);
    let app = Router::new().fallback(move || async move {
        if delay_headers {
            sleep(pause).await;
        }
        let events = async_stream::stream! {
            yield Ok::<_,std::io::Error>("event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n");
            sleep(pause).await;
            yield Ok("event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n");
        };
        ([("content-type", "text/event-stream")], Body::from_stream(events))
    });
    let mut args = vec!["--upstream-timeout-secs", headers];
    if let Some(i) = idle {
        args.extend(["--stream-idle-secs", i]);
    }
    let (_gw, base) = start(home.path(), app, &args, env).await;
    let now = Instant::now();
    let mut response = client()
        .post(format!("{base}/v1/messages"))
        .json(&json!({"model":"m","max_tokens":32,"messages":[{"role":"user","content":"hi"}],"stream":true}))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    // The gateway sends a final SSE error before terminating the HTTP body.
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            Ok(None) => break,
            Err(e) if idle == Some("2") || env == Some("2") => {
                assert!(!e.is_timeout());
                break;
            }
            Err(e) => panic!("{e}"),
        }
    }
    let body = String::from_utf8(bytes).unwrap();
    eprintln!(
        "headers={headers} idle={idle:?} env={env:?} status={status} {:?}",
        now.elapsed()
    );
    (status, body, now.elapsed())
}

#[tokio::test]
async fn silent_thinking_survives_header_deadline() {
    let (status, body, elapsed) = thinking("2", Some("6"), None, false).await;
    assert_eq!(status, 200);
    assert!(
        elapsed >= Duration::from_millis(3400)
            && body.contains("thinking")
            && body.contains("message_stop")
            && !body.contains("upstream_stream_cut"),
        "{elapsed:?} {body}"
    );
}

#[tokio::test]
async fn stream_idle_flag_and_env_cut_stalled_streams() {
    let (cli, env) = tokio::join!(
        thinking("6", Some("2"), None, false),
        thinking("6", None, Some("2"), false)
    );
    for (status, body, elapsed) in [cli, env] {
        assert_eq!(status, 200);
        assert!(
            (1.7..3.4).contains(&elapsed.as_secs_f64())
                && body.contains("upstream_stream_cut")
                && body.contains("upstream_body_timeout")
                && !body.contains("message_stop"),
            "{elapsed:?} {body}"
        );
    }
}

#[tokio::test]
async fn slow_headers_still_time_out() {
    let (status, body, elapsed) = thinking("2", Some("6"), None, true).await;
    assert_eq!(status, 504);
    assert!(
        (1.7..3.4).contains(&elapsed.as_secs_f64()) && body.contains("header_timeout"),
        "{elapsed:?} {body}"
    );
}

#[tokio::test]
async fn invalid_idle_flag_and_env_refuse_startup() {
    let home = tempfile::tempdir().unwrap();
    for bad in ["0", "3601", "bad"] {
        for env in [false, true] {
            let mut cmd = cli(home.path());
            cmd.args(["serve", "--listen", "127.0.0.1:0"]);
            if env {
                cmd.env("MAGPIE_RUST_STREAM_IDLE_SECS", bad);
            } else {
                cmd.args(["--stream-idle-secs", bad]);
            }
            let output = timeout(Duration::from_secs(5), cmd.output())
                .await
                .unwrap()
                .unwrap();
            let err = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success() && err.contains("--stream-idle-secs") && err.contains(bad),
                "{err}"
            );
        }
    }
}

#[tokio::test]
async fn model_permissions_only_apply_to_exact_inference_operations() {
    use reqwest::Method;
    let home = tempfile::tempdir().unwrap();
    let restricted = add(home.path(), &["r", "--models", "allowed-only"]).await;
    let wildcard = add(home.path(), &["any", "--models", "*"]).await;
    let ordinary = add(home.path(), &["ordinary"]).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let app = Router::new().fallback(move || async move {
        count.fetch_add(1, Ordering::SeqCst);
        Json(json!({"ok":true}))
    });
    let (_gw, base) = start(home.path(), app, &["--share", "--require-key-local"], None).await;
    let http = client();
    let request = |method: Method, path: &str, key: &str| {
        http.request(method, format!("{base}{path}"))
            .bearer_auth(key)
            .json(&json!({"model":"allowed-only"}))
    };
    for (method, path) in [
        (Method::GET, "/v1/responses/resp_1"),
        (Method::DELETE, "/v1/responses/resp_1"),
        (Method::POST, "/v1/responses/resp_1/cancel"),
        (Method::GET, "/v1/responses/resp_1/input_items"),
        (Method::GET, "/v1/models"),
        (Method::GET, "/v1/models/forbidden"),
        (Method::GET, "/v1/files"),
        (Method::DELETE, "/v1/files"),
        (Method::DELETE, "/v1/files/file_1"),
        (Method::POST, "/v1/files"),
        (Method::POST, "/v1/batches"),
        (Method::POST, "/v1/fine_tuning/jobs"),
        (Method::POST, "/agent/claude/v1/files"),
        (Method::POST, "/agent/claude/v1/responses/resp_1/cancel"),
        (Method::POST, "/v1/responses/compact/extra"),
        (Method::POST, "/v1/embeddings/"),
        (Method::POST, "/v1//messages"),
        (Method::POST, "/bridge/v1/responses/resp_1"),
        (Method::POST, "/v1/models/allowed-only:generateContent"),
        (Method::POST, "/v1beta/models/forbidden:generateContent"),
        (
            Method::POST,
            "/v1beta/models/forbidden:streamGenerateContent",
        ),
        (Method::POST, "/v1beta/models/forbidden:countTokens"),
    ] {
        forbidden(request(method, path, &restricted)).await;
    }
    for method in [
        Method::GET,
        Method::DELETE,
        Method::PUT,
        Method::PATCH,
        Method::OPTIONS,
    ] {
        forbidden(request(method, "/v1/messages", &restricted)).await;
    }
    // HTTP HEAD suppresses the JSON error body.
    assert_eq!(
        request(Method::HEAD, "/v1/messages", &restricted)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    for path in [
        "/v1/files",
        "/v1beta/models/a/b:generateContent",
        "/v1beta/models/a..b:generateContent",
        "/v1beta/models/%2F:countTokens",
        "/v1beta/models/allowed%2Donly:generateContent",
        "/agent/gemini/v1beta/models/a..b:countTokens",
        "/agent/claude/bridge/v1/responses/resp_1",
        "/v1beta/models/:generateContent",
        "/v1beta/models/a:other",
        "/v1beta/models/a:generateContent/extra",
    ] {
        forbidden(request(Method::POST, path, &wildcard)).await;
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let local = http
        .post(format!("{base}/v1/messages/count_tokens"))
        .bearer_auth(&restricted)
        .json(&json!({"model":"allowed-only","messages":[{"role":"user","content":"hi"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(local.status(), 200);
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    let allowed_paths = [
        "/v1/completions",
        "/v1/responses/compact",
        "/v1/moderations",
        "/agent/claude/v1/embeddings?x=1",
        "/v1beta/models/allowed-only:generateContent",
        "/v1beta/models/allowed-only:streamGenerateContent",
        "/v1beta/models/allowed-only:countTokens",
        "/agent/gemini/v1beta/models/allowed-only:countTokens",
    ];
    for path in allowed_paths {
        let req = if path.contains("/v1beta/") {
            http.post(format!("{base}{path}"))
                .bearer_auth(&restricted)
                .json(&json!({"contents":[]}))
        } else {
            request(Method::POST, path, &restricted)
        };
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), 200, "{path} {}", resp.text().await.unwrap());
    }
    for method in [Method::GET, Method::DELETE, Method::POST] {
        assert_eq!(
            request(method, "/v1/files", &ordinary)
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), allowed_paths.len() + 3);
}
