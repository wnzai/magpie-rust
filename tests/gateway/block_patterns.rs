use super::*;
use std::{fs, path::Path, time::Instant};

const OPTIONS: &str = r#"{"words":["机密É"],"patterns":["\\b\\d{3}-\\d{4}\\b"]}"#;
const CHAT: &str = "/v1/chat/completions";

fn guard(home: &Path, args: &[&str]) -> std::process::Output {
    let mut command = vec!["--home", home.to_str().unwrap(), "guard"];
    command.extend_from_slice(args);
    run_cli(home, &command)
}

fn install(home: &Path, options: &str) {
    let path = home.join("options.json");
    fs::write(&path, options).unwrap();
    let output = guard(home, &["on", path.to_str().unwrap()]);
    assert!(output.status.success(), "{:?}", output.stderr);
}

async fn start(home: &Path, hits: Arc<AtomicUsize>) -> Gateway {
    start_mock(home, hits, false).await
}

async fn start_mock(home: &Path, hits: Arc<AtomicUsize>, pool: bool) -> Gateway {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream = format!("http://{}", listener.local_addr().unwrap());
    if pool {
        let cli = |args: &[&str]| {
            let mut command = vec!["--home", home.to_str().unwrap()];
            command.extend_from_slice(args);
            let result = run_cli(home, &command);
            assert!(result.status.success(), "{:?}", result.stderr);
        };
        for name in ["first", "second"] {
            cli(&[
                "provider",
                "add",
                name,
                "--protocol",
                "anthropic",
                "--base-url",
                &format!("{upstream}/{name}"),
                "--api-key",
                "mock",
                "--models",
                "m",
            ]);
        }
        cli(&[
            "group",
            "add",
            "mock",
            "--models",
            "first/m,second/m",
            "--strategy",
            "failover",
        ]);
    }
    let app = Router::new().fallback(move |req: Request| {
        hits.fetch_add(1, Ordering::SeqCst);
        async move {
            if pool {
                if req.uri().path() == "/first/v1/messages" {
                    return StatusCode::TOO_MANY_REQUESTS.into_response();
                }
                assert_eq!(req.uri().path(), "/second/v1/messages");
                return Json(
                    json!({"id":"msg_1","type":"message","role":"assistant","model":"m",
                    "content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn",
                    "usage":{"input_tokens":1,"output_tokens":1}}),
                )
                .into_response();
            }
            let bytes = to_bytes(req.into_body(), 1024 * 1024).await.unwrap();
            ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut gateway = Gateway::launch(
        &["--upstream", &upstream],
        &[
            "--max-attempts",
            "3",
            "--retries",
            "2",
            "--duplicate-window-ms",
            "0",
            "--max-task-requests",
            "1",
        ],
        &[
            ("MAGPIE_RUST_HOME", home.to_str().unwrap()),
            (
                "MAGPIE_RUST_SESSION_STORE_PATH",
                home.join("sessions.json").to_str().unwrap(),
            ),
        ],
    )
    .await;
    gateway._upstream = Some(server);
    gateway
}

#[test]
fn check_and_failed_writes_leave_the_existing_policy_intact() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join("input.json");
    let file = path.to_str().unwrap();
    fs::write(&path, OPTIONS).unwrap();
    assert!(guard(home, &["check", file]).status.success());
    assert_eq!(guard(home, &["status"]).stdout, b"guard off\n");
    install(home, OPTIONS);
    let installed = home.join(".config/magpie-rust/magpie-rust.env.block-patterns.json");
    for invalid in [
        r#"  [["NEW"]]"#.to_string(),
        r#"[["NEW"],[],false,""]"#.to_string(),
        r#"{"words":["NEW"],"words":["OLD"]}"#.to_string(),
        r#"{"patterns":["a++"]}"#.to_string(),
        r#"{"patterns":["a{2}+"]}"#.to_string(),
        r#"{"patterns":["a??+"]}"#.to_string(),
        r#"{"patterns":["a+?{2}"]}"#.to_string(),
        r#"{"patterns":["a{2,4}*"]}"#.to_string(),
        r#"{"words":["NEW"],"patterns":["a++"]}"#.to_string(),
        r#"{"patterns":["^[\\w\\xFF]+$"]}"#.to_string(),
        r#"{"patterns":["^[\\w\\u00FF]+$"]}"#.to_string(),
        r#"{"patterns":["^[\\w中]+$"]}"#.to_string(),
        r#"{"patterns":["a*??"]}"#.to_string(),
        r#"{"words":["private"],"patterns":["(?=private)"]}"#.to_string(),
        " ".repeat(32 * 1024 + 1),
    ] {
        fs::write(&path, invalid).unwrap();
        for command in ["check", "on"] {
            let output = guard(home, &[command, file]);
            assert!(!output.status.success());
            assert!(!String::from_utf8_lossy(&output.stderr).contains("private"));
        }
        assert_eq!(fs::read_to_string(&installed).unwrap(), OPTIONS);
    }
    let lazy = r#"{"patterns":["a{2,4}?b+?"]}"#;
    fs::write(&path, lazy).unwrap();
    assert!(guard(home, &["check", file]).status.success());
    assert_eq!(fs::read_to_string(&installed).unwrap(), OPTIONS);
    assert!(guard(home, &["on", file]).status.success());
    assert_eq!(fs::read_to_string(&installed).unwrap(), lazy);
    fs::write(&installed, r#"{"patterns":["(unclosed"]}"#).unwrap();
    assert!(!guard(home, &["status"]).status.success());
    let startup = run_cli(
        home,
        &[
            "--home",
            home.to_str().unwrap(),
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            "http://127.0.0.1:1",
        ],
    );
    assert!(!startup.status.success());
    assert!(String::from_utf8_lossy(&startup.stderr).contains("guard regex"));
    assert!(guard(home, &["off"]).status.success());
}

#[tokio::test]
async fn installed_word_class_escapes_survive_restart() {
    for (options, prompt) in [
        (r#"{"patterns":["^[\\w\\u0041]+$"]}"#, "A"),
        (r#"{"patterns":["^[\\w\\\\u]+$"]}"#, "\\"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        // Use the original installed bytes directly, without rewriting the rules.
        let installed = home.join(".config/magpie-rust/magpie-rust.env.block-patterns.json");
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(&installed, options).unwrap();
        assert!(guard(home, &["status"]).status.success());
        assert!(
            guard(home, &["check", installed.to_str().unwrap()])
                .status
                .success()
        );
        let hits = Arc::new(AtomicUsize::new(0));
        let gateway = start(home, hits.clone()).await;
        let http = client();
        for (text, expected, count) in [
            (prompt, StatusCode::BAD_REQUEST, 0),
            ("!", StatusCode::OK, 1),
        ] {
            let response = http
                .post(gateway.url(CHAT))
                .json(&json!({"model":"m","messages":[{"role":"user","content":text}]}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
            assert_eq!(hits.load(Ordering::SeqCst), count);
        }
        assert_eq!(fs::read_to_string(installed).unwrap(), options);
    }
}

#[tokio::test]
async fn group_conversion_and_failover_only_run_for_clean_requests() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), OPTIONS);
    let hits = Arc::new(AtomicUsize::new(0));
    let gateway = start_mock(dir.path(), hits.clone(), true).await;
    let url = gateway.url("/v1beta/models/group/mock:generateContent");
    let http = client();
    let send = |text: &str| {
        http.post(&url)
            .json(&json!({"contents":[{"role":"user","parts":[{"text":text}]}]}))
            .send()
    };
    let blocked = send("机密é").await.unwrap();
    assert_eq!(blocked.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        blocked.json::<Value>().await.unwrap()["error"]["code"],
        "block_patterns"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let clean = send("hello").await.unwrap();
    assert_eq!(clean.status(), StatusCode::OK);
    assert_eq!(
        clean.json::<Value>().await.unwrap()["candidates"][0]["content"]["parts"][0]["text"],
        "ok"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn blocks_preexisting_local_response_history() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let turns = json!([{"role":"user","content":[{"type":"input_text","text":"机密é"}]}]);
    let stored = json!({
        "responses": {
            "old": {"id":"old", "input_items":turns, "output_items":[], "created_unix_ms":now, "last_access_unix_ms":now},
            "next": {"id":"next", "previous_response_id":"old", "input_items":[], "output_items":[], "created_unix_ms":now, "last_access_unix_ms":now}
        },
        "conversations": {
            "conv": {"id":"conv","items":turns,"last_access_unix_ms":now}
        }
    });
    fs::write(home.join("sessions.json"), stored.to_string()).unwrap();
    install(home, OPTIONS);
    let hits = Arc::new(AtomicUsize::new(0));
    let gateway = start(home, hits.clone()).await;
    let status = client()
        .get(gateway.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(status["sessions"]["responses"], 2, "{}", status["sessions"]);
    for body in [
        json!({"model":"m","input":"clean","previous_response_id":"next"}),
        json!({"model":"m","input":"clean","conversation":{"id":"conv"}}),
    ] {
        let response = client()
            .post(gateway.url("/bridge/v1/responses"))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            "block_patterns"
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn rejects_before_routing_conversion_and_task_admission() {
    let dir = tempfile::tempdir().unwrap();
    install(dir.path(), OPTIONS);
    let hits = Arc::new(AtomicUsize::new(0));
    let gateway = start(dir.path(), hits.clone()).await;
    let http = client();
    let messages = json!({"model":"m","max_tokens":1,"messages":[
        {"role":"user","content":[{"type":"text","text":"fine"},{"type":"text","text":"机密é"}]},
        {"role":"assistant","content":"ok"},{"role":"user","content":"clean"}
    ]});
    let responses = json!({"model":"m","input":[{"role":"user","content":[
        {"type":"input_text","text":"fine"},{"type":"input_text","text":"电话555-1234号码"}
    ]}]});
    let gemini = json!({"contents":[{"role":"user","parts":[{"text":"fine"},{"text":"机密é"}]}]});
    let roleless = json!({"model":"m","input":[{"content":"机密é"}]});
    let message = json!({"model":"m","input":[{"type":"message","content":"机密é"}]});
    for (path, body) in [
        ("/v1/messages", &messages),
        ("/v1/messages/", &messages),
        (CHAT, &messages),
        ("/v1/chat/completions/", &messages),
        ("/v1/responses", &roleless),
        ("/v1/responses/", &message),
        ("/agent/check/v1beta/models/m:generateContent", &gemini),
        (
            "/agent/check/v1beta/models/m:streamGenerateContent/?alt=sse",
            &gemini,
        ),
        ("/bridge/v1/chat/completions/", &messages),
        ("/agent/codex/v1/responses", &responses),
        ("/v1beta/models/m:generateContent", &gemini),
        ("/v1/models/m:streamGenerateContent?alt=sse", &gemini),
        ("/bridge/v1/messages", &messages),
        ("/bridge/v1/chat/completions", &messages),
        ("/bridge/v1/responses", &responses),
    ] {
        let response = http
            .post(gateway.url(path))
            .header("x-magpie-task-id", "guard-test")
            .json(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(response.headers()["x-should-retry"], "false");
        let error = response.json::<Value>().await.unwrap();
        assert_eq!(error["error"]["code"], "block_patterns", "{path}");
        assert_eq!(
            error["error"]["message"],
            "Request blocked by block-patterns."
        );
        assert!(!error.to_string().contains("机密"));
        assert!(!error.to_string().contains("555-1234"));
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
    let recent = http
        .get(gateway.url("/api/recent"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(recent.contains("block_patterns"));
    assert!(!recent.contains("机密") && !recent.contains("555-1234"));
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    serde_json::to_writer(&mut gzip, &messages).unwrap();
    let response = http
        .post(gateway.url(CHAT))
        .header(header::CONTENT_ENCODING, "gzip")
        .body(gzip.finish().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"]["code"],
        "block_patterns"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    for (path, raw, encoding) in [
        ("/v1beta/models/m:generateContent", "invalid", "identity"),
        ("/bridge/v1/messages", "[]", "identity"),
        (CHAT, "{}", "gzip"),
    ] {
        let response = http
            .post(gateway.url(path))
            .header(header::CONTENT_ENCODING, encoding)
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.json::<Value>().await.unwrap()["error"]["code"],
            if encoding == "gzip" {
                "invalid_request_gzip"
            } else {
                "guard_unscannable"
            }
        );
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
    let clean =
        r#"{ "messages":[{"role":"user","content":"ok"},{"role":"assistant","content":"机密é"}] }"#;
    let response = http
        .post(gateway.url(CHAT))
        .header("x-magpie-task-id", "guard-test")
        .header(header::CONTENT_TYPE, "application/json")
        .body(clean)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.text().await.unwrap(), clean);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn off_restores_default_passthrough_and_custom_messages_are_static() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let hits = Arc::new(AtomicUsize::new(0));
    let raw = r#"{ "messages": [{"role":"user","content":"private"}] }"#;
    let http = client();
    for stage in ["default", "on", "off"] {
        match stage {
            "on" => install(home, r#"{"words":["private"],"message":"Denied."}"#),
            "off" => assert!(guard(home, &["off"]).status.success()),
            _ => (),
        }
        let gateway = start(home, hits.clone()).await;
        let response = http
            .post(gateway.url(CHAT))
            .header(header::CONTENT_TYPE, "application/json")
            .body(raw)
            .send()
            .await
            .unwrap();
        if stage == "on" {
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(
                response.json::<Value>().await.unwrap()["error"]["message"],
                "Denied."
            );
            assert_eq!(hits.load(Ordering::SeqCst), 1);
        } else {
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.text().await.unwrap(), raw);
        }
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
#[ignore = "local loopback latency measurement"]
async fn latency() {
    let dir = tempfile::tempdir().unwrap();
    let http = client();
    let body =
        json!({"model":"m","messages":[{"role":"user","content":"hello world ".repeat(1024)}]})
            .to_string();
    let hits = Arc::new(AtomicUsize::new(0));
    for mode in ["off", "on", "on", "off"] {
        if mode == "on" {
            install(dir.path(), OPTIONS);
        } else {
            assert!(guard(dir.path(), &["off"]).status.success());
        }
        let mut gateway = start(dir.path(), hits.clone()).await;
        let mut samples = Vec::new();
        for i in 0..550 {
            let start = Instant::now();
            let response = http
                .post(gateway.url(CHAT))
                .header(header::CONTENT_TYPE, "application/json")
                .body(body.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.bytes().await.unwrap().len(), body.len());
            if i >= 50 {
                samples.push(start.elapsed().as_micros());
            }
            event_kind(&mut gateway.events, "request").await;
        }
        samples.sort_unstable();
        println!(
            "{mode} {} bytes p50={}us p95={}us",
            body.len(),
            samples[249],
            samples[474]
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2200);
}
