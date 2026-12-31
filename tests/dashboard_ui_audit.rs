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

// Keep doctor, fixture setup, quota and the gateway on the same ledger even
// when the runner has exported a separate XDG config directory.
fn isolated_command(home: &Path) -> StdCommand {
    let mut cmd = StdCommand::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.to_ascii_uppercase().starts_with("MAGPIE_") {
            cmd.env_remove(k);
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
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .arg("--home")
        .arg(home);
    cmd
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let mut cmd = isolated_command(home);
    cmd.args(args);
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
        let mut child = Command::from(isolated_command(home))
            .arg("serve")
            .args(["--listen", "127.0.0.1:0"])
            .arg("--control-dir")
            .arg(ctrl)
            .args([
                "--max-attempts",
                "3",
                "--max-task-requests",
                "40",
                "--privacy",
            ])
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
    let doctor: Value =
        serde_json::from_str(&run_ok(home, &["doctor", "--clients-only", "--json"])).unwrap();
    let paths = doctor["client_paths"].as_object().unwrap();
    assert!(!paths.is_empty());
    for path in paths.values() {
        assert!(Path::new(path.as_str().unwrap()).starts_with(home));
    }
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
            magpie_bin(),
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

#[path = "dashboard_ui_audit/storage.rs"]
mod storage;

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
    assert!(
        html.contains(".account-provider{min-width:0;white-space:normal;overflow-wrap:anywhere}")
    );
    assert!(html.contains(".account-slot{white-space:nowrap;flex:none"));

    // Safety Controls panel: localized title, five scannable tiles, gate state hook.
    for required in [
        "id=\"safety-card\"",
        "id=\"safety-kpis\"",
        "data-label=\"safety\"",
        "function renderSafety",
        "id=\"gate-state\"",
        "data-gate=",
        "gateState",
        "privacyGuard",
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
        "${esc(str(p.name))}",
        "${esc(str(g.name))}",
        "${esc(str(tk.id))}",
        "${esc(route)}",
        "${esc(cd.provider)}",
        "${esc([cooldownReason(cd),...scopes].join(\" · \"))}",
        "${esc(str(r.account))}",
        "${esc(str(b.name))}",
        "${esc(str(uq.group))}",
        "${esc(m)}",
    ] {
        assert!(
            script.contains(escaped),
            "expected escaped interpolation {escaped}"
        );
    }
    // Numbers are coerced by fin()/num() before arithmetic, .toFixed or CSS widths.
    for helper in [
        "const fin=v=>",
        "const num=v=>",
        "const arr=v=>",
        "const obj=v=>",
        "const str=v=>",
        "const pctOf=",
        "const pctTxt=",
        "const pctW=",
    ] {
        assert!(script.contains(helper), "missing numeric guard `{helper}`");
    }
    for raw in [
        "pct.toFixed(",
        "Math.min(100,pct)",
        "Math.min(100,rp)",
        "(c.hit_rate_pct||0).toFixed",
        "(b.tokens_per_minute||0).toFixed",
        "Number(a.used_percent||0).toFixed",
    ] {
        assert!(
            !script.contains(raw),
            "unguarded numeric formatting `{raw}`"
        );
    }
    // The payloads themselves must never appear verbatim in the served document.
    assert!(!html.contains(XSS_A) && !html.contains(XSS_B));
    // Attribute contexts are quoted, and the helper covers all five HTML metacharacters.
    assert!(script.contains(r#"replace(/[&<>"']/g"#));
    assert!(script.contains(r#""&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;""#));
}

/// Runs the dashboard's own script in Node against a DOM stub with malformed / hostile
/// `/api/status`, `/api/quota` and SSE data. No renderer may throw, and no output may
/// contain `NaN`, `Infinity`, `undefined`, `[object Object]` or raw markup from payloads.
#[test]
fn malformed_numbers_and_shapes_never_throw_or_render_nan() {
    let node_ok = StdCommand::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !node_ok {
        if std::env::var_os("CI").is_some() {
            panic!("node is required in CI for the dashboard malformed-data test");
        }
        eprintln!("skipping: node not found");
        return;
    }
    let src =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/dashboard_html.rs"))
            .unwrap();
    let html = src
        .split("r##\"")
        .nth(1)
        .unwrap()
        .split("\"##;")
        .next()
        .unwrap();
    let script = html
        .split("<script>")
        .nth(1)
        .unwrap()
        .split("</script>")
        .next()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dash = dir.path().join("dashboard.js");
    fs::write(&dash, script).unwrap();
    let harness = dir.path().join("harness.js");
    fs::write(&harness, MALFORMED_HARNESS).unwrap();
    let out = StdCommand::new("node")
        .arg(&harness)
        .arg(&dash)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "malformed-data harness failed:\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stdout.contains("MALFORMED_OK"),
        "harness did not finish: {stdout}"
    );
}

const MALFORMED_HARNESS: &str = r#"
const fs = require("fs");
const vm = require("vm");
const XSS_A = "<img src=x onerror=window.__xss=1>";
const XSS_B = "\"><svg/onload=window.__xss=1>";
const els = new Map();
const classList = () => { const s = new Set(); return { add: c => s.add(c), remove: c => s.delete(c), contains: c => s.has(c), toggle: (c, on) => { (on ?? !s.has(c)) ? s.add(c) : s.delete(c); } }; };
const el = id => {
  if (!els.has(id)) els.set(id, { id, innerHTML: "", textContent: "", className: "", checked: false, href: "", dataset: {}, style: {}, classList: classList(), onclick: null, addEventListener() {}, querySelectorAll: () => [], querySelector: () => null });
  return els.get(id);
};
const ctx = {
  document: { getElementById: el, documentElement: { dataset: {}, lang: "en" }, querySelectorAll: () => [], addEventListener() {}, createRange: () => ({ selectNodeContents() {} }) },
  matchMedia: () => ({ matches: false, addEventListener() {} }),
  localStorage: { getItem: () => null, setItem() {} },
  navigator: { language: "en-US", clipboard: { writeText: async () => {} } },
  fetch: async () => ({ ok: false, json: async () => ({}) }),
  EventSource: function () { this.addEventListener = () => {}; },
  setInterval: () => 0, setTimeout: () => 0, clearTimeout() {}, getSelection: () => ({ removeAllRanges() {}, addRange() {} }),
  Date, Math, Number, String, JSON, Object, Array, Map, Set, Promise, RegExp, encodeURIComponent, console,
};
ctx.window = ctx; ctx.globalThis = ctx;
vm.createContext(ctx);
// Expose top-level let/const bindings the harness needs to set.
const src = fs.readFileSync(process.argv[2], "utf8") +
  "\n;globalThis.__set=(k,v)=>{if(k==='quota')quota=v;if(k==='status')statusData=v;if(k==='traces')traces=v;if(k==='cooldowns')cooldowns=v;};" +
  "\n;globalThis.__accountCheck=()=>{const saved=quota.by_account;delete quota.by_account;renderQuota();const cleared=document.getElementById('by-account-card').classList.contains('hidden')&&!document.getElementById('by-account').innerHTML&&!document.getElementById('by-account-sub').textContent;quota.by_account=saved;renderQuota();language();return cleared&&/Key slot|Key 槽位/.test(document.getElementById('by-account').innerHTML);};";
vm.runInContext(src, ctx);
const BAD = ["bad", null, undefined, NaN, Infinity, -Infinity, {}, [], "NaN", "", true, -5, 1e308, "12abc"];
const fail = [];
const fallbackBucket = { requests: 3, upstream_attempts: 3, client_requests: null, input_tokens: 4, output_tokens: 2, total_tokens: 6, cache_read_tokens: 0, cache_write_tokens: 0, cost_usd: 0, failovers: 1, unpriced_requests: 0 };
const accountBucket = { requests: 2, upstream_attempts: 3, client_requests: 2, input_tokens: 10, output_tokens: 5, total_tokens: 15, cache_read_tokens: 1, cache_write_tokens: 0, cost_usd: 0, failovers: 0, unpriced_requests: 0 };
for (let i = 0; i < BAD.length; i++) {
  const v = k => BAD[(i + k) % BAD.length];
  // String fields: "NaN"/"Infinity" are legitimate names, so use non-numeric junk instead.
  const SBAD = BAD.filter(x => x !== "NaN");
  const sv = k => SBAD[(i + k) % SBAD.length];
  const u = k => ({ input_tokens: v(k), output_tokens: v(k + 1), total_tokens: v(k + 2), cache_read_tokens: v(k + 3), cost_usd: v(k + 4), requests: "NaN", client_requests: v(k + 5), failovers: v(k + 6), status_429: v(k + 7), unpriced_requests: v(k + 8) });
  const budget = k => ({ name: k % 2 ? XSS_A : XSS_B, scope: XSS_B, unit: k % 2 ? "USD" : "tokens", used_percent: "bad", used: "oops", limit: null, reset_in_seconds: v(k) });
  const status = {
    gate: ["active", "paused", "open", "bogus", null, {}][i % 6],
    privacy: { enabled: v(1), redacted_count: v(2), restored_count: v(3) },
    config: { max_identical_requests: v(1), duplicate_window_ms: v(2), max_task_requests: "NaN", max_attempts: {}, retries: [] },
    current_provider: sv(3), failover_count: v(4),
    providers: [{ name: XSS_A, protocol: sv(1), enabled: true, auth: "oauth", oauth: { provider: {}, status: [], plan: XSS_B, expires_in_seconds: "bad", refresh_health: { state: "degraded", last_error_code: {} } } }, null, "x"],
    groups: [{ name: XSS_B, strategy: {}, targets: [{ provider: XSS_A, spec: {} }, null] }, { name: "g", targets: "str" }],
    failovers: [{ time_unix_ms: "bad", reason: {}, from: sv(1), to: {}, group: [] }, null],
    tasks: [{ id: XSS_A, requests_used_percent: "bad", requests: { used: "oops", limit: null }, input_bytes: { used: NaN, limit: "x" }, total_tokens: "NaN", cost_usd: "bad" }, { id: {}, requests: "s", input_bytes: [] }],
    budgets: [budget(1), "junk"],
    usage_ledger: { by_auth: { api_key: u(1), [XSS_A]: u(2) }, by_account: { "provider (K2)": accountBucket, "provider (key2/2)": accountBucket, "other-provider (key1/2)": accountBucket, "provider (PRIVATE_ACCOUNT)": accountBucket, "anonymous-provider": accountBucket, "fallback-provider (key3/3)": fallbackBucket, "unknown (key2/2)": accountBucket, "unknown (K2)": accountBucket } },
    extensions: { mcp_servers: [{ name: XSS_A, transport: {}, enabled: true, clients: "claude" }, null], plugins: [{ name: {}, package: [], version: {} }], plugin_routes: [{ model: XSS_B, gateway: {} }] },
  };
  const quota = {
    totals: { ...u(3), upstream_attempts: "bad" }, cache: { saved_usd: "bad", hit_rate_pct: "NaN" },
    burn_rate: { samples: "bad", observed_seconds: {}, usd_per_hour: Infinity, tokens_per_minute: "x", estimated_daily_limit_eta_seconds: "soon" },
    alerts: [{ severity: XSS_A, message: {}, used_percent: "bad" }, null],
    by_provider: { [XSS_A]: u(4), provider: accountBucket, "other-provider": accountBucket, "fallback-provider": fallbackBucket, ok: "junk" }, by_account: { "provider (K2)": accountBucket, "provider (key2/2)": accountBucket, "other-provider (key1/2)": accountBucket, "provider (PRIVATE_ACCOUNT)": accountBucket, "anonymous-provider": accountBucket, "fallback-provider (key3/3)": fallbackBucket, "unknown (key2/2)": accountBucket, "unknown (K2)": accountBucket }, by_model: "notobject", by_client: [u(5)],
    budgets: [budget(2), budget(3)],
    upstream_quotas: [{ ok: true, provider: XSS_A, group: {}, used_percent: "bad", remaining: "oops", unit: {}, limit: null }, { ok: true, provider: "p", group: "g", used: 30, limit: 120 }],
    rate_limits: [{ provider: XSS_B, window: [], used_percent: "bad", remaining: "oops", limit: null, reset_in_seconds: "x" }, { provider: "p", window: "w", remaining: 40, limit: 200 }],
  };
  const traces = [{ seq: 1, time_unix_ms: "bad", status: "bad", provider: {}, routed_model: [], request_model: XSS_A, client: {}, account: [], flags: "str", ttfb_ms: "x", duration_ms: {}, input_tokens: "NaN", cost_usd: "bad", reason: {} }, { seq: 2, status: 503, flags: [{}, null, "failover"], failover_from: {}, failover_reason: [] }];
  ctx.__set("quota", quota); ctx.__set("status", status); ctx.__set("traces", traces);
  ctx.__set("cooldowns", [{ key: {}, provider: [], until_unix_ms: Date.now() + 5000 }, { key: XSS_A, provider: XSS_A, reason: XSS_B, model: XSS_B, until_unix_ms: Date.now() + 5000 }]);
  for (const fn of ["renderQuota", "renderStatusPanels", "renderTraces", "renderCooldowns"]) {
    try { ctx[fn](); } catch (e) { fail.push(`case ${i} ${fn}: ${e && e.stack}`); }
  }
  for (const [id, e] of els) {
    const out = e.innerHTML + "\n" + e.textContent;
    const m = out.match(/.{0,40}(\bNaN\b|Infinity|undefined|\[object Object\]).{0,40}/);
    if (m) fail.push(`case ${i} #${id} renders "${m[0]}"`);
    if (out.includes(XSS_A) || out.includes(XSS_B) || /<img src=x|<svg\/onload/.test(out)) fail.push(`case ${i} #${id} contains raw payload markup`);
    const widths = [...e.innerHTML.matchAll(/width:([^%"]*)%/g)].map(x => x[1]);
    for (const w of widths) if (!/^\d+(\.\d+)?$/.test(w) || Number(w) > 100) fail.push(`case ${i} #${id} bad width ${w}`);
  }
  if (!/bar-row/.test(el("windows").innerHTML)) fail.push(`case ${i} quota rows missing`);
  if (!/bar-row/.test(el("budgets").innerHTML)) fail.push(`case ${i} budget rows missing`);
  if (!/Key slot 1\/2/.test(el("by-account").innerHTML) || !/Key slot 2\/2/.test(el("by-account").innerHTML)) fail.push(`case ${i} trusted account slots missing`);
  if (!/Unslotted account/.test(el("by-account").innerHTML)) fail.push(`case ${i} unslotted account missing`);
  if (/unknown/.test(el("by-account").innerHTML)) fail.push(`case ${i} unknown provider leaked`);
  if (!/3 upstream attempts/.test(el("by-account").innerHTML) || !/cache rd 1 \/ cache wr 0/.test(el("by-account").innerHTML) || !/2 req/.test(el("by-account").innerHTML)) fail.push(`case ${i} account details missing`);
  if (el("by-account").innerHTML.includes("PRIVATE_ACCOUNT")) fail.push(`case ${i} account identity leaked`);
  if (!/task-item/.test(el("tasks").innerHTML)) fail.push(`case ${i} task rows missing`);
  if ((el("safety-kpis").innerHTML.match(/class="kpi/g) || []).length !== 5) fail.push(`case ${i} safety tiles missing`);
}
// A filtered response that omits by_account must clear the old card rather than
// borrowing the full-period status fallback. Language changes must rerender slots.
if (!ctx.__accountCheck()) fail.push("missing by_account or language rerender failed");
if (fail.length) { console.log(fail.slice(0, 20).join("\n")); process.exit(1); }
console.log("MALFORMED_OK");
"#;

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
    assert_eq!(paused["config"]["max_task_input_bytes"], 8_388_608);
    assert_eq!(paused["privacy"]["enabled"], true);
    assert_eq!(paused["privacy"]["redacted_count"], 0);
    assert_eq!(paused["privacy"]["restored_count"], 0);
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

    // Read-only by design: the dashboard script only issues GET requests (fetch without a
    // method, EventSource) and documents copyable commands that write the private gate file.
    let script = html.split("<script>").nth(1).unwrap();
    for write in [
        "method:",
        "\"POST\"",
        "'POST'",
        "XMLHttpRequest",
        "sendBeacon",
        "<form",
    ] {
        assert!(
            !html.contains(write) || !script.contains(write),
            "dashboard must stay read-only, found `{write}`"
        );
    }
    for required in [
        "id=\"gate-cmds\"",
        "data-copy=\"gate-pause-cmd\"",
        "data-copy=\"gate-resume-cmd\"",
        "id=\"copy-status\" role=\"status\" aria-live=\"polite\"",
        "printf 'paused %s",
        "printf 'active %s",
        "mv -f \"$G.tmp\" \"$G\"",
    ] {
        assert!(
            html.contains(required),
            "dashboard missing read-only gate control `{required}`"
        );
    }
    // Every POST to the gateway's non-proxy routes is still rejected (no write hole).
    for path in [
        "/dashboard",
        "/api/status",
        "/api/quota",
        "/api/gate",
        "/api/pause",
        "/api/resume",
    ] {
        let r = c.post(gw.url(path)).send().await.unwrap();
        assert_ne!(
            r.status(),
            reqwest::StatusCode::OK,
            "POST {path} unexpectedly succeeded"
        );
        assert_ne!(
            r.status(),
            reqwest::StatusCode::NO_CONTENT,
            "POST {path} unexpectedly succeeded"
        );
    }
    let still: Value = c
        .get(gw.url("/api/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(still["gate"], "active", "an HTTP request changed the gate");

    // The copyable commands really drive the gate (same effect as mobile/companion.py).
    #[cfg(unix)]
    {
        let cmd = |name: &str| {
            script
                .split(&format!("const {name}=`"))
                .nth(1)
                .unwrap()
                .split('`')
                .next()
                .unwrap()
                .replace("\\\\n", "\\n")
        };
        for (name, expect) in [("GATE_PAUSE_CMD", "paused"), ("GATE_RESUME_CMD", "active")] {
            let status = StdCommand::new("sh")
                .arg("-c")
                .arg(cmd(name))
                .env("CTRL", &ctrl)
                .status()
                .unwrap();
            assert!(status.success(), "{name} failed");
            assert_eq!(fs::read_to_string(&gate).unwrap(), format!("{expect} 2\n"));
            wait_for_gate(&base, expect).await;
            let r = c
                .post(gw.url("/v1/chat/completions"))
                .json(&json!({"model": "group/opus-pool", "messages": [{"role": "user", "content": "x"}]}))
                .send()
                .await
                .unwrap();
            if expect == "paused" {
                assert_eq!(r.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
            } else {
                assert_ne!(r.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
            }
        }
    }
}

/// 5: static website contract (palette, release tag, i18n completeness, no external CSS/JS).
#[test]
fn site_keeps_palette_version_and_i18n_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let html = fs::read_to_string(root.join("site/index.html")).unwrap();
    let js = fs::read_to_string(root.join("site/languages.js")).unwrap();
    let manifest = fs::read_to_string(root.join("site/site.webmanifest")).unwrap();
    assert!(!manifest.is_empty());

    let source_version = env!("CARGO_PKG_VERSION");
    for required in ["#FFFFFF", "#F8FAFC", "#E5E7EB", "#0A0A0A", "#0B0B0E"] {
        assert!(
            html.contains(required),
            "site/index.html missing palette token {required}"
        );
    }
    assert_no_banned_colors("site/index.html", &html);
    assert_no_banned_colors("site/languages.js", &js);
    // Release metadata is prepared before its assets are published. The live
    // site must keep naming the published stable release until the Pages gate
    // observes every asset for the pending Cargo version.
    let stable_version = html
        .split("<span class=\"brand-ver\">v")
        .nth(1)
        .and_then(|rest| rest.split('<').next())
        .expect("site must expose a stable release version in the brand");
    assert!(
        Path::new(root)
            .join(format!("docs/releases/v{stable_version}.md"))
            .is_file(),
        "site stable release v{stable_version} must have release notes"
    );
    assert!(
        html.contains(&format!("releases/tag/v{stable_version}")),
        "site release notes must use the stable release tag v{stable_version}"
    );
    assert!(
        html.contains(&format!("releases/download/v{stable_version}/")),
        "site downloads must use the stable release tag v{stable_version}"
    );
    if stable_version != source_version {
        assert!(
            !html.contains(&format!("releases/download/v{source_version}/")),
            "site must not link unpublished Cargo version v{source_version}"
        );
    }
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
