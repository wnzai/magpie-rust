//! Permanent security + UI contract tests for the built-in dashboard (`GET /dashboard`)
//! and the static website (`site/`).
//!
//! They run under plain `cargo test --locked` (and therefore in CI) against a real,
//! isolated `magpie-rust serve` process:
//! 1. `/dashboard` response: status, security headers, CSP, zero external assets.
//! 2. Palette contract: Apple-clean tokens present, zero warm-beige / coffee-brown colours.
//! 3. Hostile XSS payloads in provider, model, client, task and caller-key names are
//!    delivered by the real `/api/status` + `/api/quota` JSON and must be escaped by the
//!    dashboard's renderers (no raw `innerHTML` interpolation of untrusted values).
//! 4. Safety Controls panel and token / quota sections render the live gate and config
//!    in plain language, and the remote pause gate is reflected (`active` -> `paused` ->
//!    `active`) while a paused gateway really answers HTTP 503.
//! 5. `site/index.html` + `site/languages.js` keep the palette, version and i18n contract.

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command as StdCommand, Stdio},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const XSS_A: &str = "<img src=x onerror=window.__xss=1>";
const XSS_B: &str = "\"><svg/onload=window.__xss=1>";

/// Warm beige / cream and coffee brown-black tokens the visual rules forbid everywhere.
const BANNED_HEXES: &[&str] = &[
    "#F4EFE6", "#14110E", "#F7F3EA", "#1A1612", "#FEF7E8", "#8A5300", "#FBF7F0", "#F5F0E8",
    "#1C1814", "#2A241D",
];

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.env("HOME", home).arg("--home").arg(home).args(args);
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "magpie-rust {args:?} failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

struct Gateway {
    address: SocketAddr,
    child: Child,
}

impl Gateway {
    async fn start(home: &Path, ctrl: &Path) -> Self {
        let mut cmd = Command::new(magpie_bin());
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home);
        let mut child = cmd
            .arg("--home")
            .arg(home)
            .arg("serve")
            .args(["--listen", "127.0.0.1:0"])
            .arg("--control-dir")
            .arg(ctrl)
            .args(["--max-attempts", "3", "--max-task-requests", "40"])
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let first = timeout(Duration::from_secs(10), lines.next_line())
            .await
            .expect("gateway did not emit a listening line within 10s")
            .unwrap()
            .expect("gateway exited before listening");
        let ready: Value = serde_json::from_str(&first).unwrap_or_else(|e| panic!("{e}: {first}"));
        assert_eq!(
            ready["event"], "listening",
            "unexpected first line: {first}"
        );
        let address: SocketAddr = ready["address"].as_str().unwrap().parse().unwrap();
        // Keep draining stderr so the child never blocks on a full pipe.
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        Self { address, child }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

/// Seed an isolated home with two providers, a failover group, caller budgets and MCP.
/// Provider / group / caller names are validated to `[A-Za-z0-9._-]` by the CLI; model
/// names, task IDs and client headers are the untrusted strings the dashboard renders.
fn seed(home: &Path) {
    run_ok(
        home,
        &[
            "provider",
            "add",
            "openai-primary",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:1",
            "--api-key",
            "sk-audit-primary-never-leak",
            "--models",
            &format!("gpt-5.5,{XSS_A}"),
        ],
    );
    run_ok(
        home,
        &[
            "provider",
            "add",
            "deepseek-backup",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:2",
            "--api-key",
            "sk-audit-backup-never-leak",
            "--models",
            &format!("deepseek-v4,{XSS_B}"),
        ],
    );
    run_ok(
        home,
        &[
            "group",
            "add",
            "opus-pool",
            "models=openai-primary/gpt-5.5,deepseek-backup/deepseek-v4",
            "routing=failover",
        ],
    );
    run_ok(home, &["key", "add", "laptop", "--monthly-usd", "25"]);
    run_ok(home, &["key", "add", "ci-bot", "--daily-tokens", "250000"]);
    run_ok(
        home,
        &[
            "mcp",
            "add",
            "audit-mcp",
            "--client",
            "claude",
            "--",
            "/bin/echo",
        ],
    );
}

async fn wait_for_gate(base: &str, expected: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status: Value = client()
            .get(format!("{base}/api/status"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if status["gate"] == expected {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "gate never became `{expected}` (last: {})",
            status["gate"]
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn assert_no_banned_colors(what: &str, text: &str) {
    let upper = text.to_ascii_uppercase();
    for banned in BANNED_HEXES {
        assert!(
            !upper.contains(banned),
            "{what} contains forbidden warm-beige / coffee-brown colour {banned}"
        );
    }
}

/// 1 + 2 + 4: headers, palette, Safety Controls markup and plain-language quota sections.
#[tokio::test]
async fn dashboard_response_has_security_headers_clean_palette_and_safety_controls() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ctrl, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(ctrl.join("magpie-rust.gate"), "active 1").unwrap();
    seed(&home);
    let gw = Gateway::start(&home, &ctrl).await;

    let resp = client().get(gw.url("/dashboard")).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let headers = resp.headers().clone();
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["x-frame-options"], "DENY");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    assert_eq!(headers["cache-control"], "no-store");
    let csp = headers["content-security-policy"].to_str().unwrap();
    for directive in [
        "default-src 'none'",
        "frame-ancestors 'none'",
        "base-uri 'none'",
        "form-action 'none'",
    ] {
        assert!(csp.contains(directive), "CSP missing `{directive}`: {csp}");
    }
    let html = resp.text().await.unwrap();

    // Structure + zero external dependencies.
    assert!(html.starts_with("<!doctype html>") && html.trim_end().ends_with("</html>"));
    assert!(!html.contains("http://") && !html.contains("https://"));
    assert!(
        !html.contains("<link "),
        "dashboard must not link external stylesheets"
    );
    assert!(
        !html.contains("src=\"http"),
        "dashboard must not load remote scripts"
    );

    // Palette contract: pure white / cool gray / pure black CTA, obsidian dark.
    for required in ["#FFFFFF", "#F8FAFC", "#E5E7EB", "#0A0A0A", "#0B0B0E"] {
        assert!(
            html.contains(required),
            "dashboard missing palette token {required}"
        );
    }
    assert_no_banned_colors("dashboard HTML", &html);
    assert!(html.contains(":focus-visible") && html.contains("prefers-color-scheme:dark"));

    // Safety Controls panel: localized title, four scannable tiles, gate state hook.
    for required in [
        "id=\"safety-card\"",
        "id=\"safety-kpis\"",
        "data-label=\"safety\"",
        "function renderSafety",
        "id=\"gate-state\"",
        "data-gate=",
        "gateState",
        "loopGuard",
        "requestBudget",
        "maxAttempts",
        "gateResumeHint",
    ] {
        assert!(html.contains(required), "dashboard missing `{required}`");
    }
    // Token + quota sections must use the word "used" next to the percentage.
    assert!(html.contains("t(\"used\")"));

    // Every data-label in the markup must exist in the label table (no blank headings).
    for key in html
        .match_indices("data-label=\"")
        .map(|(i, _)| &html[i + "data-label=\"".len()..])
        .map(|rest| &rest[..rest.find('"').unwrap()])
    {
        assert!(
            [" ", ",", "{"]
                .iter()
                .any(|p| html.contains(&format!("{p}{key}:["))),
            "data-label `{key}` has no entry in labels"
        );
    }
}

/// 3: hostile names delivered by the real status/quota JSON stay inert.
#[tokio::test]
async fn hostile_names_in_live_api_data_are_escaped_by_the_dashboard() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl).unwrap();
    fs::write(ctrl.join("magpie-rust.gate"), "active 1").unwrap();
    seed(&home);
    let gw = Gateway::start(&home, &ctrl).await;
    let c = client();

    // A rejected request records a trace row with the hostile client header.
    let _ = c
        .post(gw.url("/v1/chat/completions"))
        .header("content-type", "application/json")
        .header("user-agent", format!("audit-client {XSS_B}"))
        .header("x-magpie-task-id", "refactor-auth-42")
        .json(&json!({"model": "group/opus-pool", "messages": [{"role": "user", "content": "audit"}]}))
        .send()
        .await
        .unwrap();

    let status: Value = c
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let quota: Value = c
        .get(gw.url("/api/quota?window=today&offline=true"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // The API really carries the hostile strings (otherwise the test proves nothing).
    let api_text = status.to_string() + &quota.to_string();
    assert!(api_text.contains(XSS_A) || api_text.contains(XSS_B));
    assert!(!api_text.contains("sk-audit-primary-never-leak"));
    assert!(!api_text.contains("sk-audit-backup-never-leak"));
    assert_eq!(status["config"]["max_attempts"], 3);
    assert_eq!(status["config"]["max_task_requests"], 40);

    let html = c
        .get(gw.url("/dashboard"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_no_banned_colors("dashboard HTML", &html);

    // Single escaping helper, and every untrusted interpolation goes through it.
    let script = html
        .split("<script>")
        .nth(1)
        .unwrap()
        .split("</script>")
        .next()
        .unwrap();
    let esc_uses = script.matches("esc(").count();
    assert!(
        esc_uses >= 40,
        "expected the esc() helper to guard renderers, found {esc_uses}"
    );
    // Untrusted fields reach markup only through esc(). Some (route parts, failover
    // reasons) are first composed into a local string, which is then escaped, so the check
    // targets direct markup contexts: `>${field` or `="${field` would bypass the helper.
    for field in [
        "p.name",
        "g.name",
        "x.spec",
        "b.name",
        "b.scope",
        "s.name",
        "s.transport",
        "r.model",
        "r.gateway",
        "tk.id",
        "r.reason",
        "r.client",
        "r.account",
        "r.request_model",
        "r.routed_model",
        "r.provider",
        "cd.key",
        "cd.provider",
        "e.reason",
        "e.group",
        "uq.provider",
        "uq.group",
        "uq.unit",
        "rl.provider",
        "rl.window",
        "a.message",
        "oa.src",
        "oa.kind",
        "oa.plan",
    ] {
        for ctx in [">", "=\""] {
            // `${field?` / `${field&&` are conditionals whose branches are checked separately.
            let raw = format!("{ctx}${{{field}");
            let direct = script.match_indices(&raw).any(|(i, _)| {
                let next = script[i + raw.len()..].chars().next();
                matches!(next, Some('}') | Some('|') | Some('+'))
            });
            assert!(
                !direct,
                "`{field}` spliced into markup without esc(): {raw}"
            );
        }
    }
    for escaped in [
        "${esc(p.name)}",
        "${esc(g.name)}",
        "${esc(x.spec)}",
        "${esc(tk.id)}",
        "${esc(route)}",
        "${esc(cd.key)}",
        "${esc(r.account)}",
        "${esc(b.name)}",
        "${esc(uq.group)}",
        "${esc(m)}",
    ] {
        assert!(
            script.contains(escaped),
            "expected escaped interpolation {escaped}"
        );
    }
    // Numeric API fields are coerced before they reach markup.
    assert!(script.contains("${Number(u.requests)||0} req"));
    assert!(script.contains("${Number(tk.requests?.used)||0}"));
    // The payloads themselves must never appear verbatim in the served document.
    assert!(!html.contains(XSS_A) && !html.contains(XSS_B));
    // Attribute contexts are quoted, and the helper covers all five HTML metacharacters.
    assert!(script.contains(r#"replace(/[&<>"']/g"#));
    assert!(script.contains(r#""&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;""#));
}

/// 4: the remote pause gate is reflected by `/api/status` and really blocks traffic.
#[tokio::test]
async fn remote_pause_gate_reflects_in_status_and_blocks_requests() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let ctrl = tmp.path().join("ctrl");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&ctrl).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ctrl, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let gate = ctrl.join("magpie-rust.gate");
    fs::write(&gate, "active 1").unwrap();
    seed(&home);
    let gw = Gateway::start(&home, &ctrl).await;
    let c = client();
    let base = gw.url("");

    let active = wait_for_gate(&base, "active").await;
    assert!(active["providers"].as_array().unwrap().len() >= 2);
    assert!(
        active["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["name"] == "opus-pool")
    );
    assert!(
        active["budgets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"] == "laptop")
    );

    fs::write(&gate, "paused 1").unwrap();
    let paused = wait_for_gate(&base, "paused").await;
    assert_eq!(paused["config"]["max_attempts"], 3);
    let blocked = c
        .post(gw.url("/v1/chat/completions"))
        .json(&json!({"model": "group/opus-pool", "messages": [{"role": "user", "content": "x"}]}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(blocked.headers()["x-should-retry"], "false");
    assert!(blocked.text().await.unwrap().contains("paused"));

    fs::write(&gate, "active 2").unwrap();
    wait_for_gate(&base, "active").await;
    // The dashboard renders all three states and the resume hint from the same status JSON.
    let html = c
        .get(gw.url("/dashboard"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for state in ["\"active\"", "\"paused\"", "\"open\""] {
        assert!(
            html.contains(state),
            "renderSafety does not handle gate state {state}"
        );
    }
    assert!(html.contains("gate-banner"));
}

/// 5: static website contract (palette, release tag, i18n completeness, no external CSS/JS).
#[test]
fn site_keeps_palette_version_and_i18n_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let html = fs::read_to_string(root.join("site/index.html")).unwrap();
    let js = fs::read_to_string(root.join("site/languages.js")).unwrap();
    let manifest = fs::read_to_string(root.join("site/site.webmanifest")).unwrap();
    assert!(!manifest.is_empty());

    let version = env!("CARGO_PKG_VERSION");
    for required in ["#FFFFFF", "#F8FAFC", "#E5E7EB", "#0A0A0A", "#0B0B0E"] {
        assert!(
            html.contains(required),
            "site/index.html missing palette token {required}"
        );
    }
    assert_no_banned_colors("site/index.html", &html);
    assert_no_banned_colors("site/languages.js", &js);
    assert!(
        html.contains(&format!("v{version}")),
        "site must show the current release v{version}"
    );
    assert!(html.contains("prefers-reduced-motion"));

    // Mobile header controls must meet the 44px tap-target guideline.
    assert!(html.contains(".theme-btn { width: 2.75rem; height: 2.75rem; }"));

    // Every language keeps the same key set (parsed with a tolerant scanner).
    let languages = ["en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"];
    for lang in languages {
        let needle = format!("\n  \"{lang}\": {{");
        assert!(js.contains(&needle), "languages.js missing locale {lang}");
    }
    let key_count = |block: &str| {
        block
            .lines()
            .filter(|l| l.trim_start().starts_with('"') && l.contains("\": \""))
            .count()
    };
    let mut counts = Vec::new();
    for lang in languages {
        let start = js.find(&format!("\n  \"{lang}\": {{")).unwrap();
        let rest = &js[start..];
        let end = rest[1..]
            .find("\n  \"")
            .map(|i| i + 1)
            .unwrap_or(rest.len());
        counts.push((lang, key_count(&rest[..end])));
    }
    let expected = counts[0].1;
    assert!(
        expected > 300,
        "unexpectedly small English key set: {expected}"
    );
    for (lang, n) in &counts {
        assert_eq!(
            *n, expected,
            "locale {lang} has {n} keys, English has {expected}"
        );
    }

    // The Playwright audit script is part of the repository.
    let audit: PathBuf = root.join("site/tests/visual_audit.pw.mjs");
    assert!(audit.exists(), "missing {}", audit.display());
}
