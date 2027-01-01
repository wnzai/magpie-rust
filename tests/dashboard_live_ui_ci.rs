use axum::{Router, routing::post};
use serde_json::{Value, json};
use std::{process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::Command,
    sync::Notify,
    time::timeout,
};

#[tokio::test]
async fn dashboard_tracks_live_requests() {
    let home = tempfile::tempdir().unwrap();
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        // Retain OS runtime variables (notably SystemRoot and TEMP on Windows).
        for key in std::env::vars_os().map(|(name, _)| name) {
            if key.to_string_lossy().starts_with("MAGPIE_") {
                cmd.env_remove(key);
            }
        }
        for key in [
            "CODEX_HOME",
            "CLAUDE_CONFIG_DIR",
            "XDG_CONFIG_HOME",
            "OPENCODE_CONFIG",
            "GEMINI_CLI_HOME",
        ] {
            cmd.env_remove(key);
        }
        cmd.env("USERPROFILE", home.path())
            .env("APPDATA", home.path().join("AppData/Roaming"))
            .env("LOCALAPPDATA", home.path().join("AppData/Local"))
            .env("HOME", home.path())
            .arg("--home")
            .arg(home.path());
        cmd
    };
    let doctor = command()
        .args(["doctor", "--clients-only", "--json"])
        .output()
        .await
        .unwrap();
    assert!(doctor.status.success());
    let report: Value = serde_json::from_slice(&doctor.stdout).unwrap();
    let paths = report["client_paths"].as_object().unwrap();
    assert!(!paths.is_empty());
    for p in paths.values() {
        assert!(std::path::Path::new(p.as_str().unwrap()).starts_with(home.path()));
    }

    // Hold the response until both snapshots have been read, even on a busy CI host.
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = upstream.local_addr().unwrap();
    let route = post({
        let started = entered.clone();
        let ready = release.clone();
        move || async move {
            started.notify_one();
            ready.notified().await;
            axum::Json(json!({"id":"x","object":"chat.completion"}))
        }
    });
    let app = Router::new().route("/v1/chat/completions", route);
    let server = tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });
    let mut gateway = command()
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &format!("http://{address}"),
            "--openai-api-key",
            "sk-test",
        ])
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(gateway.stderr.take().unwrap()).lines();
    // Startup diagnostics may precede the structured listening event.
    let address = timeout(Duration::from_secs(15), async {
        let mut last = String::new();
        while let Some(line) = lines.next_line().await.expect("read gateway stderr") {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["event"] == "listening"
            {
                return event["address"]
                    .as_str()
                    .expect("missing listening address")
                    .parse::<std::net::SocketAddr>()
                    .expect("invalid listening address");
            }
            last = line;
        }
        panic!("gateway exited before listening, last diagnostic: {last}");
    })
    .await
    .expect("gateway did not listen within 15s");
    assert!(address.ip().is_loopback() && address.port() != 0);
    let base = format!("http://{address}");
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let page = client
        .get(format!("{base}/dashboard"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    for directive in [
        "default-src 'none'",
        "frame-ancestors 'none'",
        "base-uri 'none'",
    ] {
        assert!(csp.contains(directive));
    }
    let html = page.text().await.unwrap();
    for color in ["#F4EFE6", "#14110E"] {
        assert!(!html.to_uppercase().contains(color));
    }
    for marker in [
        "snapshot.in_flight",
        "snapshot.in_flight_breakdown",
        "by_provider",
        "by_client",
        "slot.textContent",
        "aria-live=\"polite\"",
        "id=\"flight-count\"",
    ] {
        assert!(html.contains(marker), "{marker}");
    }
    let flight = html
        .split_once("function renderFlight(")
        .unwrap()
        .1
        .split_once("function renderStatusPanels(")
        .unwrap()
        .0;
    assert!(!flight.contains("innerHTML"));
    let request = tokio::spawn(
        client
            .post(format!("{base}/v1/chat/completions"))
            .header("user-agent", "Codex")
            .body("{}")
            .send(),
    );
    timeout(Duration::from_secs(10), entered.notified())
        .await
        .unwrap();
    let mut request = Some(request);
    for count in [1, 0] {
        for path in ["/api/status", "/api/quota?window=today&offline=false"] {
            let data: Value = client
                .get(format!("{base}{path}"))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(data["in_flight"], count);
            for key in ["by_provider", "by_client"] {
                let slots = data["in_flight_breakdown"][key].as_object().unwrap();
                assert_eq!(slots.len(), count);
                for (name, value) in slots {
                    assert!(!name.is_empty());
                    assert_eq!(value, 1);
                }
            }
        }
        if count == 1 {
            release.notify_one();
            let response = request
                .take()
                .unwrap()
                .await
                .unwrap()
                .unwrap()
                .error_for_status()
                .unwrap();
            response.bytes().await.unwrap();
        }
    }

    gateway.kill().await.unwrap();
    server.abort();
}

#[tokio::test]
async fn sse_legacy_omits_inflight_id_and_metadata_only_chunk_does_not_trigger_ttfb() {
    use axum::body::Body;
    use axum::http::header;
    use futures_util::StreamExt;

    let home = tempfile::tempdir().unwrap();
    let role_sent = Arc::new(Notify::new());
    let release_content = Arc::new(Notify::new());
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = upstream.local_addr().unwrap();

    let role_sent_clone = role_sent.clone();
    let release_content_clone = release_content.clone();
    let route = post(move || {
        let role_sent = role_sent_clone.clone();
        let release_content = release_content_clone.clone();
        async move {
            let stream = async_stream::stream! {
                let role_frame = "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}\n\n";
                yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(role_frame.as_bytes()));
                role_sent.notify_one();
                release_content.notified().await;
                let content_frame = "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello real content\"}}]}\n\n";
                yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(content_frame.as_bytes()));
                let done_frame = "data: [DONE]\n\n";
                yield Ok::<_, std::io::Error>(axum::body::Bytes::from_static(done_frame.as_bytes()));
            };
            (
                [(header::CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(stream),
            )
        }
    });
    let app = Router::new().route("/v1/chat/completions", route);
    let server = tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for key in std::env::vars_os().map(|(name, _)| name) {
        if key.to_string_lossy().starts_with("MAGPIE_") {
            cmd.env_remove(key);
        }
    }
    let mut gateway = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .arg("--home")
        .arg(home.path())
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--upstream",
            &format!("http://{up_addr}"),
            "--openai-api-key",
            "sk-test",
        ])
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(gateway.stderr.take().unwrap()).lines();
    let address = timeout(Duration::from_secs(15), async {
        while let Some(line) = lines.next_line().await.expect("stderr") {
            if let Ok(event) = serde_json::from_str::<Value>(&line)
                && event["event"] == "listening"
            {
                return event["address"]
                    .as_str()
                    .unwrap()
                    .parse::<std::net::SocketAddr>()
                    .unwrap();
            }
        }
        panic!("gateway exited before listening");
    })
    .await
    .unwrap();
    let base = format!("http://{address}");
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });

    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();

    // Start legacy SSE (omitted live) and explicit live=0 SSE before sending request.
    let legacy_default = client
        .get(format!("{base}/api/events?stream=true"))
        .send()
        .await
        .unwrap();
    let legacy_zero = client
        .get(format!("{base}/api/events?stream=true&live=0"))
        .send()
        .await
        .unwrap();
    let mut s_default = legacy_default.bytes_stream();
    let mut s_zero = legacy_zero.bytes_stream();

    // Launch streaming request that pauses after the role-only metadata frame.
    let req_task = tokio::spawn({
        let client = client.clone();
        let base = base.clone();
        async move {
            let resp = client
                .post(format!("{base}/v1/chat/completions"))
                .header("content-type", "application/json")
                .header("user-agent", "Codex")
                .json(&json!({"model": "gpt-5.5", "stream": true, "messages": [{"role": "user", "content": "hi"}]}))
                .send()
                .await
                .unwrap();
            let _ = resp.bytes().await.unwrap();
        }
    });

    timeout(Duration::from_secs(5), role_sent.notified())
        .await
        .unwrap();
    // Wait briefly so the gateway observes the role-only SSE chunk.
    tokio::time::sleep(Duration::from_millis(250)).await;

    let st_during_meta: Value = client
        .get(format!("{base}/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let inflight = st_during_meta["in_flight_requests"].as_array().unwrap();
    assert_eq!(inflight.len(), 1);
    assert!(
        inflight[0]["bytes_out"].as_u64().unwrap_or(0) > 0,
        "expected bytes_out > 0 after role frame: {}",
        inflight[0]
    );
    assert_eq!(
        inflight[0]["est_output_tokens"], 0,
        "metadata-only frame must not produce est_output_tokens: {}",
        inflight[0]
    );
    assert!(
        inflight[0]["ttfb_ms"].is_null(),
        "metadata-only frame must not lock ttfb_ms: {}",
        inflight[0]
    );

    release_content.notify_one();
    req_task.await.unwrap();

    // Read the first SSE event from both legacy streams and verify no `inflight_id` appears.
    let first_default = timeout(Duration::from_secs(5), s_default.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first_zero = timeout(Duration::from_secs(5), s_zero.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let wire_default = String::from_utf8_lossy(&first_default);
    let wire_zero = String::from_utf8_lossy(&first_zero);
    assert!(wire_default.contains("event: request"));
    assert!(
        !wire_default.contains("inflight_id"),
        "default SSE must omit inflight_id: {wire_default}"
    );
    assert!(
        !wire_zero.contains("inflight_id"),
        "live=0 SSE must omit inflight_id: {wire_zero}"
    );
    assert_eq!(
        wire_default, wire_zero,
        "default SSE and live=0 SSE must be byte-for-byte identical"
    );

    gateway.kill().await.unwrap();
    server.abort();
}
