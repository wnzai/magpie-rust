//! Integration tests for PR15: code-literal false-positive protection and
//! trusted per-provider privacy policy across failover groups.

use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    net::TcpListener,
    process::{Child, Command},
    time::{sleep, timeout},
};

struct TempHome {
    dir: PathBuf,
}

fn apply_isolated_env(home: &std::path::Path, mut set: impl FnMut(&str, std::ffi::OsString)) {
    // Retain only essential OS runtime variables (notably SystemRoot / WINDIR for
    // Windows Winsock initialization) without leaking user HOME, XDG, or credentials.
    for key in [
        "SystemRoot",
        "WINDIR",
        "SystemDrive",
        "COMSPEC",
        "PATHEXT",
        "PATH",
    ] {
        if let Some(val) = std::env::var_os(key) {
            set(key, val);
        }
    }
    set("HOME", home.as_os_str().to_os_string());
    set("USERPROFILE", home.as_os_str().to_os_string());
    set("TMPDIR", home.as_os_str().to_os_string());
    set("TEMP", home.as_os_str().to_os_string());
    set("TMP", home.as_os_str().to_os_string());
    set(
        "APPDATA",
        home.join("AppData").join("Roaming").into_os_string(),
    );
    set(
        "LOCALAPPDATA",
        home.join("AppData").join("Local").into_os_string(),
    );
    set("XDG_CONFIG_HOME", home.join(".config").into_os_string());
    set("MAGPIE_RUST_NO_UPDATE_CHECK", std::ffi::OsString::from("1"));
}

impl TempHome {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "magpie-pr15-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join(".config/magpie-rust")).unwrap();
        Self { dir }
    }

    fn write_registry(&self, doc: &Value) {
        let path = self.dir.join(".config/magpie-rust/magpie.json");
        fs::write(&path, serde_json::to_vec_pretty(doc).unwrap()).unwrap();
    }

    fn cli(&self, args: &[&str]) -> std::process::Output {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear();
        apply_isolated_env(&self.dir, |k, v| {
            cmd.env(k, v);
        });
        cmd.arg("--home")
            .arg(&self.dir)
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct GatewayProc {
    child: Child,
    addr: SocketAddr,
}

impl GatewayProc {
    async fn start(home: &TempHome, extra_args: &[&str]) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear();
        apply_isolated_env(&home.dir, |k, v| {
            cmd.env(k, v);
        });
        cmd.arg("--home")
            .arg(&home.dir)
            .args([
                "serve",
                "--listen",
                "127.0.0.1:0",
                "--privacy",
                "--duplicate-window-ms",
                "0",
            ])
            .args(extra_args)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().expect("spawn magpie-rust");
        let stderr = child.stderr.take().expect("stderr");
        let mut lines = BufReader::new(stderr).lines();
        let addr = timeout(Duration::from_secs(10), async {
            let mut seen = Vec::new();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v.get("event").and_then(Value::as_str) == Some("listening")
                    && let Some(raw) = v.get("address").and_then(Value::as_str)
                    && let Ok(addr) = raw.parse::<SocketAddr>()
                {
                    return addr;
                }
                seen.push(line);
            }
            panic!("gateway exited before listening; stderr={seen:?}");
        })
        .await
        .expect("gateway listen timeout");
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        let client = reqwest::Client::new();
        for _ in 0..40 {
            if client
                .get(format!("http://{addr}/healthz"))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                break;
            }
            sleep(Duration::from_millis(25)).await;
        }
        Self { child, addr }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }
}

impl Drop for GatewayProc {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

type CapturedHeaders = Vec<(String, String)>;

#[derive(Clone, Default)]
struct Capture {
    hits: Arc<AtomicUsize>,
    bodies: Arc<Mutex<Vec<String>>>,
    headers: Arc<Mutex<Vec<CapturedHeaders>>>,
}

impl Capture {
    fn record(&self, hdrs: &HeaderMap, body: &Bytes) {
        self.hits.fetch_add(1, Ordering::SeqCst);
        self.bodies
            .lock()
            .unwrap()
            .push(String::from_utf8_lossy(body).into_owned());
        let list = hdrs
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_ascii_lowercase(),
                    v.to_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        self.headers.lock().unwrap().push(list);
    }

    fn last_body(&self) -> String {
        self.bodies.lock().unwrap().last().cloned().unwrap()
    }

    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }

    fn has_header(&self, name: &str) -> bool {
        let needle = name.to_ascii_lowercase();
        self.headers
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .any(|(k, _)| k == &needle)
    }
}

#[derive(Clone)]
struct MockConfig {
    capture: Capture,
    status: StatusCode,
    error_body: Option<String>,
    literal_reply: Option<String>,
}

async fn mock_chat_handler(State(cfg): State<MockConfig>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, 4 * 1024 * 1024).await.unwrap();
    cfg.capture.record(&parts.headers, &bytes);
    if cfg.status != StatusCode::OK {
        let err = cfg.error_body.clone().unwrap_or_else(|| {
            json!({"error":{"message":"overloaded","type":"overloaded"}}).to_string()
        });
        return (
            cfg.status,
            [(header::CONTENT_TYPE, "application/json")],
            err,
        )
            .into_response();
    }
    let val: Value = serde_json::from_slice(&bytes).unwrap();
    let stream = val.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let echoed_content = cfg.literal_reply.clone().unwrap_or_else(|| {
        val["messages"][0]["content"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    let echoed_args = val["messages"]
        .as_array()
        .and_then(|msgs| msgs.get(1))
        .and_then(|m| m["tool_calls"][0]["function"]["arguments"].as_str())
        .map(str::to_owned);

    if stream {
        let mut sse = String::new();
        // Split response text into small fragments to exercise SSE restoration too.
        let chars: Vec<char> = echoed_content.chars().collect();
        for chunk in chars.chunks(9) {
            let frag: String = chunk.iter().collect();
            let ev = json!({
                "id": "chatcmpl_pr15",
                "object": "chat.completion.chunk",
                "created": 1735000000,
                "model": val["model"],
                "choices": [{"index": 0, "delta": {"content": frag}, "finish_reason": Value::Null}]
            });
            sse.push_str(&format!("data: {ev}\n\n"));
        }
        let finish = json!({
            "id": "chatcmpl_pr15",
            "object": "chat.completion.chunk",
            "created": 1735000000,
            "model": val["model"],
            "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 10, "total_tokens": 20}
        });
        sse.push_str(&format!("data: {finish}\n\ndata: [DONE]\n\n"));
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            Body::from(sse),
        )
            .into_response();
    }

    let mut message = json!({"role": "assistant", "content": echoed_content});
    if let Some(args) = echoed_args {
        message["tool_calls"] = json!([{
            "id": "call_echo",
            "type": "function",
            "function": {"name": "inspect_pkg", "arguments": args}
        }]);
    }
    let resp = json!({
        "id": "chatcmpl_pr15",
        "object": "chat.completion",
        "created": 1735000000,
        "model": val["model"],
        "choices": [{"index": 0, "message": message, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 12, "completion_tokens": 12, "total_tokens": 24}
    });
    (
        [(header::CONTENT_TYPE, "application/json")],
        resp.to_string(),
    )
        .into_response()
}

async fn spawn_mock(
    status: StatusCode,
    error_body: Option<String>,
    literal_reply: Option<String>,
) -> (String, Capture) {
    let capture = Capture::default();
    let cfg = MockConfig {
        capture: capture.clone(),
        status,
        error_body,
        literal_reply,
    };
    let app = Router::new()
        .route("/v1/chat/completions", post(mock_chat_handler))
        .with_state(cfg);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), capture)
}

fn collect_sse_content(wire: &str) -> String {
    let mut out = String::new();
    for line in wire.lines() {
        if let Some(raw) = line.strip_prefix("data: ") {
            let trimmed = raw.trim();
            if trimmed == "[DONE]" || trimmed.is_empty() {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed)
                && let Some(c) = v["choices"][0]["delta"]["content"].as_str()
            {
                out.push_str(c);
            }
        }
    }
    out
}

const BENIGN_CODE_LITERALS: &[&str] = &[
    "sk-example-package-version-2",
    "sk-react-router-dom-v6",
    "sk-theme-dark-mode-2026",
    "sk-my-app-config-v1",
    "sk-test-fixture-alpha-2",
    "sk-example-package-config-loader",
    "sk-sveltekit-adapter-node-v5",
    "sk-ui-button-primary-hover-2",
    "sk-build-artifact-linux-arm64",
    "sk-feature-flag-enable-v2-beta",
    "sk-api-client-retry-policy-3",
    "sk-release-2026-01-01-rc1",
    "sk-node-v20-alpine-3-19",
    "sk-module-auth-oauth2-pkce",
    "sk-service-mesh-v1beta1-route",
    "sk-icon-arrow-left-24px",
    "sk-i18n-locale-zh-cn-2026",
    "sk-MyReactRouterComponent",
    "sk-examplePackageVersion2",
    "sk-configurationmanager2",
    "npm_package_dependencies_react",
    "npm_config_registry_url_override",
    "pk_test_user_profile_handler",
    "hf_model_config_cache_directory",
    "pypi-example-package-version-2",
    "node_modules/sk-example-package-version-2/dist/index.js",
    "sk-example-package-version-2@2.1.0",
    "https://registry.npmjs.org/sk-react-router-dom-v6/-/sk-react-router-dom-v6-6.28.0.tgz",
];

fn synthetic_secrets() -> Vec<(&'static str, String)> {
    // Assemble synthetic test tokens at runtime so static secret scanners do not flag fixtures.
    let tok = |prefix: &str, body: &str| format!("{prefix}{body}");
    let pem_line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCpr15Fixture0/";
    vec![
        (
            "openai-legacy",
            tok("sk-", "9fK2mP7xQ4vL8nR3tW6yB1cD5eG0hJ2kM4pS7uV9wX1zY3aB"),
        ),
        (
            "openai-t3blbkfj",
            format!(
                "{}{}{}",
                "sk-xY9zK2mN4pQ7rS1t", "T3Blbk", "FJ8vW3wX5yZ0aB2cD4eF6g"
            ),
        ),
        (
            "openai-hex32",
            tok("sk-", "a1b2c3d4e5f60718293a4b5c6d7e8f90"),
        ),
        ("openai-tagged", tok("sk-live-", "1234567890abcdef12345678")),
        (
            "openai-uuid",
            tok("sk-", "550e8400-e29b-41d4-a716-446655440000"),
        ),
        (
            "openai-b64url-sep",
            tok("sk-", "aB3dE6fG9h-J2kL5mN8pQ_rS1tU4vW7x"),
        ),
        (
            "openai-proj",
            tok("sk-proj-", "AbCdEf123456_GhIjKl789012-MnOpQr345678"),
        ),
        (
            "openai-svcacct",
            tok("sk-svcacct-", "9fK2mP7xQ4vL8nR3tW6yB1cD5eG0hJ2k"),
        ),
        (
            "openrouter",
            tok(
                "sk-or-v1-",
                "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90",
            ),
        ),
        (
            "anthropic",
            tok("sk-ant-api03-", "xY9zK2mN4pQ7rS1t8vW3wX5yZ0aB2cD4eF6g-AA"),
        ),
        (
            "github-ghp",
            tok("ghp_", "9fK2mP7xQ4vL8nR3tW6yB1cD5eG0hJ2kM4pS"),
        ),
        (
            "github-pat",
            tok(
                "github_pat_",
                "11ABCDEFG0123456789abc_defGHI0123456789jklMNO0123456789pqrSTU",
            ),
        ),
        ("aws-akia", tok("AKIA", "IOSFODNN7EXAMPLE")),
        (
            "slack-xoxb",
            tok(
                "xoxb-",
                "123456789012-123456789012-AbCdEf1234567890GhIjKlMn",
            ),
        ),
        (
            "npm-token",
            tok("npm_", "1a2B3c4D5e6F7g8H9i0J1k2L3m4N5o6P7q8R"),
        ),
        (
            "pem-complete",
            format!("-----BEGIN RSA PRIVATE KEY-----\n{pem_line}\n-----END RSA PRIVATE KEY-----"),
        ),
        (
            "pem-truncated",
            format!("-----BEGIN OPENSSH PRIVATE KEY-----\n{pem_line}\n{pem_line}"),
        ),
        (
            "wireguard-key",
            "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=".into(),
        ),
    ]
}

#[tokio::test]
async fn code_literals_zero_false_positives_and_real_secrets_full_recall_and_restore() {
    assert!(BENIGN_CODE_LITERALS.len() >= 20);
    let secrets = synthetic_secrets();
    assert!(secrets.len() >= 15);

    let (upstream_url, cap) = spawn_mock(StatusCode::OK, None, None).await;
    let home = TempHome::new("matrix");
    // Legacy magpie.json without `"privacy"` field must default to inherit (redact under --privacy).
    home.write_registry(&json!({
        "schema_version": 1,
        "providers": {
            "cloud": {
                "name": "cloud",
                "protocol": "openai",
                "base_url": upstream_url,
                "api_key": "sk-upstream-auth",
                "models": ["gpt-5"],
                "enabled": true
            }
        }
    }));
    let gw = GatewayProc::start(&home, &[]).await;
    let client = reqwest::Client::new();

    // 1. All 28 benign code literals in message text AND nested tool-call arguments: 0 redactions!
    let benign_text = BENIGN_CODE_LITERALS.join(" | ");
    let nested_tool_args = json!({
        "package": "sk-example-package-version-2",
        "dependencies": {
            "sk-react-router-dom-v6": "^6.28.0",
            "sk-theme-dark-mode-2026": "2.0.1",
            "sk-my-app-config-v1": "file:../packages/sk-my-app-config-v1"
        },
        "env_name": "npm_package_dependencies_react",
        "path": "crates/sk-build-artifact-linux-arm64/src/lib.rs"
    })
    .to_string();
    let payload = json!({
        "model": "cloud/gpt-5",
        "messages": [
            {"role": "user", "content": benign_text},
            {
                "role": "assistant",
                "content": Value::Null,
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {"name": "inspect_pkg", "arguments": nested_tool_args}
                }]
            }
        ]
    });
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let upstream_seen = cap.last_body();
    assert!(
        !upstream_seen.contains("{{"),
        "false positive placeholder sent upstream: {upstream_seen}"
    );
    for literal in BENIGN_CODE_LITERALS {
        assert!(
            upstream_seen.contains(literal),
            "code literal altered upstream: {literal}"
        );
    }
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], benign_text);
    assert_eq!(
        body["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"],
        nested_tool_args
    );

    // 2. All 18 synthetic real-format secrets (including WireGuard & truncated PEM): 100% masked upstream and 100% restored downstream!
    let mut secret_lines = Vec::new();
    for (name, val) in &secrets {
        if *name == "wireguard-key" {
            secret_lines.push(format!("[Interface]\nPrivateKey = {val}"));
        } else {
            secret_lines.push(format!("{name}: {val}"));
        }
    }
    let mixed_prompt = format!(
        "pkg=sk-example-package-version-2\n{}\ntail=sk-react-router-dom-v6",
        secret_lines.join("\n")
    );
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "cloud/gpt-5",
            "messages": [{"role": "user", "content": mixed_prompt}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let upstream_seen = cap.last_body();
    for (name, val) in &secrets {
        assert!(
            !upstream_seen.contains(val.as_str()),
            "secret `{name}` leaked in plaintext upstream!"
        );
    }
    assert!(upstream_seen.contains("sk-example-package-version-2"));
    assert!(upstream_seen.contains("sk-react-router-dom-v6"));
    let body: Value = resp.json().await.unwrap();
    assert_eq!(
        body["choices"][0]["message"]["content"].as_str().unwrap(),
        mixed_prompt
    );
}

#[tokio::test]
async fn failover_from_exempt_local_to_external_redacts_and_restores_on_429_and_529() {
    let secret_api = format!(
        "{}{}",
        "sk-ant-api03-", "xY9zK2mN4pQ7rS1t8vW3wX5yZ0aB2cD4eF6g-AA"
    );
    let secret_aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    let secret_wg = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
    let benign_pkg = "sk-example-package-version-2";
    let prompt =
        format!("pkg={benign_pkg} key={secret_api} aws={secret_aws}\nPrivateKey = {secret_wg}");

    for fail_status in [
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::from_u16(529).unwrap(),
    ] {
        let (local_url, local_cap) = spawn_mock(
            fail_status,
            Some(json!({"error":{"message":"busy","type":"overloaded_error"}}).to_string()),
            None,
        )
        .await;
        let (cloud_url, cloud_cap) = spawn_mock(StatusCode::OK, None, None).await;
        let home = TempHome::new(&format!("failover-{}", fail_status.as_u16()));
        home.write_registry(&json!({
            "schema_version": 1,
            "providers": {
                "local-trusted": {
                    "name": "local-trusted",
                    "protocol": "openai",
                    "base_url": local_url,
                    "api_key": "sk-local-key",
                    "models": ["llama3"],
                    "privacy": "off",
                    "enabled": true
                },
                "public-cloud": {
                    "name": "public-cloud",
                    "protocol": "openai",
                    "base_url": cloud_url,
                    "api_key": "sk-cloud-key",
                    "models": ["gpt-5"],
                    "enabled": true
                }
            },
            "groups": {
                "hybrid": {
                    "name": "hybrid",
                    "strategy": "failover",
                    "targets": [
                        {"provider": "local-trusted", "model": "llama3"},
                        {"provider": "public-cloud", "model": "gpt-5"}
                    ]
                }
            }
        }));
        let gw = GatewayProc::start(&home, &[]).await;
        let client = reqwest::Client::new();

        // Test both buffered JSON and SSE streaming responses.
        for stream in [false, true] {
            let resp = client
                .post(gw.url("/v1/chat/completions"))
                .json(&json!({
                    "model": "group/hybrid",
                    "stream": stream,
                    "messages": [{"role": "user", "content": prompt}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            assert_eq!(
                resp.headers()
                    .get("x-magpie-provider")
                    .and_then(|v| v.to_str().ok()),
                Some("public-cloud")
            );
            assert_eq!(
                resp.headers()
                    .get("x-magpie-failover-from")
                    .and_then(|v| v.to_str().ok()),
                Some("local-trusted")
            );

            // Hop 1 (exempt local-trusted) received plaintext secrets.
            let local_body = local_cap.last_body();
            assert!(local_body.contains(&secret_api));
            assert!(local_body.contains(&secret_aws));
            assert!(local_body.contains(secret_wg));
            assert!(local_body.contains(benign_pkg));
            assert!(!local_body.contains("{{API_KEY_"));
            assert!(!local_body.contains("{{PRIVATE_KEY_"));

            // Hop 2 (public-cloud, inherit privacy) received redacted placeholders and 0 plaintext secrets!
            let cloud_body = cloud_cap.last_body();
            assert!(
                !cloud_body.contains(&secret_api),
                "leaked api key to cloud!"
            );
            assert!(
                !cloud_body.contains(&secret_aws),
                "leaked aws key to cloud!"
            );
            assert!(!cloud_body.contains(secret_wg), "leaked wg key to cloud!");
            assert!(cloud_body.contains("{{API_KEY_"));
            assert!(cloud_body.contains("{{PRIVATE_KEY_"));
            assert!(cloud_body.contains(benign_pkg));

            // Client receives fully restored plaintext!
            if stream {
                let wire = resp.text().await.unwrap();
                assert_eq!(collect_sse_content(&wire), prompt);
            } else {
                let body: Value = resp.json().await.unwrap();
                assert_eq!(body["choices"][0]["message"]["content"], prompt);
            }
        }
    }
}

#[tokio::test]
async fn failover_from_redacted_external_to_exempt_local_never_leaks_placeholders_or_mixes_vaults()
{
    let secret_api = format!("{}{}", "sk-proj-", "AbCdEf123456_GhIjKl789012-MnOpQr345678");
    let (cloud_url, cloud_cap) = spawn_mock(
        StatusCode::from_u16(529).unwrap(),
        Some(json!({"error":{"message":"overloaded"}}).to_string()),
        None,
    )
    .await;
    // Exempt local replies with the raw secret AND a literal placeholder-like token.
    // The gateway must NOT run restoration on the exempt local provider's reply.
    let (local_url, local_cap) = spawn_mock(StatusCode::OK, None, None).await;

    let home = TempHome::new("reverse-failover");
    home.write_registry(&json!({
        "schema_version": 1,
        "providers": {
            "public-cloud": {
                "name": "public-cloud",
                "protocol": "openai",
                "base_url": cloud_url,
                "api_key": "sk-cloud-key",
                "models": ["gpt-5"],
                "enabled": true
            },
            "local-trusted": {
                "name": "local-trusted",
                "protocol": "openai",
                "base_url": local_url,
                "api_key": "sk-local-key",
                "models": ["llama3"],
                "privacy": "off",
                "enabled": true
            }
        },
        "groups": {
            "cloud-first": {
                "name": "cloud-first",
                "strategy": "failover",
                "targets": [
                    {"provider": "public-cloud", "model": "gpt-5"},
                    {"provider": "local-trusted", "model": "llama3"}
                ]
            }
        }
    }));
    let gw = GatewayProc::start(&home, &[]).await;
    let client = reqwest::Client::new();

    let prompt = format!("debug key={secret_api} pkg=sk-example-package-version-2");
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "group/cloud-first",
            "messages": [{"role": "user", "content": prompt}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-magpie-provider")
            .and_then(|v| v.to_str().ok()),
        Some("local-trusted")
    );

    // Hop 1 (public-cloud) saw redacted placeholder, 0 plaintext.
    let cloud_body = cloud_cap.last_body();
    assert!(!cloud_body.contains(&secret_api));
    let placeholder_start = cloud_body.find("{{API_KEY_").expect("cloud placeholder");
    let placeholder_end =
        cloud_body[placeholder_start..].find("}}").unwrap() + placeholder_start + 2;
    let cloud_placeholder = &cloud_body[placeholder_start..placeholder_end];

    // Hop 2 (local-trusted) saw clean plaintext, ZERO placeholders leaked from Hop 1!
    let local_body = local_cap.last_body();
    assert!(local_body.contains(&secret_api));
    assert!(!local_body.contains("{{API_KEY_"));

    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], prompt);

    // Second request directly to local-trusted discussing Hop 1's exact placeholder text:
    // because local-trusted is exempt (`privacy: off`), the gateway must NOT substitute
    // the vault entry from Hop 1 into local-trusted's response!
    let discuss_placeholder = format!("placeholder syntax is {cloud_placeholder}");
    let resp2 = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "local-trusted/llama3",
            "messages": [{"role": "user", "content": discuss_placeholder}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2: Value = resp2.json().await.unwrap();
    assert_eq!(
        body2["choices"][0]["message"]["content"],
        discuss_placeholder
    );
}

#[tokio::test]
async fn untrusted_http_headers_cannot_bypass_privacy_redaction() {
    let secret = format!(
        "{}{}",
        "sk-ant-api03-", "xY9zK2mN4pQ7rS1t8vW3wX5yZ0aB2cD4eF6g-AA"
    );
    let (cloud_url, cloud_cap) = spawn_mock(StatusCode::OK, None, None).await;
    let home = TempHome::new("header-bypass");
    home.write_registry(&json!({
        "schema_version": 1,
        "providers": {
            "public-cloud": {
                "name": "public-cloud",
                "protocol": "openai",
                "base_url": cloud_url,
                "api_key": "sk-cloud-key",
                "models": ["gpt-5"],
                "enabled": true
            }
        }
    }));
    let gw = GatewayProc::start(&home, &[]).await;
    let client = reqwest::Client::new();

    let prompt = format!("do not leak {secret}");
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .header("x-magpie-privacy", "off")
        .header("x-magpie-skip-privacy", "true")
        .header("x-magpie-privacy-mode", "disabled")
        .header("x-privacy-bypass", "1")
        .json(&json!({
            "model": "public-cloud/gpt-5",
            "messages": [{"role": "user", "content": prompt}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);

    let upstream_seen = cloud_cap.last_body();
    assert!(
        !upstream_seen.contains(&secret),
        "malicious header bypassed privacy redaction!"
    );
    assert!(upstream_seen.contains("{{API_KEY_"));
    assert!(!cloud_cap.has_header("x-magpie-privacy"));
    assert!(!cloud_cap.has_header("x-magpie-skip-privacy"));
    assert!(!cloud_cap.has_header("x-magpie-privacy-mode"));
    assert!(!cloud_cap.has_header("x-privacy-bypass"));

    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], prompt);

    // Client request body carrying `"privacy": "off"` (or `"skip_privacy": true`) must also
    // fail to bypass an `inherit` provider's privacy redaction.
    let body_bypass_resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "public-cloud/gpt-5",
            "privacy": "off",
            "skip_privacy": true,
            "messages": [{"role": "user", "content": prompt}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(body_bypass_resp.status(), StatusCode::OK);
    let upstream_seen_body_bypass = cloud_cap.last_body();
    assert!(
        !upstream_seen_body_bypass.contains(&secret),
        "request body privacy=off bypassed privacy redaction!"
    );
    assert!(upstream_seen_body_bypass.contains("{{API_KEY_"));
    let body2: Value = body_bypass_resp.json().await.unwrap();
    assert_eq!(body2["choices"][0]["message"]["content"], prompt);
}

#[tokio::test]
async fn exempt_local_provider_direct_success_skips_redaction_and_does_not_pollute_vault() {
    let secret = format!(
        "{}{}",
        "sk-ant-api03-", "xY9zK2mN4pQ7rS1t8vW3wX5yZ0aB2cD4eF6g-AA"
    );
    let (local_url, local_cap) = spawn_mock(StatusCode::OK, None, None).await;
    let (cloud_url, cloud_cap) = spawn_mock(StatusCode::OK, None, None).await;
    let home = TempHome::new("exempt-direct");
    home.write_registry(&json!({
        "schema_version": 1,
        "providers": {
            "local-trusted": {
                "name": "local-trusted",
                "protocol": "openai",
                "base_url": local_url,
                "api_key": "sk-local-key",
                "models": ["llama3"],
                "privacy": "off",
                "enabled": true
            },
            "public-cloud": {
                "name": "public-cloud",
                "protocol": "openai",
                "base_url": cloud_url,
                "api_key": "sk-cloud-key",
                "models": ["gpt-5"],
                "enabled": true
            }
        },
        "groups": {
            "hybrid": {
                "name": "hybrid",
                "strategy": "failover",
                "targets": [
                    {"provider": "local-trusted", "model": "llama3"},
                    {"provider": "public-cloud", "model": "gpt-5"}
                ]
            }
        }
    }));
    let gw = GatewayProc::start(&home, &[]).await;
    let client = reqwest::Client::new();

    let prompt = format!("discussing privacy rules with {secret}");
    let resp = client
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({
            "model": "group/hybrid",
            "messages": [{"role": "user", "content": prompt}]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(local_cap.hits(), 1);
    assert_eq!(cloud_cap.hits(), 0);
    assert!(local_cap.last_body().contains(&secret));
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["choices"][0]["message"]["content"], prompt);

    let status: Value = client
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["privacy"]["enabled"], true);
    assert_eq!(status["privacy"]["redacted_count"], 0);
    assert_eq!(status["privacy"]["unique_values"], 0);
}

#[test]
fn cli_provider_add_update_show_and_legacy_compat_for_privacy_policy() {
    let home = TempHome::new("cli-privacy");
    // 1. Add trusted provider with --privacy off
    let add = home.cli(&[
        "provider",
        "add",
        "local-ollama",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:11434",
        "--models",
        "llama3",
        "--privacy",
        "off",
    ]);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );

    let show = home.cli(&["provider", "show", "local-ollama", "--json"]);
    assert!(show.status.success());
    let shown: Value = serde_json::from_slice(&show.stdout).unwrap();
    assert_eq!(shown["privacy"], "off");

    let list_text = home.cli(&["provider", "list"]);
    assert!(list_text.status.success());
    assert!(
        String::from_utf8_lossy(&list_text.stdout).contains("[privacy:off]"),
        "{}",
        String::from_utf8_lossy(&list_text.stdout)
    );

    // 2. Update back to --privacy inherit
    let upd = home.cli(&["provider", "update", "local-ollama", "--privacy", "inherit"]);
    assert!(
        upd.status.success(),
        "{}",
        String::from_utf8_lossy(&upd.stderr)
    );
    let show2 = home.cli(&["provider", "show", "local-ollama", "--json"]);
    assert!(show2.status.success());
    let shown2: Value = serde_json::from_slice(&show2.stdout).unwrap();
    assert_eq!(shown2["privacy"], "inherit");

    // 3. Legacy magpie.json without `"privacy"` loads cleanly as `"inherit"`.
    home.write_registry(&json!({
        "schema_version": 1,
        "providers": {
            "legacy-openai": {
                "name": "legacy-openai",
                "protocol": "openai",
                "base_url": "https://api.openai.com",
                "api_key": "sk-legacy-key",
                "models": ["gpt-5"],
                "enabled": true
            }
        }
    }));
    let show_legacy = home.cli(&["provider", "show", "legacy-openai", "--json"]);
    assert!(show_legacy.status.success());
    let legacy_val: Value = serde_json::from_slice(&show_legacy.stdout).unwrap();
    assert_eq!(legacy_val["privacy"], "inherit");
}
