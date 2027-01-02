use std::{
    fs,
    io::{BufRead, BufReader},
    net::{SocketAddr, TcpListener as StdTcpListener},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader as TokioBufReader},
    net::TcpListener,
    sync::oneshot,
};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn clean_cmd(home: &Path) -> Command {
    let mut cmd = Command::new(bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_")
            || matches!(
                k.as_str(),
                "XDG_CONFIG_HOME"
                    | "XDG_DATA_HOME"
                    | "APPDATA"
                    | "HTTPS_PROXY"
                    | "https_proxy"
                    | "HTTP_PROXY"
                    | "http_proxy"
                    | "ALL_PROXY"
                    | "all_proxy"
                    | "NO_PROXY"
                    | "no_proxy"
                    | "CLAUDE_CONFIG_DIR"
                    | "CODEX_HOME"
                    | "OPENCODE_CONFIG"
                    | "OPENCODE_CONFIG_DIR"
                    | "GEMINI_CONFIG_DIR"
            )
        {
            cmd.env_remove(k);
        }
    }
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("MAGPIE_RUST_HOME", home);
    cmd
}

struct ChildGuard {
    child: Option<Child>,
    stderr_lines: Arc<Mutex<Vec<String>>>,
}

impl ChildGuard {
    fn stderr_text(&self) -> String {
        self.stderr_lines.lock().unwrap().join("\n")
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

struct DownGuard(PathBuf);

impl Drop for DownGuard {
    fn drop(&mut self) {
        let _ = clean_cmd(&self.0).arg("down").output();
    }
}

fn spawn_gateway(home: &Path, extra_env: &[(&str, &str)], args: &[&str]) -> (ChildGuard, String) {
    let mut cmd = clean_cmd(home);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .arg("serve")
        .arg("--listen")
        .arg("127.0.0.1:0")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn serve");
    let stderr = child.stderr.take().unwrap();
    let mut reader = BufReader::new(stderr);
    let mut first_line = String::new();
    reader.read_line(&mut first_line).unwrap();
    let ready: Value = serde_json::from_str(&first_line)
        .unwrap_or_else(|e| panic!("expected listening json, got {first_line:?}: {e}"));
    assert_eq!(ready["event"], "listening", "{first_line}");
    let addr = ready["address"].as_str().unwrap().to_owned();
    let lines = Arc::new(Mutex::new(vec![first_line]));
    let lines_bg = Arc::clone(&lines);
    std::thread::spawn(move || {
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
            lines_bg.lock().unwrap().push(line.clone());
            line.clear();
        }
    });
    (
        ChildGuard {
            child: Some(child),
            stderr_lines: lines,
        },
        addr,
    )
}

#[derive(Clone)]
struct ProxyHit {
    request_line: String,
    has_basic_auth: bool,
}

impl std::fmt::Debug for ProxyHit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts = self.request_line.split_ascii_whitespace();
        let method = parts
            .next()
            .filter(|m| matches!(*m, "GET" | "HEAD" | "POST" | "OPTIONS" | "CONNECT"))
            .unwrap_or("OTHER");
        let target = parts.next().unwrap_or_default();
        let path = reqwest::Url::parse(target)
            .ok()
            .map(|url| url.path().to_owned())
            .unwrap_or_else(|| {
                target
                    .split(['?', '#'])
                    .next()
                    .unwrap_or_default()
                    .to_owned()
            });
        let route = match (method, path.as_str()) {
            ("CONNECT", _) => "tunnel",
            (_, "/v1/messages") => "messages",
            (_, "/v1/chat/completions") => "chat",
            (_, "/v1/responses") => "responses",
            (_, "/v1/messages/count_tokens") => "count",
            (_, "/v1/models" | "/models") => "models",
            _ => "other",
        };
        // A tunnel or unrecognized path says nothing about the enclosed request.
        let generation = match (method, route) {
            ("POST", "messages" | "chat" | "responses") => "true",
            (_, "other" | "tunnel") => "unknown",
            _ => "false",
        };
        write!(f, "{method} route={route} generation={generation}")
    }
}

#[test]
fn proxy_hit_diagnostics_only_emit_allowlisted_fields() {
    for (line, expected) in [
        (
            "POST http://account:password@private.invalid/v1/messages?key=secret HTTP/1.1",
            "POST route=messages generation=true",
        ),
        (
            "POST /v1/chat/completions?x=secret HTTP/1.1",
            "POST route=chat generation=true",
        ),
        (
            "POST /v1/responses HTTP/1.1",
            "POST route=responses generation=true",
        ),
        (
            "POST /v1/messages/count_tokens HTTP/1.1",
            "POST route=count generation=false",
        ),
        (
            "GET /v1/models?token=secret HTTP/1.1",
            "GET route=models generation=false",
        ),
        (
            "CONNECT private.invalid:443 HTTP/1.1",
            "CONNECT route=tunnel generation=unknown",
        ),
        (
            "secret /account/private HTTP/1.1",
            "OTHER route=other generation=unknown",
        ),
        (
            "POST /private/v1/messages HTTP/1.1",
            "POST route=other generation=unknown",
        ),
    ] {
        let hit = ProxyHit {
            request_line: line.to_owned(),
            has_basic_auth: true,
        };
        assert_eq!(format!("{hit:?}"), expected);
    }
}

fn assert_proxy_count(hits: &Mutex<Vec<ProxyHit>>, expected: usize) {
    let hits = hits.lock().unwrap();
    assert_eq!(hits.len(), expected, "mock proxy hits: {hits:?}");
}

#[test]
fn count_failure_reports_both_routes_without_request_details() {
    let hits = Mutex::new(
        [
            "POST /v1/messages?key=private-marker HTTP/1.1",
            "GET http://private-marker.invalid/v1/models HTTP/1.1",
        ]
        .map(|line| ProxyHit {
            request_line: line.to_owned(),
            has_basic_auth: true,
        })
        .to_vec(),
    );
    let panic = std::panic::catch_unwind(|| assert_proxy_count(&hits, 1))
        .expect_err("a second request must still fail the count check");
    let message = panic.downcast_ref::<String>().unwrap();
    assert!(
        message.contains("POST route=messages generation=true, GET route=models generation=false")
    );
    assert!(!message.contains("private-marker"));
}

async fn start_mock_proxy() -> (
    SocketAddr,
    Arc<Mutex<Vec<ProxyHit>>>,
    oneshot::Sender<()>,
    tokio::sync::mpsc::UnboundedReceiver<()>,
) {
    let (notice, probes) = tokio::sync::mpsc::unbounded_channel();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits: Arc<Mutex<Vec<ProxyHit>>> = Arc::new(Mutex::new(Vec::new()));
    let hits_bg = Arc::clone(&hits);
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let hits_conn = Arc::clone(&hits_bg);
                    let notice = notice.clone();
                    tokio::spawn(async move {
                        let (read_half, mut write_half) = stream.into_split();
                        let mut reader = TokioBufReader::new(read_half);
                        let mut request_line = String::new();
                        match reader.read_line(&mut request_line).await {
                            Ok(0) => {
                                let _ = notice.send(());
                                return;
                            }
                            Err(_) => return,
                            Ok(_) => {}
                        }
                        let request_line = request_line.trim_end_matches(['\r', '\n']).to_owned();
                        let mut has_basic_auth = false;
                        let mut content_length = 0usize;
                        loop {
                            let mut header_line = String::new();
                            let n = reader.read_line(&mut header_line).await.unwrap_or(0);
                            if n == 0 || header_line == "\r\n" || header_line == "\n" {
                                break;
                            }
                            if let Some((name, val)) = header_line.split_once(':') {
                                if name.eq_ignore_ascii_case("proxy-authorization") {
                                    has_basic_auth = val.trim().starts_with("Basic ");
                                } else if name.eq_ignore_ascii_case("content-length") {
                                    content_length = val.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                        if content_length > 0 {
                            let mut sink = vec![0u8; content_length];
                            let _ = reader.read_exact(&mut sink).await;
                        }
                        hits_conn.lock().unwrap().push(ProxyHit {
                            request_line: request_line.clone(),
                            has_basic_auth,
                        });
                        if request_line.starts_with("CONNECT ") {
                            let _ = write_half
                                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                                .await;
                        } else {
                            let body = serde_json::to_vec(&json!({
                                "id": "msg_proxy_ok",
                                "type": "message",
                                "role": "assistant",
                                "model": "claude-sonnet-4-6",
                                "content": [{"type": "text", "text": "via-mock-proxy"}],
                                "stop_reason": "end_turn",
                                "usage": {"input_tokens": 5, "output_tokens": 3}
                            }))
                            .unwrap();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = write_half.write_all(resp.as_bytes()).await;
                            let _ = write_half.write_all(&body).await;
                        }
                        let _ = write_half.shutdown().await;
                    });
                }
            }
        }
    });

    (addr, hits, stop_tx, probes)
}

async fn start_mock_upstream() -> (SocketAddr, Arc<Mutex<usize>>, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(Mutex::new(0usize));
    let hits_bg = Arc::clone(&hits);
    let (stop_tx, mut stop_rx) = oneshot::channel::<()>();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let hits_conn = Arc::clone(&hits_bg);
                    tokio::spawn(async move {
                        let (read_half, mut write_half) = stream.into_split();
                        let mut reader = TokioBufReader::new(read_half);
                        let mut first = String::new();
                        if reader.read_line(&mut first).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let mut content_length = 0usize;
                        loop {
                            let mut h = String::new();
                            let n = reader.read_line(&mut h).await.unwrap_or(0);
                            if n == 0 || h == "\r\n" || h == "\n" {
                                break;
                            }
                            if let Some((k, v)) = h.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_length = v.trim().parse().unwrap_or(0);
                            }
                        }
                        if content_length > 0 {
                            let mut sink = vec![0u8; content_length];
                            let _ = reader.read_exact(&mut sink).await;
                        }
                        *hits_conn.lock().unwrap() += 1;
                        let body = serde_json::to_vec(&json!({
                            "id": "msg_direct_ok",
                            "type": "message",
                            "role": "assistant",
                            "model": "claude-sonnet-4-6",
                            "content": [{"type": "text", "text": "direct-local"}],
                            "stop_reason": "end_turn",
                            "usage": {"input_tokens": 4, "output_tokens": 2}
                        }))
                        .unwrap();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = write_half.write_all(resp.as_bytes()).await;
                        let _ = write_half.write_all(&body).await;
                        let _ = write_half.shutdown().await;
                    });
                }
            }
        }
    });

    (addr, hits, stop_tx)
}

fn free_closed_port() -> u16 {
    let listener = StdTcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn sample_anthropic_body(model: &str) -> Value {
    json!({
        "model": model,
        "max_tokens": 16,
        "messages": [{"role": "user", "content": "ping"}]
    })
}

#[tokio::test]
async fn upstream_proxy_routing_default_direct_env_and_loopback_bypass() {
    let (proxy_addr, proxy_hits, _stop_proxy, _) = start_mock_proxy().await;
    let (local_up_addr, local_hits, _stop_local) = start_mock_upstream().await;
    let client = http_client();

    // 1. Default mode ignores HTTPS_PROXY / HTTP_PROXY even when set to the mock proxy or dead port.
    let home_default = tempfile::tempdir().unwrap();
    let (_gw_default, addr_default) = spawn_gateway(
        home_default.path(),
        &[
            ("HTTP_PROXY", &format!("http://{proxy_addr}")),
            ("HTTPS_PROXY", &format!("http://{proxy_addr}")),
        ],
        &[
            "--upstream",
            &format!("http://{local_up_addr}"),
            "--duplicate-window-ms",
            "0",
        ],
    );
    let resp = client
        .post(format!("http://{addr_default}/v1/messages"))
        .header("x-api-key", "sk-test")
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("claude-sonnet-4-6"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["content"][0]["text"], "direct-local");
    assert_eq!(*local_hits.lock().unwrap(), 1);
    assert!(
        proxy_hits.lock().unwrap().is_empty(),
        "default mode must not touch HTTP_PROXY/HTTPS_PROXY"
    );
    drop(_gw_default);

    // 2. Explicit --upstream-proxy routes non-loopback HTTP (absolute URI) and HTTPS (CONNECT)
    //    through the proxy with Proxy-Authorization, while bypassing loopback (127.0.0.1 & localhost).
    let home_explicit = tempfile::tempdir().unwrap();
    let add_provider = |name: &str, url: &str| {
        let out = clean_cmd(home_explicit.path())
            .args([
                "provider",
                "add",
                name,
                "--protocol",
                "anthropic",
                "--base-url",
                url,
                "--api-key",
                "sk-test",
                "--models",
                "m",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "provider add {name} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    add_provider("remote-http", "http://mock.upstream.invalid:8080");
    add_provider("remote-https", "https://mock.upstream.invalid");
    add_provider("local-ip", &format!("http://{local_up_addr}"));
    add_provider(
        "local-host",
        &format!("http://localhost:{}", local_up_addr.port()),
    );

    let proxy_url_with_auth = format!("http://alice:top-secret@{proxy_addr}");
    let (_gw_explicit, addr_explicit) = spawn_gateway(
        home_explicit.path(),
        &[],
        &[
            "--upstream-proxy",
            &proxy_url_with_auth,
            "--duplicate-window-ms",
            "0",
        ],
    );

    // 2a. Non-loopback HTTP target -> absolute URI sent to mock proxy with Basic auth.
    let resp_http = client
        .post(format!("http://{addr_explicit}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote-http/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_http.status(), 200);
    let body_http: Value = resp_http.json().await.unwrap();
    assert_eq!(body_http["content"][0]["text"], "via-mock-proxy");
    {
        let hits = proxy_hits.lock().unwrap();
        assert_eq!(hits.len(), 1, "expected 1 proxy hit: {hits:?}");
        assert!(
            hits[0]
                .request_line
                .starts_with("POST http://mock.upstream.invalid:8080/v1/messages "),
            "expected absolute-URI proxy request, got: {:?}",
            hits[0]
        );
        assert!(
            hits[0].has_basic_auth,
            "expected Proxy-Authorization Basic header: {:?}",
            hits[0]
        );
    }

    // 2b. Non-loopback HTTPS target -> CONNECT tunnel request sent to mock proxy.
    let resp_https = client
        .post(format!("http://{addr_explicit}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote-https/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp_https.status(), 502);
    {
        let hits = proxy_hits.lock().unwrap();
        assert_eq!(hits.len(), 2, "expected CONNECT proxy hit: {hits:?}");
        assert!(
            hits[1]
                .request_line
                .starts_with("CONNECT mock.upstream.invalid:443 "),
            "expected CONNECT request, got: {:?}",
            hits[1]
        );
        assert!(
            hits[1].has_basic_auth,
            "expected Proxy-Authorization on CONNECT: {:?}",
            hits[1]
        );
    }

    // 2c. Loopback targets (127.0.0.1 and localhost) ALWAYS bypass the proxy!
    let hits_before_local = proxy_hits.lock().unwrap().len();
    for target in ["local-ip/m", "local-host/m"] {
        let r = client
            .post(format!("http://{addr_explicit}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body(target))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "loopback target {target} failed");
        let v: Value = r.json().await.unwrap();
        assert_eq!(v["content"][0]["text"], "direct-local");
    }
    assert_eq!(
        proxy_hits.lock().unwrap().len(),
        hits_before_local,
        "loopback targets must never go through the upstream proxy"
    );

    // Verify /api/status exposes redacted proxy and never credentials.
    let status_resp = client
        .get(format!("http://{addr_explicit}/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        status_resp.contains(&format!("http://{proxy_addr}")),
        "{status_resp}"
    );
    assert!(
        !status_resp.contains("alice") && !status_resp.contains("top-secret"),
        "status leaked proxy credentials: {status_resp}"
    );
    drop(_gw_explicit);

    // 3. MAGPIE_RUST_UPSTREAM_PROXY=env honors HTTP_PROXY / HTTPS_PROXY / NO_PROXY.
    proxy_hits.lock().unwrap().clear();
    let (_gw_env, addr_env) = spawn_gateway(
        home_explicit.path(),
        &[
            ("MAGPIE_RUST_UPSTREAM_PROXY", "env"),
            ("HTTP_PROXY", &format!("http://{proxy_addr}")),
            ("HTTPS_PROXY", &format!("http://{proxy_addr}")),
            ("NO_PROXY", "bypass.invalid"),
        ],
        &["--duplicate-window-ms", "0"],
    );
    let r_env = client
        .post(format!("http://{addr_env}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote-http/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_env.status(), 200);
    assert_proxy_count(&proxy_hits, 1);
    drop(_gw_env);
}

#[tokio::test]
async fn unreachable_proxy_returns_502_json_without_leaking_credentials() {
    let closed_port = free_closed_port();
    let redacted_proxy = format!("http://127.0.0.1:{closed_port}");
    let secret_user = "corpproxyuser";
    let secret_pass = "s3cr3t-pr0xy-p4ss";
    let raw_proxy = format!("http://{secret_user}:{secret_pass}@127.0.0.1:{closed_port}");

    let home = tempfile::tempdir().unwrap();
    let add = clean_cmd(home.path())
        .args([
            "provider",
            "add",
            "remote",
            "--protocol",
            "anthropic",
            "--base-url",
            "https://mock.upstream.invalid",
            "--api-key",
            "sk-test",
            "--models",
            "m",
        ])
        .output()
        .unwrap();
    assert!(add.status.success());

    let (gw, gw_addr) = spawn_gateway(
        home.path(),
        &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
        &["--duplicate-window-ms", "0"],
    );

    let client = http_client();
    let resp = client
        .post(format!("http://{gw_addr}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 502);
    let raw_body = resp.text().await.unwrap();
    let body: Value = serde_json::from_str(&raw_body)
        .unwrap_or_else(|e| panic!("502 body must be JSON: {raw_body}: {e}"));
    assert_eq!(
        body["error"]["code"], "upstream_proxy_unreachable",
        "{body}"
    );
    assert_eq!(
        body["error"]["reason"], "upstream_proxy_unreachable",
        "{body}"
    );
    assert_eq!(body["error"]["proxy"], redacted_proxy, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(&redacted_proxy)),
        "502 message must include redacted proxy address: {body}"
    );
    assert!(
        !raw_body.contains(secret_user) && !raw_body.contains(secret_pass),
        "502 body leaked proxy credentials: {raw_body}"
    );

    // Check /api/status, /api/quota, stderr logs, CLI quota, and doctor never leak credentials.
    let status_text = client
        .get(format!("http://{gw_addr}/api/status"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let quota_http_text = client
        .get(format!("http://{gw_addr}/api/quota"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let stderr_text = gw.stderr_text();
    let quota_cli = clean_cmd(home.path())
        .env("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)
        .args(["quota", "--offline"])
        .output()
        .unwrap();
    let doctor_human = clean_cmd(home.path())
        .env("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)
        .args(["doctor", "--offline"])
        .output()
        .unwrap();
    let doctor_json = clean_cmd(home.path())
        .env("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)
        .args(["doctor", "--offline", "--json"])
        .output()
        .unwrap();

    // Doctor must exit non-zero because the upstream via unreachable proxy fails reachability!
    assert!(
        !doctor_human.status.success(),
        "doctor should exit non-zero when upstream proxy is unreachable"
    );
    assert!(!doctor_json.status.success());

    let doctor_human_str = String::from_utf8_lossy(&doctor_human.stdout);
    let doctor_json_str = String::from_utf8_lossy(&doctor_json.stdout);
    let quota_cli_str = String::from_utf8_lossy(&quota_cli.stdout);

    assert!(
        doctor_human_str.contains(&redacted_proxy),
        "doctor should display redacted proxy: {doctor_human_str}"
    );

    for (label, text) in [
        ("status", status_text.as_str()),
        ("api_quota", quota_http_text.as_str()),
        ("stderr", stderr_text.as_str()),
        ("cli_quota", quota_cli_str.as_ref()),
        ("doctor_human", doctor_human_str.as_ref()),
        ("doctor_json", doctor_json_str.as_ref()),
    ] {
        assert!(
            !text.contains(secret_user) && !text.contains(secret_pass),
            "{label} leaked proxy credentials:\n{text}"
        );
    }
}

#[tokio::test]
async fn up_persists_upstream_proxy_across_restart_and_doctor_hints_shell_proxy() {
    let (proxy_addr, proxy_hits, _stop_proxy, _) = start_mock_proxy().await;
    let (local_up_addr, _local_hits, _stop_local) = start_mock_upstream().await;
    let client = http_client();

    let home = tempfile::tempdir().unwrap();
    let _down = DownGuard(home.path().to_path_buf());
    let listen_port = free_closed_port();
    let listen_addr = format!("127.0.0.1:{listen_port}");

    let add = clean_cmd(home.path())
        .args([
            "provider",
            "add",
            "remote",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://mock.upstream.invalid:8080",
            "--api-key",
            "sk-test",
            "--models",
            "m",
        ])
        .output()
        .unwrap();
    assert!(add.status.success());

    // 1. Start background gateway with --upstream-proxy (with credentials).
    let raw_proxy = format!("http://persistuser:persistpass@{proxy_addr}");
    let up1 = clean_cmd(home.path())
        .args([
            "up",
            "--listen",
            &listen_addr,
            "--upstream-proxy",
            &raw_proxy,
        ])
        .output()
        .unwrap();
    assert!(
        up1.status.success(),
        "up --upstream-proxy failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up1.stdout),
        String::from_utf8_lossy(&up1.stderr)
    );

    let r1 = client
        .post(format!("http://{listen_addr}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), 200);
    assert_proxy_count(&proxy_hits, 1);

    // 2. Restart (`down` then bare `up --listen` WITHOUT --upstream-proxy) -> persisted proxy still works!
    assert!(
        clean_cmd(home.path())
            .arg("down")
            .output()
            .unwrap()
            .status
            .success()
    );
    let up2 = clean_cmd(home.path())
        .args(["up", "--listen", &listen_addr])
        .output()
        .unwrap();
    assert!(
        up2.status.success(),
        "restarted up failed: {}",
        String::from_utf8_lossy(&up2.stderr)
    );
    let r2 = client
        .post(format!("http://{listen_addr}/v1/messages"))
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("remote/m"))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), 200);
    assert_proxy_count(&proxy_hits, 2);

    // Doctor reports the redacted persisted proxy and succeeds (mock proxy is reachable!).
    let doc_proxy = clean_cmd(home.path())
        .args(["doctor", "--offline"])
        .output()
        .unwrap();
    assert!(
        doc_proxy.status.success(),
        "doctor should succeed when upstream via proxy is reachable: {}",
        String::from_utf8_lossy(&doc_proxy.stdout)
    );
    let doc_proxy_out = String::from_utf8_lossy(&doc_proxy.stdout);
    assert!(
        doc_proxy_out.contains(&format!("Upstream proxy: http://{proxy_addr}")),
        "{doc_proxy_out}"
    );
    assert!(
        !doc_proxy_out.contains("persistuser") && !doc_proxy_out.contains("persistpass"),
        "doctor leaked persisted credentials: {doc_proxy_out}"
    );

    // 3. Disable proxy with `--upstream-proxy off` -> clears persisted setting in magpie.json.
    assert!(
        clean_cmd(home.path())
            .arg("down")
            .output()
            .unwrap()
            .status
            .success()
    );
    // Replace provider with reachable loopback so direct doctor succeeds.
    assert!(
        clean_cmd(home.path())
            .args(["provider", "remove", "remote"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        clean_cmd(home.path())
            .args([
                "provider",
                "add",
                "local",
                "--protocol",
                "anthropic",
                "--base-url",
                &format!("http://{local_up_addr}"),
                "--api-key",
                "sk-test",
                "--models",
                "m",
            ])
            .output()
            .unwrap()
            .status
            .success()
    );
    let up_off = clean_cmd(home.path())
        .args(["up", "--listen", &listen_addr, "--upstream-proxy", "off"])
        .output()
        .unwrap();
    assert!(up_off.status.success());

    let reg_raw = fs::read_to_string(home.path().join(".config/magpie-rust/magpie.json")).unwrap();
    assert!(
        !reg_raw.contains("upstream_proxy"),
        "upstream_proxy should be cleared after `--upstream-proxy off`: {reg_raw}"
    );

    // 4. With gateway direct and shell HTTPS_PROXY set, `doctor` prints a clear hint without
    //    failing exit status or leaking shell proxy credentials.
    let doc_hint = clean_cmd(home.path())
        .env("HTTPS_PROXY", "http://shelluser:shellpass@127.0.0.1:19")
        .args(["doctor", "--offline"])
        .output()
        .unwrap();
    assert!(
        doc_hint.status.success(),
        "shell proxy hint must not cause doctor to exit non-zero: {}",
        String::from_utf8_lossy(&doc_hint.stdout)
    );
    let doc_hint_out = String::from_utf8_lossy(&doc_hint.stdout);
    assert!(
        doc_hint_out.contains("HTTPS_PROXY")
            && doc_hint_out.contains("directly by default")
            && doc_hint_out.contains("--upstream-proxy env"),
        "expected shell proxy hint in doctor output:\n{doc_hint_out}"
    );
    assert!(
        !doc_hint_out.contains("shelluser") && !doc_hint_out.contains("shellpass"),
        "doctor hint leaked shell proxy credentials:\n{doc_hint_out}"
    );

    let doc_hint_json_out = clean_cmd(home.path())
        .env("HTTPS_PROXY", "http://shelluser:shellpass@127.0.0.1:19")
        .args(["doctor", "--offline", "--json"])
        .output()
        .unwrap();
    assert!(doc_hint_json_out.status.success());
    let doc_hint_json: Value = serde_json::from_slice(&doc_hint_json_out.stdout).unwrap();
    assert_eq!(
        doc_hint_json["shell_proxy_detected"],
        json!(["HTTPS_PROXY"])
    );
    assert!(
        doc_hint_json["upstream_proxy_hint"]
            .as_str()
            .is_some_and(|s| s.contains("--upstream-proxy env")),
        "{doc_hint_json}"
    );

    assert!(
        clean_cmd(home.path())
            .arg("down")
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[tokio::test]
async fn unreachable_proxy_skips_same_proxy_candidates_and_fails_over_to_direct_backup() {
    let (local_up_addr, local_hits, _stop_local) = start_mock_upstream().await;
    let closed_port = free_closed_port();
    let redacted_proxy = format!("http://127.0.0.1:{closed_port}");
    let raw_proxy = format!("http://u:secret@{}:{}", "127.0.0.1", closed_port);
    let client = http_client();

    // --- 1. Main path Scenario A: primary via dead proxy -> backup is loopback -> 200 OK ---
    {
        let home = tempfile::tempdir().unwrap();
        for args in [
            vec![
                "provider",
                "add",
                "remote-a",
                "--protocol",
                "anthropic",
                "--base-url",
                "https://primary.upstream.invalid",
                "--api-key",
                "sk-a",
                "--models",
                "m",
            ],
            vec![
                "provider",
                "add",
                "remote-b",
                "--protocol",
                "anthropic",
                "--base-url",
                "https://secondary.upstream.invalid",
                "--api-key",
                "sk-b",
                "--models",
                "m",
            ],
            vec![
                "provider",
                "add",
                "local-backup",
                "--protocol",
                "anthropic",
                "--base-url",
                &format!("http://{local_up_addr}"),
                "--api-key",
                "sk-local",
                "--models",
                "m",
            ],
            vec![
                "group",
                "add",
                "scen-a",
                "models=remote-a/m,local-backup/m",
                "routing=failover",
            ],
            vec![
                "group",
                "add",
                "scen-a-skip-mid",
                "models=remote-a/m,remote-b/m,local-backup/m",
                "routing=failover",
            ],
        ] {
            let out = clean_cmd(home.path()).args(&args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let (_gw, gw_addr) = spawn_gateway(
            home.path(),
            &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
            &["--duplicate-window-ms", "0"],
        );

        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("group/scen-a"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers()
                .get("x-magpie-provider")
                .and_then(|v| v.to_str().ok()),
            Some("local-backup")
        );
        assert_eq!(
            resp.headers()
                .get("x-magpie-failover-from")
                .and_then(|v| v.to_str().ok()),
            Some("remote-a")
        );
        assert_eq!(
            resp.headers()
                .get("x-magpie-failover-reason")
                .and_then(|v| v.to_str().ok()),
            Some("upstream_proxy_unreachable")
        );
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["content"][0]["text"], "direct-local");
        assert_eq!(*local_hits.lock().unwrap(), 1);

        let quota: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["failovers"], 1, "{quota}");
        assert_eq!(quota["totals"]["requests"], 2, "{quota}");
        assert_eq!(quota["totals"]["success"], 1, "{quota}");

        // 3-candidate variant: [remote-a (dead proxy), remote-b (same dead proxy), local-backup (loopback)].
        // remote-b must be skipped without hitting the dead proxy again (only +1 failover, +2 attempts).
        let resp_mid = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("group/scen-a-skip-mid"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp_mid.status(), 200);
        assert_eq!(
            resp_mid
                .headers()
                .get("x-magpie-provider")
                .and_then(|v| v.to_str().ok()),
            Some("local-backup")
        );
        let quota2: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            quota2["totals"]["failovers"], 2,
            "middle same-proxy candidate must be skipped (1 failover per request): {quota2}"
        );
        assert_eq!(
            quota2["totals"]["requests"], 4,
            "middle same-proxy candidate must not add an extra attempt: {quota2}"
        );
    }

    // --- 2. Main path Scenario B: primary & backup both use the same dead proxy -> 502 with 1 attempt, 0 failovers ---
    {
        let home = tempfile::tempdir().unwrap();
        for args in [
            vec![
                "provider",
                "add",
                "remote-a",
                "--protocol",
                "anthropic",
                "--base-url",
                "https://primary.upstream.invalid",
                "--api-key",
                "sk-a",
                "--models",
                "m",
            ],
            vec![
                "provider",
                "add",
                "remote-b",
                "--protocol",
                "anthropic",
                "--base-url",
                "https://secondary.upstream.invalid",
                "--api-key",
                "sk-b",
                "--models",
                "m",
            ],
            vec![
                "group",
                "add",
                "scen-b",
                "models=remote-a/m,remote-b/m",
                "routing=failover",
            ],
        ] {
            let out = clean_cmd(home.path()).args(&args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let (_gw, gw_addr) = spawn_gateway(
            home.path(),
            &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
            &["--duplicate-window-ms", "0"],
        );

        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("group/scen-b"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 502);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(
            body["error"]["code"], "upstream_proxy_unreachable",
            "{body}"
        );
        assert_eq!(
            body["error"]["reason"], "upstream_proxy_unreachable",
            "{body}"
        );
        assert_eq!(body["error"]["proxy"], redacted_proxy, "{body}");
        assert_eq!(
            body["error"]["estimate"], 1,
            "second candidate sharing the same unreachable proxy must be skipped: {body}"
        );

        let status: Value = client
            .get(format!("http://{gw_addr}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["failover_count"], 0, "{status}");

        let quota: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["failovers"], 0, "{quota}");
        assert_eq!(quota["totals"]["requests"], 1, "{quota}");
        assert_eq!(quota["totals"]["errors"], 1, "{quota}");
    }

    // --- 3. Single provider multi-key pool via dead proxy -> 502 with 1 attempt, 0 failovers ---
    {
        let home = tempfile::tempdir().unwrap();
        let out = clean_cmd(home.path())
            .args([
                "provider",
                "add",
                "key-pool",
                "--protocol",
                "anthropic",
                "--base-url",
                "https://pool.upstream.invalid",
                "--api-key",
                "sk-k1",
                "--models",
                "m",
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        let reg_path = home.path().join(".config/magpie-rust/magpie.json");
        let mut reg: Value = serde_json::from_str(&fs::read_to_string(&reg_path).unwrap()).unwrap();
        reg["providers"]["key-pool"]["api_keys"] = json!(["sk-k2", "sk-k3"]);
        fs::write(&reg_path, serde_json::to_string_pretty(&reg).unwrap()).unwrap();

        let (_gw, gw_addr) = spawn_gateway(
            home.path(),
            &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
            &["--duplicate-window-ms", "0"],
        );

        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("key-pool/m"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 502);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(
            body["error"]["code"], "upstream_proxy_unreachable",
            "{body}"
        );
        assert_eq!(body["error"]["proxy"], redacted_proxy, "{body}");
        assert_eq!(
            body["error"]["estimate"], 1,
            "multi-key pool must not retry remaining keys on dead proxy: {body}"
        );

        let quota: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["failovers"], 0, "{quota}");
        assert_eq!(quota["totals"]["requests"], 1, "{quota}");
        assert_eq!(quota["totals"]["errors"], 1, "{quota}");
    }

    // --- 4. Legacy fallback path Scenario A: remote primary (dead proxy) -> loopback fallback -> 200 OK ---
    {
        let home = tempfile::tempdir().unwrap();
        let (_gw, gw_addr) = spawn_gateway(
            home.path(),
            &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
            &[
                "--upstream",
                "https://legacy-primary.invalid",
                "--fallback",
                &format!("https://legacy-mid.invalid,http://{local_up_addr}"),
                "--duplicate-window-ms",
                "0",
            ],
        );

        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("x-api-key", "sk-test")
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("claude-sonnet-4-6"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        assert_eq!(
            resp.headers()
                .get("x-magpie-failover-reason")
                .and_then(|v| v.to_str().ok()),
            Some("upstream_proxy_unreachable")
        );
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["content"][0]["text"], "direct-local");

        let quota: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            quota["totals"]["failovers"], 1,
            "legacy path must skip legacy-mid (same dead proxy) and fail over once to loopback: {quota}"
        );
        assert_eq!(quota["totals"]["requests"], 2, "{quota}");
        assert_eq!(quota["totals"]["success"], 1, "{quota}");
    }

    // --- 5. Legacy fallback path Scenario B: all upstreams share the same dead proxy -> 502, 1 attempt, 0 failovers ---
    {
        let home = tempfile::tempdir().unwrap();
        let (_gw, gw_addr) = spawn_gateway(
            home.path(),
            &[("MAGPIE_RUST_UPSTREAM_PROXY", &raw_proxy)],
            &[
                "--upstream",
                "https://legacy-a.invalid",
                "--fallback",
                "https://legacy-b.invalid",
                "--duplicate-window-ms",
                "0",
            ],
        );

        let resp = client
            .post(format!("http://{gw_addr}/v1/messages"))
            .header("x-api-key", "sk-test")
            .header("anthropic-version", "2023-06-01")
            .json(&sample_anthropic_body("claude-sonnet-4-6"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 502);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(
            body["error"]["code"], "upstream_proxy_unreachable",
            "{body}"
        );
        assert_eq!(body["error"]["proxy"], redacted_proxy, "{body}");
        assert_eq!(
            body["error"]["estimate"], 1,
            "legacy fallback sharing dead proxy must be skipped: {body}"
        );

        let status: Value = client
            .get(format!("http://{gw_addr}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["failover_count"], 0, "{status}");

        let quota: Value = client
            .get(format!("http://{gw_addr}/api/quota"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(quota["totals"]["failovers"], 0, "{quota}");
        assert_eq!(quota["totals"]["requests"], 1, "{quota}");
        assert_eq!(quota["totals"]["errors"], 1, "{quota}");
    }
}

// A health probe connects and immediately closes without sending HTTP headers.
// Count those sockets separately from actual forwarded requests.
async fn expect_probe(listener: &TcpListener) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
    })
    .await
    .expect("missing TCP probe");
}

async fn live_health(addr: &str) -> Value {
    http_client()
        .get(format!("http://{addr}/api/status"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn idle_proxy_stays_quiet_and_traffic_wakes_one_probe() {
    let home = tempfile::tempdir().unwrap();
    let (proxy, hits, _stop, mut probes) = start_mock_proxy().await;
    let url = format!("http://{proxy}");
    let (_gateway, addr) = spawn_gateway(
        home.path(),
        &[],
        &[
            "--upstream",
            "http://mock.upstream.invalid",
            "--upstream-proxy",
            &url,
        ],
    );
    let deadline = Duration::from_secs(5);
    assert_eq!(
        tokio::time::timeout(deadline, probes.recv()).await.unwrap(),
        Some(())
    );
    assert_eq!(live_health(&addr).await["upstream"]["reachable"], true);
    // Observe the entire old polling interval. Fail immediately on a stray connection.
    assert!(
        tokio::time::timeout(Duration::from_millis(10500), probes.recv())
            .await
            .is_err()
    );
    let response = http_client()
        .post(format!("http://{addr}/v1/messages"))
        .header("x-api-key", "sk-test")
        .header("anthropic-version", "2023-06-01")
        .json(&sample_anthropic_body("test"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_proxy_count(&hits, 1);
    assert_eq!(
        tokio::time::timeout(deadline, probes.recv()).await.unwrap(),
        Some(())
    );
}

#[tokio::test]
async fn status_coalesces_proxy_recovery_and_preserves_cli_schema() {
    let home = tempfile::tempdir().unwrap();
    let port = free_closed_port();
    let target = format!("127.0.0.1:{port}");
    let url = format!("http://{target}");
    let (_gateway, addr) = spawn_gateway(
        home.path(),
        &[],
        &[
            "--upstream",
            "http://mock.upstream.invalid",
            "--upstream-proxy",
            &url,
        ],
    );
    // Windows may retry a refused loopback connection beyond the 150 ms
    // status deadline. Only an explicit null means the first probe is pending.
    let failed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = live_health(&addr).await;
            if status["upstream"].get("reachable") != Some(&Value::Null) {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("initial closed-port probe did not settle");
    assert_eq!(failed["upstream"]["reachable"], false);
    assert!(failed["upstream"]["error"].is_string());
    let proxy = TcpListener::bind(&target).await.unwrap();
    // Poll the public API until the short failure cache expires, without relying
    // on the precise scheduling of the child process.
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tick.tick().await;
            let reads = futures_util::future::join_all((0..4).map(|_| live_health(&addr))).await;
            if reads.iter().all(|v| v["upstream"]["reachable"] == true) {
                break;
            }
        }
    })
    .await
    .expect("recovery on demand");
    expect_probe(&proxy).await;
    let out = clean_cmd(home.path())
        .env("MAGPIE_RUST_LISTEN", &addr)
        .args(["status", "--offline", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    let health = &status["upstream"];
    assert_eq!(health["reachable"], true);
    assert_eq!(health["target"], target);
    assert_eq!(health["via_proxy"], url);
    assert!(health["connect_ms"].is_number());
    assert!(health["checked_unix_ms"].is_u64());
    assert_eq!(health.get("error"), Some(&Value::Null));
    let mut listed = status["upstreams"][0].clone();
    assert_eq!(
        listed.as_object_mut().unwrap().remove("url"),
        Some(json!("http://mock.upstream.invalid"))
    );
    assert_eq!(&listed, health);
    assert!(
        tokio::time::timeout(Duration::from_millis(100), proxy.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn authorized_status_refreshes_a_hot_reloaded_primary() {
    let home = tempfile::tempdir().unwrap();
    let add = |name: &str| {
        let output = clean_cmd(home.path())
            .args([
                "provider",
                "add",
                name,
                "--protocol",
                "anthropic",
                "--base-url",
                &format!("http://{name}.invalid"),
                "--api-key",
                "sk-test",
                "--models",
                "m",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    add("z-first");
    let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let (_gateway, addr) = spawn_gateway(home.path(), &[], &["--upstream-proxy", &url]);
    expect_probe(&proxy).await;
    assert_eq!(
        live_health(&addr).await["config"]["upstream"],
        "http://z-first.invalid"
    );
    add("a-new");
    let next = live_health(&addr).await;
    assert_eq!(next["config"]["upstream"], "http://a-new.invalid");
    assert_eq!(next["upstreams"][0]["url"], next["config"]["upstream"]);
    assert_eq!(next["upstream"]["via_proxy"], url);
    expect_probe(&proxy).await;
}
