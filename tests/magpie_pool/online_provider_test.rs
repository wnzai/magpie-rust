use super::*;
use std::os::unix::fs::PermissionsExt;
use tokio::sync::{Notify, mpsc};

const PATH: &str = "/api/provider/test";

fn probe(home: &Path, model: &str, slot: &str) -> Output {
    probe_route(home, "pool", model, slot)
}

fn probe_route(home: &Path, provider: &str, model: &str, slot: &str) -> Output {
    let output = run_bin(
        magpie_bin(),
        home,
        &[
            "provider",
            "test",
            provider,
            "--online",
            "--model",
            model,
            "--key-slot",
            slot,
        ],
        &[],
    );
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("fixture-private"));
    }
    output
}

fn configure(home: &Path, url: &str) {
    run_ok(
        home,
        &[
            "provider",
            "add",
            "pool",
            "--protocol",
            "openai-responses",
            "--base-url",
            url,
            "--models",
            "fixture-model,unpriced-model",
            "--api-key",
            "fixture-private-first",
            "--api-keys",
            "fixture-private-second",
        ],
        &[],
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn online_provider_test_is_authenticated_pinned_and_accounted_once() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/gateway", listener.local_addr().unwrap());
    let (hits, mut received) = mpsc::unbounded_channel();
    let release = Arc::new(Notify::new());
    let mode = Arc::new(AtomicUsize::new(200));
    let app = Router::new().fallback({
        let release = release.clone();
        let mode = mode.clone();
        move |req: Request| {
            let hits = hits.clone();
            let release = release.clone();
            let mode = mode.clone();
            async move {
                let (parts, body) = req.into_parts();
                let payload: Value = serde_json::from_slice(&to_bytes(body, 4096).await.unwrap()).unwrap();
                let slot = match parts.headers["authorization"].as_bytes() {
                    b"Bearer fixture-private-first" => 1,
                    b"Bearer fixture-private-second" => 2,
                    _ => 0,
                };
                let test = payload["max_output_tokens"] == 16;
                if test {
                    assert_eq!(parts.uri.path(), "/gateway/v1/responses");
                    assert_eq!(payload["stream"], false);
                    assert_eq!(payload["store"], false);
                }
                assert!(!parts.headers.contains_key("x-magpie-local-token"));
                let status = mode.load(Ordering::Relaxed);
                hits.send((slot, payload["model"].as_str().unwrap().to_owned(), test)).unwrap();
                if test && status == 201 {
                    release.notified().await;
                }
                if status == 429 {
                    return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "120")],
                        Json(json!({"error":"fixture-private-error"}))).into_response();
                }
                if status == 503 {
                    return (StatusCode::SERVICE_UNAVAILABLE,
                        Json(json!({"error":"fixture-private-error"}))).into_response();
                }
                let mut response = json!({
                    "object":"response", "status":"completed",
                    "model": payload["model"],
                    "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"fixture-private-result"}]}],
                    "usage":{"input_tokens":12,"output_tokens":4}
                });
                if status == 202 {
                    response["model"] = json!("fixture-private-wrong-model");
                } else if status == 203 {
                    response.as_object_mut().unwrap().remove("model");
                }
                Json(response).into_response()
            }
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    configure(home.path(), &url);
    run_ok(
        home.path(),
        &[
            "price",
            "set",
            "pool/fixture-model",
            "--input",
            "10",
            "--output",
            "20",
        ],
        &[],
    );
    let gateway = RunningGateway::start(home.path(), &[], &[("MAGPIE_RUST_RETRIES", "4")]).await;
    let dir = home.path().join(".config/magpie-rust/live-gateways");
    let record = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    let endpoint: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let token = endpoint["token"].as_str().unwrap();
    let http = http_client();
    let request = || http.post(gateway.url(PATH));
    let data = json!({"provider":"pool","model":"fixture-model","key_slot":1});
    for request in [
        request(),
        request().header("x-magpie-local-token", "wrong"),
        request().header("x-magpie-key", "caller-key"),
        request()
            .header("x-magpie-local-token", token)
            .header("host", "example.invalid"),
        request()
            .header("x-magpie-local-token", token)
            .header("origin", "https://example.invalid"),
    ] {
        assert_eq!(
            request.json(&data).send().await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    for field in ["url", "api_key", "input", "online", "messages"] {
        let mut invalid = data.clone();
        invalid[field] = json!("fixture-private-extra");
        assert_eq!(
            request()
                .header("x-magpie-local-token", token)
                .json(&invalid)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    for body in [
        r#"{"provider":"pool","model":"fixture-model","key_slot":1,"key_slot":2}"#,
        r#"["pool","fixture-model",1]"#,
    ] {
        assert_eq!(
            request()
                .header("x-magpie-local-token", token)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    for (model, slot) in [
        ("missing", "1"),
        ("fixture-model", "0"),
        ("fixture-model", "3"),
    ] {
        assert!(!probe(home.path(), model, slot).status.success());
    }
    let offline = run_bin(
        magpie_bin(),
        home.path(),
        &[
            "provider",
            "test",
            "pool",
            "--model",
            "fixture-model",
            "--key-slot",
            "1",
        ],
        &[],
    );
    assert!(!offline.status.success());
    assert!(received.try_recv().is_err());
    for slot in [1, 2] {
        let output = probe(home.path(), "fixture-model", &slot.to_string());
        assert!(output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["attempts"], 1);
        assert_eq!(report["ledger_persisted"], true);
        assert_eq!(report["input_tokens"], 12);
        assert_eq!(report["output_tokens"], 4);
        assert!((report["cost_usd"].as_f64().unwrap() - 0.0002).abs() < 1e-9);
        assert_eq!(
            received.try_recv().unwrap(),
            (slot, "fixture-model".into(), true)
        );
    }
    let output = probe(home.path(), "unpriced-model", "2");
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["priced"], false);
    assert!(report["cost_usd"].is_null());
    assert_eq!(
        received.try_recv().unwrap(),
        (2, "unpriced-model".into(), true)
    );
    mode.store(201, Ordering::Relaxed);
    let path = home.path().to_path_buf();
    let waiting = tokio::task::spawn_blocking(move || probe(&path, "fixture-model", "2"));
    assert_eq!(
        timeout(Duration::from_secs(5), received.recv())
            .await
            .unwrap()
            .unwrap(),
        (2, "fixture-model".into(), true)
    );
    let mut concurrent = tokio::task::JoinSet::new();
    for index in 0..4 {
        let normal = http
            .post(gateway.url("/v1/responses"))
            .json(
                &json!({"model":"pool/fixture-model","input":format!("ordinary request {index}")}),
            )
            .timeout(Duration::from_secs(3));
        concurrent.spawn(async move {
            let response = normal.send().await.unwrap();
            assert!(response.status().is_success());
            let _ = response.bytes().await.unwrap();
        });
    }
    for _ in 0..8 {
        let competing = request().header("x-magpie-local-token", token).json(&data);
        concurrent.spawn(async move {
            assert_eq!(
                competing.send().await.unwrap().status(),
                StatusCode::CONFLICT
            );
        });
    }
    timeout(Duration::from_secs(5), concurrent.join_all())
        .await
        .unwrap();
    for _ in 0..4 {
        assert_eq!(
            received.try_recv().unwrap(),
            (1, "fixture-model".into(), false)
        );
    }
    assert!(received.try_recv().is_err());
    release.notify_one();
    assert!(waiting.await.unwrap().status.success());
    // A caller may disappear after the upstream has accepted a billable request.
    let disconnected = tokio::spawn(
        request()
            .header("x-magpie-local-token", token)
            .json(&data)
            .send(),
    );
    assert_eq!(
        timeout(Duration::from_secs(5), received.recv())
            .await
            .unwrap()
            .unwrap(),
        (1, "fixture-model".into(), true)
    );
    // The online test outlives the caller. Its journal row is visible before
    // flush finishes and the exclusive test lock is dropped. Slot zero can
    // only fail locally, so it can observe admission without billing a probe.
    let admission = || async {
        let response = request()
            .header("x-magpie-local-token", token)
            .json(&json!({"provider":"pool","model":"fixture-model","key_slot":0}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        response.json::<Value>().await.unwrap()
    };
    assert_eq!(admission().await["error"], "connection test already active");
    disconnected.abort();
    assert!(disconnected.await.unwrap_err().is_cancelled());
    release.notify_one();
    let journal = home.path().join(".config/magpie-rust/usage.jsonl");
    timeout(Duration::from_secs(5), async {
        loop {
            match admission().await["error"].as_str() {
                Some("invalid API key slot") => break,
                Some("connection test already active") => {}
                _ => panic!("unexpected connection test admission result"),
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(fs::read_to_string(&journal).unwrap().lines().count(), 9);
    assert!(received.try_recv().is_err());
    for (code, slot) in [(503, 1), (202, 2), (203, 1), (429, 1)] {
        mode.store(code, Ordering::Relaxed);
        let output = probe(home.path(), "fixture-model", &slot.to_string());
        assert!(!output.status.success());
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        if matches!(code, 202 | 203) {
            assert_eq!(
                report["model_status"],
                if code == 202 { "mismatch" } else { "missing" }
            );
            assert_eq!(report["model_verified"], false);
            assert_eq!(report["input_tokens"], 12);
            assert_eq!(report["output_tokens"], 4);
            assert_eq!(report["priced"], false);
            assert!(report["cost_usd"].is_null());
        }
        assert_eq!(
            received.try_recv().unwrap(),
            (slot, "fixture-model".into(), true)
        );
        assert!(received.try_recv().is_err());
    }
    mode.store(200, Ordering::Relaxed);
    assert!(!probe(home.path(), "fixture-model", "1").status.success());
    assert!(probe(home.path(), "fixture-model", "2").status.success());
    assert_eq!(
        received.try_recv().unwrap(),
        (2, "fixture-model".into(), true)
    );
    assert!(received.try_recv().is_err());
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--offline", "--json"], &[])).unwrap();
    assert_eq!(quota["totals"]["requests"], 14);
    assert_eq!(quota["by_account"]["pool (key1/2)"]["requests"], 9);
    assert_eq!(quota["by_account"]["pool (key2/2)"]["requests"], 5);
    assert_eq!(quota["totals"]["errors"], 4);
    assert_eq!(quota["totals"]["input_tokens"], 144);
    assert_eq!(quota["totals"]["output_tokens"], 48);
    assert_eq!(quota["totals"]["unpriced_requests"], 3);
    assert!(!quota.to_string().contains("fixture-private"));
    fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!probe(home.path(), "fixture-model", "1").status.success());
    assert_eq!(
        request()
            .header("x-magpie-local-token", token)
            .json(&data)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert!(received.try_recv().is_err());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn online_provider_test_applies_gateway_limits_and_rejects_ambiguous_profiles() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let app = Router::new().fallback(move |req: Request| {
        let counter = counter.clone();
        async move {
            if req.method() == "POST" {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            StatusCode::SERVICE_UNAVAILABLE
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    configure(home.path(), &url);
    let reject = |policy: &str| {
        assert!(!probe(home.path(), "fixture-model", "1").status.success());
        assert_eq!(hits.load(Ordering::Relaxed), 0, "{policy}");
    };
    for args in [
        &["--max-request-bytes", "1"][..],
        &["--max-task-input-bytes", "1"],
        &["--require-key-local"],
        &["--share"],
        &["--privacy"],
    ] {
        let _gateway = RunningGateway::start(home.path(), args, &[]).await;
        reject(args[0]);
    }
    let control = home.path().join("control");
    fs::create_dir(&control).unwrap();
    fs::write(control.join("magpie-rust.gate"), "paused 1").unwrap();
    {
        let _gateway = RunningGateway::start(
            home.path(),
            &["--control-dir", control.to_str().unwrap()],
            &[],
        )
        .await;
        reject("gate");
    }
    {
        let _first = RunningGateway::start(home.path(), &[], &[]).await;
        let _second = RunningGateway::start(home.path(), &[], &[]).await;
        reject("multiple");
    }
    let guard = home.path().join("guard.json");
    fs::write(&guard, json!({"words":["Say OK"]}).to_string()).unwrap();
    run_ok(home.path(), &["guard", "on", guard.to_str().unwrap()], &[]);
    {
        let _gateway = RunningGateway::start(home.path(), &[], &[]).await;
        reject("guard");
    }
    run_ok(home.path(), &["guard", "off"], &[]);
    let _gateway = RunningGateway::start(home.path(), &[], &[]).await;
    run_ok(
        home.path(),
        &["provider", "update", "pool", "--quota-limit", "1"],
        &[],
    );
    reject("quota");
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn online_provider_test_respects_imported_account_catalog() {
    use sha2::{Digest, Sha256};
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let app = Router::new().fallback(move |req: Request| {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::Relaxed);
            let data: Value = serde_json::from_slice(&to_bytes(req.into_body(), 4096).await.unwrap()).unwrap();
            assert_eq!(data["model"], "fixture-model");
            Json(json!({
                "status":"completed", "model":"fixture-model",
                "output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"fixture-private-result"}]}],
                "usage":{"input_tokens":12,"output_tokens":4}
            }))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let source = home.path().join("providers.json");
    let first = "fixture-private-first";
    let second = "fixture-private-second";
    let account = |key: &str| format!("{:x}", Sha256::digest(key.as_bytes()))[..10].to_string();
    fs::write(
        &source,
        json!([{
            "id":"pool", "responses":url, "key":first, "keys":[{"key":second}],
            "models":["fixture-model"],
            "accountModels":{(account(first)):["fixture-model"],(account(second)):["fixture-model"]}
        }])
        .to_string(),
    )
    .unwrap();
    let imported = run_ok(
        home.path(),
        &[
            "import-magpie",
            "--from",
            source.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert!(!imported.contains("fixture-private"));
    run_ok(
        home.path(),
        &["provider", "alias", "add", "work", "pool"],
        &[],
    );
    let path = home.path().join(".config/magpie-rust/magpie.json");
    let mut registry: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    // Before scoped imports the catalog is the only restriction. With scopes,
    // simulate an editable catalog widened beyond the original account grant.
    let scoped = registry["imported_scopes"]["pool"].is_object();
    if scoped {
        registry["providers"]["pool"]["models"] = json!(["fixture-model", "excluded"]);
        fs::write(&path, registry.to_string()).unwrap();
    }
    let gateway = RunningGateway::start(home.path(), &[], &[]).await;
    for slot in ["1", "2"] {
        for (provider, model) in [
            ("pool", "excluded"),
            ("work", "excluded"),
            ("work", "fixture-model"),
        ] {
            let rejected = probe_route(home.path(), provider, model, slot);
            assert!(!rejected.status.success());
            assert!(rejected.stdout.is_empty());
        }
    }
    if scoped {
        let mut changed = registry.clone();
        changed["providers"]["pool"]["api_key"] = json!("fixture-private-replaced");
        fs::write(&path, changed.to_string()).unwrap();
        for slot in ["1", "2"] {
            assert!(!probe(home.path(), "fixture-model", slot).status.success());
        }
        fs::write(&path, registry.to_string()).unwrap();
    }
    assert_eq!(hits.load(Ordering::Relaxed), 0);
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--offline", "--json"], &[])).unwrap();
    assert_eq!(quota["totals"]["requests"], 0);
    let normal = http_client()
        .post(gateway.url("/v1/responses"))
        .json(&json!({"model":"pool/fixture-model","input":"ordinary request"}))
        .send()
        .await
        .unwrap();
    assert!(normal.status().is_success());
    let _ = normal.bytes().await.unwrap();
    assert!(probe(home.path(), "fixture-model", "2").status.success());
    assert_eq!(hits.load(Ordering::Relaxed), 2);
    let quota: Value =
        serde_json::from_str(&run_ok(home.path(), &["quota", "--offline", "--json"], &[])).unwrap();
    assert_eq!(quota["totals"]["requests"], 2);
    assert_eq!(quota["by_account"]["pool (key1/2)"]["requests"], 1);
    assert_eq!(quota["by_account"]["pool (key2/2)"]["requests"], 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn online_provider_test_never_posts_to_legacy_gateway() {
    let home = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let dir = home.path().join(".config/magpie-rust/live-gateways");
    fs::create_dir_all(&dir).unwrap();
    let pid = std::process::id();
    let stem = dir.join(format!("{pid}-{}", address.port()));
    let lock = fs::File::create(stem.with_extension("lock")).unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    let record = stem.with_extension("json");
    fs::write(
        &record,
        json!({"pid":pid,"address":address.to_string(),"token":"fixture-private-token"})
            .to_string(),
    )
    .unwrap();
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();
    let output = probe(home.path(), "fixture-model", "1");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unsupported"));
    assert!(
        timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err()
    );
}
