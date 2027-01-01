//! Safe, redacted bridge between Magpie-Rust Desktop and the bundled CLI's
//! extension subcommands (`mcp`, `plugin host`, `plugin routes`).
//!
//! Safety invariants:
//! - Only enumerated, validated operations are exposed; never invokes a shell.
//! - `snapshot` stays strictly offline: never launches MCP backends or plugins,
//!   never grants trust, never elevates privileges, and never reads `~/.config/magpie`.
//! - Discovery probing (`mcp_probe`) runs only on explicit user action and uses
//!   discovery-only `mcp doctor --probe` (zero tool calls).
//! - Secrets, credentials, full `argv`, environment values, and host file paths
//!   are never returned to the webview.

use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::{Component, Path, PathBuf},
    process::{Output, Stdio},
};

use serde::Serialize;
use serde_json::{Value, json};

pub const CLIENTS: &[&str] = &[
    "openwork", "opencode", "claude", "codex", "gemini", "cursor",
];

const PROBE_STATES: &[&str] = &["ok", "auth", "error"];
const PROBE_REASONS: &[&str] = &[
    "notfound", "start", "exited", "timeout", "refused", "auth", "http", "protocol",
];
const PROBE_DETAILS: &[&str] = &[
    "plugin_disabled",
    "plugin_unregistered",
    "plugin_changed",
    "bun_unavailable",
    "plugin_host_missing",
    "plugin_host_mismatch",
];
const PLUGIN_STATUSES: &[&str] = &["enabled", "disabled", "changed", "unavailable"];
const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const MAX_UNPACK_BYTES: u64 = 32 * 1024 * 1024;
const MAX_UNPACK_ENTRIES: usize = 2048;
const MAX_CONFIG_OPTIONS_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct McpServerRow {
    pub name: String,
    pub transport: String,
    pub enabled: bool,
    pub all_clients: bool,
    pub clients: Vec<String>,
    pub visible_clients: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct McpSnapshot {
    pub supported: bool,
    pub probe_supported: bool,
    pub mcp_client_supported: bool,
    pub mcp_add_plugin_supported: bool,
    pub offline_ok: Option<bool>,
    pub error: Option<String>,
    pub servers: Vec<McpServerRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PluginRuntime {
    pub state: String,
    pub rss_bytes: u64,
}

impl Default for PluginRuntime {
    fn default() -> Self {
        Self {
            state: "idle".to_owned(),
            rss_bytes: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PluginHostRow {
    pub name: String,
    pub status: String,
    pub package: Option<String>,
    pub version: Option<String>,
    pub entry: Option<String>,
    pub digest_prefix: Option<String>,
    pub runtime: PluginRuntime,
    pub auth_methods: Vec<String>,
    pub configured: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PluginHostSnapshot {
    pub supported: bool,
    pub error: Option<String>,
    pub plugins: Vec<PluginHostRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PluginRouteRow {
    pub model: String,
    pub gateway: String,
    pub key_required: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PluginRoutesSnapshot {
    pub supported: bool,
    pub error: Option<String>,
    pub routes: Vec<PluginRouteRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ExtensionsSnapshot {
    pub clients: Vec<String>,
    pub mcp: McpSnapshot,
    pub plugin_host: PluginHostSnapshot,
    pub plugin_routes: PluginRoutesSnapshot,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct McpProbeRow {
    pub name: String,
    pub state: String,
    pub why: Option<String>,
    pub detail: Option<String>,
    pub protocol: Option<String>,
    pub list_ms: u64,
    pub tools: u64,
    pub clients: BTreeMap<String, u64>,
    pub drift: Option<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct McpProbeResult {
    pub supported: bool,
    pub results: Vec<McpProbeRow>,
}

/// Validates an MCP server name matching `src/mcp/config.rs`, additionally
/// rejecting a leading `-` so a name can never be parsed as a CLI option.
pub fn valid_mcp_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.contains("__")
        && !name.ends_with('_')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Validates a local plugin host name matching `src/plugin_host/mod.rs`,
/// additionally rejecting a leading `-`.
pub fn valid_plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn is_known_client(client: &str) -> bool {
    CLIENTS.contains(&client)
}

fn sanitize_package_name(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() || raw.len() > 64 {
        return None;
    }
    if raw.contains("..")
        || raw.contains('\\')
        || raw.contains(':')
        || raw.starts_with('/')
        || raw.starts_with('.')
        || raw.starts_with("sk-")
        || raw.starts_with("mgp_")
    {
        return None;
    }
    let valid_segment = |seg: &str, max_len: usize| -> bool {
        !seg.is_empty()
            && seg.len() <= max_len
            && seg.as_bytes()[0].is_ascii_alphanumeric()
            && !seg.starts_with("sk-")
            && !seg.starts_with("mgp_")
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    if let Some(rest) = raw.strip_prefix('@') {
        let (scope, pkg) = rest.split_once('/')?;
        if pkg.contains('/') || !valid_segment(scope, 32) || !valid_segment(pkg, 64) {
            return None;
        }
        return Some(raw.to_owned());
    }
    if raw.contains('/') || raw.contains('@') || !valid_segment(raw, 64) {
        return None;
    }
    Some(raw.to_owned())
}

fn sanitize_version(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() || raw.len() > 32 {
        return None;
    }
    if !raw.as_bytes()[0].is_ascii_alphanumeric()
        || raw.contains("..")
        || raw.starts_with("sk-")
        || raw.starts_with("mgp_")
    {
        return None;
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    {
        return None;
    }
    Some(raw.to_owned())
}

fn sanitize_entry_basename(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() || raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    let name = raw.rsplit(['/', '\\']).next()?;
    if name.is_empty()
        || name.len() > 64
        || matches!(name, "." | "..")
        || name.contains("..")
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || name.starts_with("sk-")
        || name.starts_with("mgp_")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return None;
    }
    Some(name.to_owned())
}

fn sanitize_digest_prefix(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(raw[..12].to_ascii_lowercase())
}

fn sanitize_loopback_gateway(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    let rest = raw.strip_prefix("http://")?;
    let addr: std::net::SocketAddr = rest.parse().ok()?;
    if !addr.ip().is_loopback() || addr.port() == 0 || raw != format!("http://{addr}") {
        return None;
    }
    Some(raw.to_owned())
}

fn sanitize_plugin_model(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.len() > 160 || !raw.starts_with("plugin/") {
        return None;
    }
    if !raw
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/-_.+".contains(&b))
    {
        return None;
    }
    Some(raw.to_owned())
}

fn run_cli(binary: &Path, config: &Path, args: &[&str]) -> Result<Output, String> {
    crate::gateway::command(binary)
        .env_remove("MAGPIE_RUST_HOME")
        .env("MAGPIE_RUST_CONFIG", config)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| "extCliUnavailable".to_owned())
}

fn is_cli_unsupported(output: &Output) -> bool {
    if output.status.code() != Some(2) {
        return false;
    }
    let lower = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
    lower.contains("unrecognized subcommand")
        || lower.contains("unexpected argument")
        || lower.contains("invalid subcommand")
        || lower.contains("wasn't expected")
        || lower.contains("usage:")
}

fn map_cli_error(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lower = text.to_ascii_lowercase();
    if lower.contains("lacks local registration")
        || lower.contains("differs from local registration")
    {
        return "extMcpIntegrityError".into();
    }
    if lower.contains("mcp.lock") || lower.contains("missing mcp lock") {
        return "extMcpLockError".into();
    }
    if lower.contains("mcp.json") || lower.contains("regular mcp file") {
        return "extMcpReadError".into();
    }
    if lower.contains("unknown or disabled mcp server") || lower.contains("unknown mcp server") {
        return "extMcpUnknown".into();
    }
    if lower.contains("registration changed during probe") {
        return "extMcpChanged".into();
    }
    if lower.contains("plugin changed") {
        return "extPluginChanged".into();
    }
    if lower.contains("unknown local plugin") {
        return "extPluginUnknown".into();
    }
    if lower.contains("plugin-host.json") {
        return "extPluginStateError".into();
    }
    "extActionFailed".into()
}

/// Strictly parses `magpie-rust mcp list` TSV output (`name\ttransport\tstatus\tclients`).
pub fn parse_mcp_list(stdout: &str) -> Result<Vec<McpServerRow>, String> {
    let mut rows = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() != 4 {
            return Err("extParseError".into());
        }
        let name = parts[0].trim();
        let transport = parts[1].trim();
        let status = parts[2].trim();
        let clients_col = parts[3].trim();
        if !valid_mcp_name(name)
            || !matches!(transport, "stdio" | "http")
            || !matches!(status, "enabled" | "disabled")
        {
            return Err("extParseError".into());
        }
        let enabled = status == "enabled";
        let (all_clients, clients) = if clients_col == "all" {
            (true, Vec::new())
        } else {
            let mut list = Vec::new();
            for item in clients_col.split(',') {
                let c = item.trim();
                if !is_known_client(c) {
                    return Err("extParseError".into());
                }
                if !list.iter().any(|existing| existing == c) {
                    list.push(c.to_owned());
                }
            }
            if list.is_empty() {
                return Err("extParseError".into());
            }
            (false, list)
        };
        let visible_clients = if !enabled {
            Vec::new()
        } else if all_clients {
            CLIENTS.iter().map(|c| (*c).to_owned()).collect()
        } else {
            CLIENTS
                .iter()
                .filter(|c| clients.iter().any(|allowed| allowed == *c))
                .map(|c| (*c).to_owned())
                .collect()
        };
        rows.push(McpServerRow {
            name: name.to_owned(),
            transport: transport.to_owned(),
            enabled,
            all_clients,
            clients,
            visible_clients,
        });
    }
    Ok(rows)
}

/// Strictly parses and redacts `magpie-rust plugin host list --json`.
pub fn parse_plugin_host_list(bytes: &[u8]) -> Result<Vec<PluginHostRow>, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| "extParseError".to_owned())?;
    let list = doc
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "extParseError".to_owned())?;
    let mut rows = Vec::new();
    for item in list {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| valid_plugin_name(n))
            .ok_or_else(|| "extParseError".to_owned())?;
        let status = item
            .get("status")
            .and_then(Value::as_str)
            .filter(|s| PLUGIN_STATUSES.contains(s))
            .ok_or_else(|| "extParseError".to_owned())?;
        let approval = item.get("approval");
        let runtime = parse_plugin_runtime(item.get("runtime"));
        let auth_methods = parse_auth_methods(item.get("auth_methods"));
        let configured = item
            .get("configured")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        rows.push(PluginHostRow {
            name: name.to_owned(),
            status: status.to_owned(),
            package: sanitize_package_name(
                approval
                    .and_then(|a| a.get("package"))
                    .and_then(Value::as_str),
            ),
            version: sanitize_version(
                approval
                    .and_then(|a| a.get("version"))
                    .and_then(Value::as_str),
            ),
            entry: sanitize_entry_basename(
                approval
                    .and_then(|a| a.get("entry"))
                    .and_then(Value::as_str),
            ),
            digest_prefix: sanitize_digest_prefix(
                approval
                    .and_then(|a| a.get("sha256"))
                    .and_then(Value::as_str),
            ),
            runtime,
            auth_methods,
            configured,
        });
    }
    Ok(rows)
}

fn parse_plugin_runtime(value: Option<&Value>) -> PluginRuntime {
    let Some(obj) = value.and_then(Value::as_object) else {
        return PluginRuntime::default();
    };
    let state = match obj.get("state").and_then(Value::as_str) {
        Some("running") => "running".to_owned(),
        _ => "idle".to_owned(),
    };
    let rss_bytes = obj.get("rss_bytes").and_then(Value::as_u64).unwrap_or(0);
    PluginRuntime { state, rss_bytes }
}

fn parse_auth_methods(value: Option<&Value>) -> Vec<String> {
    let Some(arr) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in arr.iter().take(8) {
        let raw = entry
            .as_str()
            .or_else(|| entry.get("label").and_then(Value::as_str))
            .or_else(|| entry.get("type").and_then(Value::as_str));
        if let Some(s) = raw.map(str::trim)
            && !s.is_empty()
            && s.len() <= 48
            && !s.bytes().any(|b| b < 0x20 || b == 0x7f)
            && !s.starts_with("sk-")
            && !s.starts_with("mgp_")
        {
            out.push(s.to_owned());
        }
    }
    out
}

/// Strictly parses and redacts `magpie-rust mcp doctor --probe [NAME] --json`.
pub fn parse_mcp_probe(bytes: &[u8]) -> Result<Vec<McpProbeRow>, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| "extParseError".to_owned())?;
    let list = doc.as_array().ok_or_else(|| "extParseError".to_owned())?;
    let mut rows = Vec::new();
    for item in list {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| valid_mcp_name(n))
            .ok_or_else(|| "extParseError".to_owned())?;
        let state = item
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| PROBE_STATES.contains(s))
            .unwrap_or("error");
        let why = item
            .get("why")
            .and_then(Value::as_str)
            .filter(|w| PROBE_REASONS.contains(w))
            .map(str::to_owned);
        let detail = if state == "ok" {
            None
        } else {
            item.get("detail")
                .and_then(Value::as_str)
                .filter(|d| PROBE_DETAILS.contains(d))
                .map(str::to_owned)
        };
        let protocol = sanitize_version(item.get("protocol").and_then(Value::as_str));
        let list_ms = item.get("list_ms").and_then(Value::as_u64).unwrap_or(0);
        let tools = item.get("tools").and_then(Value::as_u64).unwrap_or(0);
        let mut clients = BTreeMap::new();
        if let Some(map) = item.get("clients").and_then(Value::as_object) {
            for (k, v) in map {
                if is_known_client(k)
                    && let Some(count) = v.as_u64()
                {
                    clients.insert(k.clone(), count);
                }
            }
        }
        let drift = item.get("drift").and_then(Value::as_bool);
        rows.push(McpProbeRow {
            name: name.to_owned(),
            state: state.to_owned(),
            why,
            detail,
            protocol,
            list_ms,
            tools,
            clients,
            drift,
        });
    }
    Ok(rows)
}

/// Strictly parses and redacts `magpie-rust plugin routes --json`.
pub fn parse_plugin_routes(bytes: &[u8]) -> Result<Vec<PluginRouteRow>, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|_| "extParseError".to_owned())?;
    let list = doc
        .get("routes")
        .and_then(Value::as_array)
        .ok_or_else(|| "extParseError".to_owned())?;
    let mut rows = Vec::new();
    for item in list {
        let Some(model) = sanitize_plugin_model(item.get("model").and_then(Value::as_str)) else {
            continue;
        };
        let Some(gateway) = sanitize_loopback_gateway(item.get("gateway").and_then(Value::as_str))
        else {
            continue;
        };
        let key_required = item
            .get("key_required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        rows.push(PluginRouteRow {
            model,
            gateway,
            key_required,
        });
    }
    Ok(rows)
}

fn detect_probe_support(binary: &Path, config: &Path) -> bool {
    let Ok(output) = run_cli(binary, config, &["mcp", "doctor", "--help"]) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains("--probe")
}

fn detect_mcp_client_support(binary: &Path, config: &Path) -> bool {
    let Ok(output) = run_cli(binary, config, &["mcp-client", "--help"]) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains("preview") && text.contains("connect")
}

fn detect_mcp_add_plugin_support(binary: &Path, config: &Path) -> bool {
    let Ok(output) = run_cli(binary, config, &["mcp", "add", "--help"]) else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.contains("--plugin")
}

/// Reads an offline snapshot of MCP backends, local plugin host trust state,
/// and saved original-plugin bridge routes. Never launches backends or plugins.
pub fn snapshot(binary: &Path, config: &Path) -> Result<ExtensionsSnapshot, String> {
    let mcp_client_supported = detect_mcp_client_support(binary, config);
    let list_out = run_cli(binary, config, &["mcp", "list"])?;
    let mcp = if is_cli_unsupported(&list_out) {
        McpSnapshot {
            supported: false,
            probe_supported: false,
            mcp_client_supported,
            mcp_add_plugin_supported: false,
            offline_ok: None,
            error: None,
            servers: Vec::new(),
        }
    } else if !list_out.status.success() {
        McpSnapshot {
            supported: true,
            probe_supported: detect_probe_support(binary, config),
            mcp_client_supported,
            mcp_add_plugin_supported: detect_mcp_add_plugin_support(binary, config),
            offline_ok: Some(false),
            error: Some(map_cli_error(&list_out.stderr)),
            servers: Vec::new(),
        }
    } else {
        let servers = parse_mcp_list(&String::from_utf8_lossy(&list_out.stdout))?;
        let doc_out = run_cli(binary, config, &["mcp", "doctor"])?;
        let (offline_ok, error) = if doc_out.status.success() {
            (Some(true), None)
        } else if is_cli_unsupported(&doc_out) {
            (None, None)
        } else {
            (Some(false), Some(map_cli_error(&doc_out.stderr)))
        };
        McpSnapshot {
            supported: true,
            probe_supported: detect_probe_support(binary, config),
            mcp_client_supported,
            mcp_add_plugin_supported: detect_mcp_add_plugin_support(binary, config),
            offline_ok,
            error,
            servers,
        }
    };

    let host_out = run_cli(binary, config, &["plugin", "host", "list", "--json"])?;
    let plugin_host = if is_cli_unsupported(&host_out) {
        PluginHostSnapshot {
            supported: false,
            error: None,
            plugins: Vec::new(),
        }
    } else if !host_out.status.success() {
        PluginHostSnapshot {
            supported: true,
            error: Some(map_cli_error(&host_out.stderr)),
            plugins: Vec::new(),
        }
    } else {
        match parse_plugin_host_list(&host_out.stdout) {
            Ok(plugins) => PluginHostSnapshot {
                supported: true,
                error: None,
                plugins,
            },
            Err(err) => PluginHostSnapshot {
                supported: true,
                error: Some(err),
                plugins: Vec::new(),
            },
        }
    };

    let routes_out = run_cli(binary, config, &["plugin", "routes", "--json"])?;
    let plugin_routes = if is_cli_unsupported(&routes_out) {
        PluginRoutesSnapshot {
            supported: false,
            error: None,
            routes: Vec::new(),
        }
    } else if !routes_out.status.success() {
        PluginRoutesSnapshot {
            supported: true,
            error: Some(map_cli_error(&routes_out.stderr)),
            routes: Vec::new(),
        }
    } else {
        match parse_plugin_routes(&routes_out.stdout) {
            Ok(routes) => PluginRoutesSnapshot {
                supported: true,
                error: None,
                routes,
            },
            Err(err) => PluginRoutesSnapshot {
                supported: true,
                error: Some(err),
                routes: Vec::new(),
            },
        }
    };

    Ok(ExtensionsSnapshot {
        clients: CLIENTS.iter().map(|c| (*c).to_owned()).collect(),
        mcp,
        plugin_host,
        plugin_routes,
    })
}

/// Runs explicit discovery-only diagnostics (`mcp doctor --probe [NAME] --json`).
/// Never calls tools; degrades gracefully when the CLI lacks `--probe`.
pub fn mcp_probe(
    binary: &Path,
    config: &Path,
    name: Option<&str>,
) -> Result<McpProbeResult, String> {
    let output = match name {
        Some(target) => {
            if !valid_mcp_name(target) {
                return Err("extInvalidName".into());
            }
            let flag = format!("--probe={target}");
            run_cli(binary, config, &["mcp", "doctor", &flag, "--json"])?
        }
        None => run_cli(binary, config, &["mcp", "doctor", "--probe", "--json"])?,
    };
    if is_cli_unsupported(&output) {
        return Ok(McpProbeResult {
            supported: false,
            results: Vec::new(),
        });
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    let results = parse_mcp_probe(&output.stdout)?;
    Ok(McpProbeResult {
        supported: true,
        results,
    })
}

/// Enables or disables a registered MCP server after explicit UI confirmation.
pub fn set_mcp_enabled(
    binary: &Path,
    config: &Path,
    name: &str,
    enabled: bool,
) -> Result<Value, String> {
    if !valid_mcp_name(name) {
        return Err("extInvalidName".into());
    }
    let verb = if enabled { "enable" } else { "disable" };
    let output = run_cli(binary, config, &["mcp", verb, "--", name])?;
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    Ok(json!({ "ok": true, "name": name, "enabled": enabled }))
}

/// Enables or disables a registered local plugin after explicit UI confirmation.
/// Never invokes `plugin host trust`; changed plugins remain blocked until reviewed in CLI.
pub fn set_plugin_enabled(
    binary: &Path,
    config: &Path,
    name: &str,
    enabled: bool,
) -> Result<Value, String> {
    if !valid_plugin_name(name) {
        return Err("extInvalidName".into());
    }
    let verb = if enabled { "enable" } else { "disable" };
    let flag = format!("--name={name}");
    let output = run_cli(binary, config, &["plugin", "host", verb, &flag, "--json"])?;
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    Ok(json!({ "ok": true, "name": name, "enabled": enabled }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginSource {
    GitHub {
        owner: String,
        repo: String,
        git_ref: Option<String>,
    },
    LocalArchive(PathBuf),
    LocalDir(PathBuf),
    PackageSpec(String),
}

impl PluginSource {
    fn remote_spec(&self) -> Result<String, String> {
        match self {
            Self::GitHub {
                owner,
                repo,
                git_ref,
            } => {
                let mut url = format!("https://github.com/{owner}/{repo}");
                if let Some(reference) = git_ref {
                    url.push_str("/tree/");
                    url.push_str(reference);
                }
                Ok(url)
            }
            Self::PackageSpec(spec) => Ok(spec.clone()),
            _ => Err("extInvalidSource".into()),
        }
    }
}

fn valid_github_ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !matches!(s, "." | "..")
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn valid_github_ref(s: &str) -> bool {
    if s.is_empty() || s.len() > 128 || s.contains("..") || s.starts_with('/') || s.ends_with('/') {
        return false;
    }
    let segs: Vec<&str> = s.split('/').collect();
    if segs.len() > 3 {
        return false;
    }
    segs.iter().all(|seg| {
        !seg.is_empty()
            && !matches!(*seg, "." | "..")
            && seg.as_bytes()[0].is_ascii_alphanumeric()
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    })
}

fn valid_npm_spec(raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > 214
        || raw.contains("..")
        || raw.contains('\\')
        || raw.contains(':')
    {
        return false;
    }
    let (pkg, ver) = raw
        .rsplit_once('@')
        .filter(|(n, _)| !n.is_empty())
        .unwrap_or((raw, "latest"));
    let comp = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.as_bytes()[0].is_ascii_alphanumeric()
            && s.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
            })
    };
    let pkg_ok = match pkg.strip_prefix('@') {
        Some(rest) => rest
            .split_once('/')
            .is_some_and(|(a, b)| comp(a) && comp(b)),
        None => comp(pkg),
    };
    if !pkg_ok {
        return false;
    }
    if ver == "latest" {
        return true;
    }
    let core = ver.split(['-', '+']).next().unwrap_or("");
    ver.len() <= 96
        && core.split('.').count() == 3
        && core
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && ver
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
}

/// Strictly validates and classifies a user-supplied plugin install source.
/// Rejects `file://`, `javascript:`, `data:`, non-GitHub URLs, `..` traversal,
/// control characters, leading `-`, and malformed package specs.
pub fn parse_plugin_source(raw: &str) -> Result<PluginSource, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 512
        || trimmed.starts_with('-')
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("extInvalidSource".into());
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad_scheme in [
        "file:",
        "javascript:",
        "data:",
        "vbscript:",
        "http:",
        "ftp:",
        "ssh:",
        "git:",
    ] {
        if lower.starts_with(bad_scheme) {
            return Err("extInvalidSource".into());
        }
    }
    if trimmed.contains("..") {
        return Err("extInvalidSource".into());
    }
    if let Some(rest) = trimmed.strip_prefix("github:") {
        let (repo, suffix) = rest
            .split_once('#')
            .map_or((rest, String::new()), |(repo, r)| {
                (repo, format!("/tree/{r}"))
            });
        if repo.matches('/').count() != 1 || rest.ends_with('/') {
            return Err("extInvalidSource".into());
        }
        return parse_plugin_source(&format!("https://github.com/{repo}{suffix}"));
    }
    if lower.starts_with("https://") {
        let rest = trimmed
            .strip_prefix("https://github.com/")
            .ok_or_else(|| "extInvalidSource".to_owned())?;
        if rest.contains(['?', '#', '@', '\\', '%']) {
            return Err("extInvalidSource".into());
        }
        let cleaned = rest.strip_suffix('/').unwrap_or(rest);
        let (owner, tail) = cleaned.split_once('/').ok_or("extInvalidSource")?;
        let (repo, git_ref) = tail
            .split_once("/tree/")
            .map_or((tail, None), |(repo, r)| (repo, Some(r)));
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        if valid_github_ident(owner)
            && valid_github_ident(repo)
            && !repo.ends_with(".git")
            && git_ref.is_none_or(valid_github_ref)
        {
            return Ok(PluginSource::GitHub {
                owner: owner.to_owned(),
                repo: repo.to_owned(),
                git_ref: git_ref.map(str::to_owned),
            });
        }
        return Err("extInvalidSource".into());
    }
    if trimmed.contains("://") {
        return Err("extInvalidSource".into());
    }
    let is_windows_abs = trimmed.len() >= 3
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
        && matches!(trimmed.as_bytes()[2], b'/' | b'\\');
    if trimmed.starts_with('/') || trimmed.starts_with("./") || is_windows_abs {
        let path = PathBuf::from(trimmed);
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("extInvalidSource".into());
        }
        if lower.ends_with(".zip") || lower.ends_with(".tgz") || lower.ends_with(".tar.gz") {
            return Ok(PluginSource::LocalArchive(path));
        }
        return Ok(PluginSource::LocalDir(path));
    }
    if valid_npm_spec(trimmed.strip_prefix("npm:").unwrap_or(trimmed)) {
        return Ok(PluginSource::PackageSpec(trimmed.to_owned()));
    }
    Err("extInvalidSource".into())
}

fn safe_rel_path(raw: &Path) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for comp in raw.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(part) => {
                let s = part.to_str().ok_or_else(|| "extUnsafeArchive".to_owned())?;
                if s.is_empty()
                    || s.eq_ignore_ascii_case("bunfig.toml")
                    || s.bytes().any(|b| b < 0x20 || b == 0x7f)
                {
                    return Err("extUnsafeArchive".into());
                }
                clean.push(part);
            }
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err("extUnsafeArchive".into());
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("extUnsafeArchive".into());
    }
    Ok(clean)
}

fn resolve_package_root(dest: &Path) -> PathBuf {
    if dest.join("package.json").is_file() {
        return dest.to_path_buf();
    }
    let Ok(entries) = fs::read_dir(dest) else {
        return dest.to_path_buf();
    };
    let mut dirs = Vec::new();
    let mut files = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            dirs.push(path);
        } else {
            files += 1;
        }
    }
    if dirs.len() == 1 && files == 0 {
        dirs.remove(0)
    } else {
        dest.to_path_buf()
    }
}

/// Safely unpacks a ZIP archive into `dest`, strictly rejecting absolute paths,
/// `..` traversal, symlinks, `bunfig.toml`, and oversized/excessive entries.
pub fn unpack_zip_safe(bytes: &[u8], dest: &Path) -> Result<PathBuf, String> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "extUnsafeArchive".to_owned())?;
    if archive.len() > MAX_UNPACK_ENTRIES {
        return Err("extUnsafeArchive".into());
    }
    let mut total_written: u64 = 0;
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|_| "extUnsafeArchive".to_owned())?;
        if let Some(mode) = entry.unix_mode()
            && (mode & 0o170000) == 0o120000
        {
            return Err("extUnsafeArchive".into());
        }
        let enclosed = entry
            .enclosed_name()
            .ok_or_else(|| "extUnsafeArchive".to_owned())?;
        let rel = safe_rel_path(&enclosed)?;
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|_| "extUnsafeArchive".to_owned())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|_| "extUnsafeArchive".to_owned())?;
        }
        if out_path.symlink_metadata().is_ok() {
            return Err("extUnsafeArchive".into());
        }
        let remaining = MAX_UNPACK_BYTES.saturating_sub(total_written);
        let mut buf = Vec::new();
        entry
            .take(remaining + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "extUnsafeArchive".to_owned())?;
        if buf.len() as u64 > remaining {
            return Err("extUnsafeArchive".into());
        }
        total_written += buf.len() as u64;
        fs::write(&out_path, &buf).map_err(|_| "extUnsafeArchive".to_owned())?;
    }
    Ok(resolve_package_root(dest))
}

/// Safely unpacks a `.tgz` / `.tar.gz` archive into `dest`, strictly rejecting
/// absolute paths, `..` traversal, symlinks/hardlinks, devices, and oversized entries.
pub fn unpack_targz_safe(bytes: &[u8], dest: &Path) -> Result<PathBuf, String> {
    let gz = flate2::read::GzDecoder::new(Cursor::new(bytes));
    let mut archive = tar::Archive::new(gz);
    let entries = archive
        .entries()
        .map_err(|_| "extUnsafeArchive".to_owned())?;
    let mut count = 0usize;
    let mut total_written: u64 = 0;
    for entry_res in entries {
        count += 1;
        if count > MAX_UNPACK_ENTRIES {
            return Err("extUnsafeArchive".into());
        }
        let entry = entry_res.map_err(|_| "extUnsafeArchive".to_owned())?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() || kind.is_pax_local_extensions() {
            continue;
        }
        if !kind.is_file() && !kind.is_dir() {
            return Err("extUnsafeArchive".into());
        }
        let raw_path = entry.path().map_err(|_| "extUnsafeArchive".to_owned())?;
        let rel = safe_rel_path(&raw_path)?;
        let out_path = dest.join(&rel);
        if kind.is_dir() {
            fs::create_dir_all(&out_path).map_err(|_| "extUnsafeArchive".to_owned())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|_| "extUnsafeArchive".to_owned())?;
        }
        if out_path.symlink_metadata().is_ok() {
            return Err("extUnsafeArchive".into());
        }
        let remaining = MAX_UNPACK_BYTES.saturating_sub(total_written);
        let mut buf = Vec::new();
        entry
            .take(remaining + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "extUnsafeArchive".to_owned())?;
        if buf.len() as u64 > remaining {
            return Err("extUnsafeArchive".into());
        }
        total_written += buf.len() as u64;
        fs::write(&out_path, &buf).map_err(|_| "extUnsafeArchive".to_owned())?;
    }
    Ok(resolve_package_root(dest))
}

fn read_bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "extInvalidSource".to_owned())?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err("extInvalidSource".into());
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .map_err(|_| "extInvalidSource".to_owned())?
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|_| "extInvalidSource".to_owned())?;
    if data.len() > limit {
        return Err("extInvalidSource".into());
    }
    Ok(data)
}

fn unpack_source_into_dir(source: &PluginSource, dest: &Path) -> Result<PathBuf, String> {
    match source {
        PluginSource::LocalArchive(path) => {
            let bytes = read_bounded_file(path, MAX_ARCHIVE_BYTES)?;
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if lower.ends_with(".zip") {
                unpack_zip_safe(&bytes, dest)
            } else {
                unpack_targz_safe(&bytes, dest)
            }
        }
        _ => Err("extInvalidSource".into()),
    }
}

fn suggest_plugin_name(package: Option<&str>, source: &PluginSource) -> String {
    let raw = package
        .map(|p| p.rsplit('/').next().unwrap_or(p))
        .or(match source {
            PluginSource::GitHub { repo, .. } => Some(repo.as_str()),
            PluginSource::LocalDir(p) | PluginSource::LocalArchive(p) => {
                p.file_stem().and_then(|s| s.to_str())
            }
            PluginSource::PackageSpec(s) => s.rsplit('/').next(),
        })
        .unwrap_or("plugin");
    let mut cleaned = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            cleaned.push(ch.to_ascii_lowercase());
        } else if !cleaned.is_empty() && !cleaned.ends_with('-') {
            cleaned.push('-');
        }
        if cleaned.len() >= 24 {
            break;
        }
    }
    let trimmed = cleaned.trim_matches('-').to_owned();
    if valid_plugin_name(&trimmed) {
        trimmed
    } else {
        "plugin".to_owned()
    }
}

fn sanitize_limitations(val: Option<&Value>) -> Vec<String> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .take(12)
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= 240 && !s.bytes().any(|b| b < 0x20 || b == 0x7f))
        .map(str::to_owned)
        .collect()
}

/// Runs static pre-check (`magpie-rust plugin check --json`) on a validated plugin source.
/// Remote acquisition and static review use the CLI. Only local archives need staging here.
pub fn plugin_check(binary: &Path, config: &Path, source_raw: &str) -> Result<Value, String> {
    let parsed = parse_plugin_source(source_raw)?;
    let _tmp_guard: Option<tempfile::TempDir>;
    let target_arg: String;
    let source_kind = match &parsed {
        PluginSource::GitHub { .. } => {
            target_arg = parsed.remote_spec()?;
            _tmp_guard = None;
            "github"
        }
        PluginSource::LocalArchive(_) => {
            let tmp = tempfile::Builder::new()
                .prefix("magpie-plugin-check-")
                .tempdir()
                .map_err(|_| "extActionFailed".to_owned())?;
            let root = unpack_source_into_dir(&parsed, tmp.path())?;
            target_arg = root.to_string_lossy().into_owned();
            _tmp_guard = Some(tmp);
            "archive"
        }
        PluginSource::LocalDir(path) => {
            if !path.is_dir() {
                return Err("extInvalidSource".into());
            }
            target_arg = path.to_string_lossy().into_owned();
            _tmp_guard = None;
            "local"
        }
        PluginSource::PackageSpec(spec) => {
            target_arg = spec.clone();
            _tmp_guard = None;
            "package"
        }
    };
    let remote = matches!(
        parsed,
        PluginSource::GitHub { .. } | PluginSource::PackageSpec(_)
    );
    let output = if remote {
        run_cli(
            binary,
            config,
            &["plugin", "add", "--dry-run", "--json", "--", &target_arg],
        )?
    } else {
        run_cli(
            binary,
            config,
            &["plugin", "check", "--json", "--", &target_arg],
        )?
    };
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    let doc: Value =
        serde_json::from_slice(&output.stdout).map_err(|_| "extParseError".to_owned())?;
    let (item, status) = if remote {
        (&doc["source"], &doc["compatibility"]["status"])
    } else {
        let item = &doc["items"][0];
        (item, &item["status"])
    };
    let status = status.as_str().ok_or("extParseError")?;
    if matches!(
        status,
        "error" | "review_only" | "unsupported_page" | "platform_mismatch"
    ) {
        return Err("extCheckFailed".into());
    }
    let sha256 = item
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| "extParseError".to_owned())?
        .to_ascii_lowercase();
    let package = sanitize_package_name(item.get("package").and_then(Value::as_str));
    let version = sanitize_version(item.get("version").and_then(Value::as_str));
    let entry = sanitize_entry_basename(
        item.get("manifest")
            .and_then(|m| m.get("executable"))
            .and_then(|e| e.get("entry"))
            .and_then(Value::as_str)
            .or_else(|| item.get("entry").and_then(Value::as_str)),
    );
    let limitations = sanitize_limitations(item.get("limitations"));
    let suggested_name = suggest_plugin_name(package.as_deref(), &parsed);
    Ok(json!({
        "ok": true,
        "executed": false,
        "source_kind": source_kind,
        "package": package,
        "version": version,
        "entry": entry,
        "sha256": sha256,
        "digest_prefix": &sha256[..12],
        "status": status,
        "limitations": limitations,
        "suggested_name": suggested_name,
    }))
}

fn valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|_| "extActionFailed".to_owned())?;
    for entry in fs::read_dir(src).map_err(|_| "extActionFailed".to_owned())? {
        let entry = entry.map_err(|_| "extActionFailed".to_owned())?;
        let src_path = entry.path();
        let meta = src_path
            .symlink_metadata()
            .map_err(|_| "extActionFailed".to_owned())?;
        let dst_path = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path).map_err(|_| "extActionFailed".to_owned())?;
        } else {
            return Err("extUnsafeArchive".into());
        }
    }
    Ok(())
}

/// Trusts a reviewed plugin by exact SHA-256 and registers it in **disabled** state.
/// Never enables or starts any plugin worker process.
pub fn plugin_trust(
    binary: &Path,
    config: &Path,
    name: &str,
    sha256: &str,
    path_raw: Option<&str>,
) -> Result<Value, String> {
    if !valid_plugin_name(name) {
        return Err("extInvalidName".into());
    }
    let digest = sha256.trim().to_ascii_lowercase();
    if !valid_sha256(&digest) {
        return Err("extInvalidDigest".into());
    }
    let name_flag = format!("--name={name}");
    let sha_flag = format!("--sha256={digest}");
    let output = match path_raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => run_cli(
            binary,
            config,
            &["plugin", "host", "trust", "--json", &name_flag, &sha_flag],
        )?,
        Some(raw) => match parse_plugin_source(raw)? {
            PluginSource::LocalDir(dir) => {
                if !dir.is_dir() {
                    return Err("extInvalidSource".into());
                }
                let dir_str = dir.to_string_lossy().into_owned();
                run_cli(
                    binary,
                    config,
                    &[
                        "plugin", "host", "trust", "--json", &name_flag, &sha_flag, "--", &dir_str,
                    ],
                )?
            }
            remote @ (PluginSource::PackageSpec(_) | PluginSource::GitHub { .. }) => {
                let add_out = run_cli(
                    binary,
                    config,
                    &["plugin", "add", "--json", "--", &remote.remote_spec()?],
                )?;
                if !add_out.status.success() {
                    return Err(map_cli_error(&add_out.stderr));
                }
                let installed: Value =
                    serde_json::from_slice(&add_out.stdout).map_err(|_| "extParseError")?;
                if installed["source"]["sha256"] != digest {
                    return Err("extInvalidDigest".into());
                }
                run_cli(
                    binary,
                    config,
                    &["plugin", "host", "trust", "--json", &name_flag, &sha_flag],
                )?
            }
            src @ PluginSource::LocalArchive(_) => {
                let tmp = tempfile::Builder::new()
                    .prefix("magpie-plugin-trust-")
                    .tempdir()
                    .map_err(|_| "extActionFailed".to_owned())?;
                let root = unpack_source_into_dir(&src, tmp.path())?;
                let root_str = root.to_string_lossy().into_owned();
                let inspect_out = run_cli(
                    binary,
                    config,
                    &["plugin", "host", "inspect", "--json", "--", &root_str],
                )?;
                if !inspect_out.status.success() {
                    return Err(map_cli_error(&inspect_out.stderr));
                }
                let report: Value = serde_json::from_slice(&inspect_out.stdout)
                    .map_err(|_| "extParseError".to_owned())?;
                if report.get("sha256").and_then(Value::as_str) != Some(digest.as_str()) {
                    return Err("extInvalidDigest".into());
                }
                let cfg_dir = config.parent().ok_or_else(|| "extConfigError".to_owned())?;
                let pkg_dir = cfg_dir.join("plugin-packages");
                fs::create_dir_all(&pkg_dir).map_err(|_| "extActionFailed".to_owned())?;
                let dest = pkg_dir.join(&digest);
                if !dest.exists() {
                    copy_dir_recursive(&root, &dest)?;
                }
                run_cli(
                    binary,
                    config,
                    &["plugin", "host", "trust", "--json", &name_flag, &sha_flag],
                )?
            }
        },
    };
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    Ok(json!({
        "ok": true,
        "name": name,
        "action": "trusted_disabled",
        "status": "disabled",
    }))
}

fn valid_option_value(value: &Value) -> bool {
    match value {
        Value::String(s) => !s.chars().any(char::is_control),
        Value::Array(items) => items.iter().all(valid_option_value),
        Value::Object(map) => map.iter().all(|(key, v)| {
            !key.starts_with('-') && !key.chars().any(char::is_control) && valid_option_value(v)
        }),
        _ => true,
    }
}

fn valid_provider_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !s.starts_with('-')
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

fn private_input(bytes: &[u8]) -> Result<tempfile::NamedTempFile, String> {
    if bytes.len() > MAX_CONFIG_OPTIONS_BYTES {
        return Err("extInvalidRequest".into());
    }
    let mut file = tempfile::Builder::new()
        .prefix("magpie-plugin-")
        .tempfile()
        .map_err(|_| "extActionFailed")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|_| "extActionFailed")?;
    }
    file.write_all(bytes).map_err(|_| "extActionFailed")?;
    Ok(file)
}

fn auth_methods(binary: &Path, config: &Path, name: &str) -> Result<Value, String> {
    if !valid_plugin_name(name) {
        return Err("extInvalidName".into());
    }
    let output = run_cli(
        binary,
        config,
        &[
            "plugin",
            "host",
            "auth-methods",
            "--json",
            &format!("--name={name}"),
        ],
    )?;
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    let doc: Value = serde_json::from_slice(&output.stdout).map_err(|_| "extParseError")?;
    let providers = doc["providers"].as_array().ok_or("extParseError")?;
    if !providers
        .iter()
        .all(|p| p["provider"].as_str().is_some_and(valid_provider_id) && p["methods"].is_array())
    {
        return Err("extParseError".into());
    }
    Ok(json!({"providers":providers}))
}

fn authorization_url(raw: &str) -> Result<tauri::Url, String> {
    let url = tauri::Url::parse(raw).map_err(|_| "extInvalidRequest")?;
    if raw.chars().any(|c| c.is_control() || c.is_whitespace())
        || raw.contains(['\\', '"'])
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none()
        || !(raw.starts_with("https://")
            || (raw.starts_with("http://")
                && matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))))
    {
        return Err("extInvalidRequest".into());
    }
    Ok(url)
}

// The CLI emits private events on its pipe only. Never forward raw stdout, stderr,
// or an unvalidated plugin link. Read and remove the input before opening a browser.
fn plugin_login(
    binary: &Path,
    config: &Path,
    request: &Value,
    authorize: impl FnOnce(Option<tauri::Url>, bool) -> Result<Option<String>, String>,
) -> Result<Value, String> {
    use std::io::{BufRead, BufReader};
    let name = request["name"]
        .as_str()
        .filter(|s| valid_plugin_name(s))
        .ok_or("extInvalidName")?;
    let prov = request["provider"]
        .as_str()
        .filter(|s| valid_provider_id(s))
        .ok_or("extInvalidRequest")?;
    let method = request["method"]
        .as_u64()
        .filter(|i| *i < 32)
        .ok_or("extInvalidRequest")?;
    let (flag, file) = if let Some(text) = request["import"].as_str() {
        ("--import-file", private_input(text.as_bytes())?)
    } else {
        let inputs = request["inputs"].as_object().ok_or("extInvalidRequest")?;
        if inputs.values().any(|v| !v.is_string()) {
            return Err("extInvalidRequest".into());
        }
        (
            "--input-file",
            private_input(json!(inputs).to_string().as_bytes())?,
        )
    };
    let mut child = crate::gateway::command(binary)
        .env_remove("MAGPIE_RUST_HOME")
        .env("MAGPIE_RUST_CONFIG", config)
        .args([
            "plugin",
            "host",
            "login",
            "--json",
            "--auth-events",
            &format!("--name={name}"),
            &format!("--provider={prov}"),
            &format!("--method={method}"),
            flag,
        ])
        .arg(file.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "extCliUnavailable")?;
    let result = (|| {
        let stdout = child.stdout.take().ok_or("extActionFailed")?;
        let mut lines = BufReader::new(stdout.take(32768)).lines();
        let mut next = || -> Result<Value, String> {
            let line = lines.next().and_then(Result::ok).ok_or("extActionFailed")?;
            serde_json::from_str(&line).map_err(|_| "extParseError".into())
        };
        if next()?["inputs_read"] != true {
            return Err("extActionFailed".into());
        }
        file.close().map_err(|_| "extActionFailed")?;
        let mut doc = next()?;
        if let Some(raw) = doc["authorization"].as_str() {
            let url = if raw.is_empty() {
                None
            } else {
                Some(authorization_url(raw)?)
            };
            let needs_code = doc["method"] == "code";
            let answer = authorize(url, needs_code)?;
            if needs_code {
                let code = answer
                    .filter(|v| !v.is_empty() && v.len() < 8192 && !v.chars().any(char::is_control))
                    .ok_or("extInvalidRequest")?;
                writeln!(child.stdin.take().ok_or("extActionFailed")?, "{code}")
                    .map_err(|_| "extActionFailed")?;
            }
            doc = next()?;
        }
        if doc["logged_in"] != true {
            return Err("extActionFailed".into());
        }
        Ok(json!({"ok":true,"name":name,"logged_in":true,"expires":doc["expires"].as_u64()}))
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| "extActionFailed")?;
    if !status.success() && result.is_ok() {
        return Err("extActionFailed".into());
    }
    result
}

/// Reads local plugin sign-in presence and expiry (`magpie-rust plugin host status`).
pub fn plugin_status(
    binary: &Path,
    config: &Path,
    name: &str,
    provider: Option<&str>,
) -> Result<Value, String> {
    if !valid_plugin_name(name) {
        return Err("extInvalidName".into());
    }
    let prov = provider.unwrap_or(name).trim();
    if !valid_provider_id(prov) {
        return Err("extInvalidRequest".into());
    }
    let name_flag = format!("--name={name}");
    let prov_flag = format!("--provider={prov}");
    let output = run_cli(
        binary,
        config,
        &["plugin", "host", "status", "--json", &name_flag, &prov_flag],
    )?;
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    let doc: Value =
        serde_json::from_slice(&output.stdout).map_err(|_| "extParseError".to_owned())?;
    Ok(json!({
        "ok": true,
        "name": name,
        "logged_in": doc.get("logged_in").and_then(Value::as_bool).unwrap_or(false),
        "expires": doc.get("expires").and_then(Value::as_u64),
    }))
}

/// Provider options are non-secret CLI settings. MCP options retain private file transport.
pub fn plugin_configure(
    binary: &Path,
    config: &Path,
    name: &str,
    options: &Value,
    provider: Option<&str>,
    unset: &[Value],
) -> Result<Value, String> {
    if !valid_plugin_name(name) {
        return Err("extInvalidName".into());
    }
    let Some(map) = options.as_object() else {
        return Err("extInvalidRequest".into());
    };
    if !valid_option_value(options) {
        return Err("extInvalidRequest".into());
    }
    let name_flag = format!("--name={name}");
    let output = if let Some(provider) = provider {
        if !valid_provider_id(provider) || (map.is_empty() && unset.is_empty()) {
            return Err("extInvalidRequest".into());
        }
        let mut flags = vec![
            "plugin".to_owned(),
            "host".into(),
            "configure".into(),
            "--json".into(),
            name_flag,
        ];
        let valid_key = |key: &str| {
            !key.is_empty()
                && !key.starts_with('-')
                && !key.contains(['.', '='])
                && !key.chars().any(|c| c.is_whitespace() || c.is_control())
        };
        for (key, value) in map {
            if !valid_key(key) {
                return Err("extInvalidRequest".into());
            }
            flags.push(format!("--provider-option={provider}.{key}={value}"));
        }
        for key in unset {
            let key = key
                .as_str()
                .filter(|k| valid_key(k))
                .ok_or("extInvalidRequest")?;
            flags.push(format!("--unset-provider-option={provider}.{key}"));
        }
        if flags.iter().map(String::len).sum::<usize>() > MAX_CONFIG_OPTIONS_BYTES {
            return Err("extInvalidRequest".into());
        }
        run_cli(
            binary,
            config,
            &flags.iter().map(String::as_str).collect::<Vec<_>>(),
        )?
    } else if map.is_empty() {
        run_cli(
            binary,
            config,
            &[
                "plugin",
                "host",
                "configure",
                "--json",
                &name_flag,
                "--clear",
            ],
        )?
    } else {
        let tmp = private_input(options.to_string().as_bytes())?;
        let file_flag = format!("--file={}", tmp.path().to_str().ok_or("extActionFailed")?);
        run_cli(
            binary,
            config,
            &[
                "plugin",
                "host",
                "configure",
                "--json",
                &name_flag,
                &file_flag,
            ],
        )?
    };
    if is_cli_unsupported(&output) {
        return Err("extUnsupported".into());
    }
    if !output.status.success() {
        return Err(map_cli_error(&output.stderr));
    }
    let doc: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|_| json!({}));
    Ok(json!({
        "ok": true,
        "name": name,
        "configured": doc.get("configured").and_then(Value::as_bool).unwrap_or(!map.is_empty()),
        "restart_required": doc.get("restart_required").and_then(Value::as_bool).unwrap_or(false),
    }))
}

/// Single enumerated dispatcher for the `extensions` Tauri IPC command.
pub fn handle(binary: &Path, config: &Path, request: &Value) -> Result<Value, String> {
    handle_with_auth(
        binary,
        config,
        request,
        |_, _| Err("extActionFailed".into()),
    )
}

pub fn handle_with_auth(
    binary: &Path,
    config: &Path,
    request: &Value,
    authorize: impl FnOnce(Option<tauri::Url>, bool) -> Result<Option<String>, String>,
) -> Result<Value, String> {
    let action = request
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| "extInvalidRequest".to_owned())?;
    match action {
        "snapshot" => {
            serde_json::to_value(snapshot(binary, config)?).map_err(|_| "extParseError".into())
        }
        "mcp_enable" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            set_mcp_enabled(binary, config, name, true)
        }
        "mcp_disable" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            set_mcp_enabled(binary, config, name, false)
        }
        "mcp_probe_all" => serde_json::to_value(mcp_probe(binary, config, None)?)
            .map_err(|_| "extParseError".into()),
        "mcp_probe_server" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "extInvalidName".to_owned())?;
            serde_json::to_value(mcp_probe(binary, config, Some(name))?)
                .map_err(|_| "extParseError".into())
        }
        "mcp_probe" => {
            let name = match request.get("name") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.is_empty() => None,
                Some(Value::String(s)) => Some(s.as_str()),
                _ => return Err("extInvalidName".into()),
            };
            serde_json::to_value(mcp_probe(binary, config, name)?)
                .map_err(|_| "extParseError".into())
        }
        "plugin_enable" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            set_plugin_enabled(binary, config, name, true)
        }
        "plugin_disable" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            set_plugin_enabled(binary, config, name, false)
        }
        "plugin_check" => {
            let source = request
                .get("source")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidSource".to_owned())?;
            plugin_check(binary, config, source)
        }
        "plugin_trust" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            let sha256 = request
                .get("sha256")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidDigest".to_owned())?;
            let path = request.get("path").and_then(Value::as_str);
            plugin_trust(binary, config, name, sha256, path)
        }
        "plugin_auth_methods" => auth_methods(
            binary,
            config,
            request["name"].as_str().ok_or("extInvalidName")?,
        ),
        "plugin_login" => plugin_login(binary, config, request, authorize),
        "plugin_status" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            let provider = request.get("provider").and_then(Value::as_str);
            plugin_status(binary, config, name, provider)
        }
        "plugin_configure" => {
            let name = request
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "extInvalidName".to_owned())?;
            let options = request
                .get("options")
                .ok_or_else(|| "extInvalidRequest".to_owned())?;
            let provider = request
                .get("provider")
                .map(|p| p.as_str().ok_or("extInvalidRequest"))
                .transpose()?;
            let unset = request
                .get("unset")
                .map(|u| u.as_array().ok_or("extInvalidRequest"))
                .transpose()?;
            if provider.is_none() && unset.is_some() {
                return Err("extInvalidRequest".into());
            }
            plugin_configure(
                binary,
                config,
                name,
                options,
                provider,
                unset.map_or(&[], Vec::as_slice),
            )
        }
        _ => Err("extInvalidRequest".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_rejects_flag_or_shell_injection() {
        assert!(valid_mcp_name("local"));
        assert!(valid_mcp_name("docs-1_v2"));
        assert!(!valid_mcp_name(""));
        assert!(!valid_mcp_name("-flag"));
        assert!(!valid_mcp_name("--url=http://evil"));
        assert!(!valid_mcp_name("bad__name"));
        assert!(!valid_mcp_name("trailing_"));
        assert!(!valid_mcp_name("a;rm -rf /"));
        assert!(!valid_mcp_name("a\nb"));
        assert!(!valid_mcp_name(&"a".repeat(65)));

        assert!(valid_plugin_name("calc"));
        assert!(valid_plugin_name("tool_1-ok"));
        assert!(!valid_plugin_name(""));
        assert!(!valid_plugin_name("-x"));
        assert!(!valid_plugin_name("../escape"));
        assert!(!valid_plugin_name(&"p".repeat(25)));
    }

    #[test]
    fn parses_mcp_list_tsv_and_computes_client_visibility() {
        let rows = parse_mcp_list(
            "local\tstdio\tenabled\tcodex,claude\nremote\thttp\tdisabled\tall\nshared\thttp\tenabled\tall\n",
        )
        .unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "local");
        assert_eq!(rows[0].transport, "stdio");
        assert!(rows[0].enabled);
        assert!(!rows[0].all_clients);
        assert_eq!(rows[0].visible_clients, vec!["claude", "codex"]);

        assert_eq!(rows[1].name, "remote");
        assert!(!rows[1].enabled);
        assert!(rows[1].all_clients);
        assert!(rows[1].visible_clients.is_empty());

        assert_eq!(rows[2].visible_clients.len(), CLIENTS.len());

        // Rejects malformed lines, unknown transports, or unknown clients.
        assert!(parse_mcp_list("bad\tsse\tenabled\tall\n").is_err());
        assert!(parse_mcp_list("bad\tstdio\tenabled\tunknownclient\n").is_err());
        assert!(parse_mcp_list("--evil\tstdio\tenabled\tall\n").is_err());
    }

    #[test]
    fn redacts_plugin_host_paths_and_extra_fields() {
        let raw = json!({
            "plugins": [{
                "name": "calc",
                "status": "changed",
                "approval": {
                    "path": "/Users/secret-user/private/calc",
                    "entry": "src/index.ts",
                    "package": "calc-plugin",
                    "version": "1.2.3",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                },
                "secret": "sk-never-render"
            }, {
                "name": "pathpkg",
                "status": "enabled",
                "approval": {
                    "path": "/Users/secret-user/private/pathpkg",
                    "entry": "../../etc/passwd?bad",
                    "package": "/tmp/FAKE_PRIVATE_PATH",
                    "version": "../1.0.0",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                }
            }, {
                "name": "scoped",
                "status": "enabled",
                "approval": {
                    "path": "/Users/secret-user/private/scoped",
                    "entry": "dist/server.mjs",
                    "package": "@acme/safe-tool",
                    "version": "2.0.1-rc.1",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                }
            }]
        });
        let rows = parse_plugin_host_list(&raw.to_string().into_bytes()).unwrap();
        assert_eq!(rows.len(), 3);
        let serialized = serde_json::to_string(&rows).unwrap();
        assert!(!serialized.contains("secret-user"));
        assert!(!serialized.contains("sk-never-render"));
        assert!(!serialized.contains("FAKE_PRIVATE_PATH"));
        assert!(!serialized.contains("passwd"));
        assert_eq!(rows[0].entry.as_deref(), Some("index.ts"));
        assert_eq!(rows[0].digest_prefix.as_deref(), Some("0123456789ab"));
        assert_eq!(rows[0].status, "changed");
        assert_eq!(rows[1].package, None);
        assert_eq!(rows[1].version, None);
        assert_eq!(rows[1].entry, None);
        assert_eq!(rows[2].package.as_deref(), Some("@acme/safe-tool"));
        assert_eq!(rows[2].version.as_deref(), Some("2.0.1-rc.1"));
        assert_eq!(rows[2].entry.as_deref(), Some("server.mjs"));
    }

    #[test]
    fn host_recovery_uses_categories_without_command_or_path() {
        for category in ["plugin_host_missing", "plugin_host_mismatch"] {
            let raw = json!([{
                "name": "math", "state": "error", "why": "notfound",
                "detail": category, "hint": "/private/example", "tools": 0,
                "clients": {}, "list_ms": 3, "protocol": null
            }]);
            let rows = parse_mcp_probe(raw.to_string().as_bytes()).unwrap();
            assert_eq!(rows[0].detail.as_deref(), Some(category));
            assert!(
                !serde_json::to_string(&rows)
                    .unwrap()
                    .contains("/private/example")
            );
        }
    }

    #[test]
    fn redacts_mcp_probe_extra_payloads() {
        let raw = json!([{
            "name": "local",
            "state": "ok",
            "why": null,
            "detail": "plugin_disabled",
            "hint": "NEVER_FORWARD_HINT",
            "protocol": "2025-06-18",
            "list_ms": 37,
            "tools": 3,
            "clients": { "codex": 2, "evil_client": 99 },
            "drift": true,
            "argv": ["/usr/bin/secret", "--token=sk-123"],
            "description": "private body"
        }, {
            "name": "math",
            "state": "error",
            "why": "exited",
            "detail": "plugin_changed",
            "hint": "raw hint /Users/secret/calc sk-secret",
            "protocol": null,
            "list_ms": 14,
            "tools": 0,
            "clients": {}
        }, {
            "name": "bad_detail",
            "state": "error",
            "why": "exited",
            "detail": "/Users/secret/arbitrary error text",
            "hint": "another raw hint",
            "protocol": null,
            "list_ms": 9,
            "tools": 0,
            "clients": {}
        }]);
        let rows = parse_mcp_probe(&raw.to_string().into_bytes()).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].clients.len(), 1);
        assert_eq!(rows[0].clients["codex"], 2);
        assert_eq!(rows[0].drift, Some(true));
        assert_eq!(rows[0].detail, None);
        assert_eq!(rows[1].detail.as_deref(), Some("plugin_changed"));
        assert_eq!(rows[2].detail, None);
        let serialized = serde_json::to_string(&rows).unwrap();
        assert!(!serialized.contains("sk-123"));
        assert!(!serialized.contains("sk-secret"));
        assert!(!serialized.contains("private body"));
        assert!(!serialized.contains("evil_client"));
        assert!(!serialized.contains("NEVER_FORWARD_HINT"));
        assert!(!serialized.contains("raw hint"));
        assert!(!serialized.contains("/Users/secret"));
        assert!(!serialized.contains("\"hint\""));
    }

    #[test]
    fn dispatcher_rejects_unvalidated_actions_and_names_without_running_cli() {
        let missing = Path::new("/nonexistent/magpie-rust");
        let cfg = Path::new("/nonexistent/magpie-rust.env");
        assert_eq!(
            handle(missing, cfg, &json!({"action": "trust", "name": "calc"})).unwrap_err(),
            "extInvalidRequest"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "mcp_enable", "name": "--help"})
            )
            .unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_enable", "name": "../p"})
            )
            .unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "mcp_probe", "name": "bad__id"})
            )
            .unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(missing, cfg, &json!({"action": "mcp_probe_server"})).unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "mcp_probe_server", "name": ""})
            )
            .unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_check", "source": "https://github.com/evil/../x"})
            )
            .unwrap_err(),
            "extInvalidSource"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_check", "source": "file:///etc/passwd"})
            )
            .unwrap_err(),
            "extInvalidSource"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_check", "source": "javascript:alert(1)"})
            )
            .unwrap_err(),
            "extInvalidSource"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_trust", "name": "../p", "sha256": "a".repeat(64)})
            )
            .unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_trust", "name": "calc", "sha256": "not-a-sha"})
            )
            .unwrap_err(),
            "extInvalidDigest"
        );
        assert_eq!(
            handle(
                missing,
                cfg,
                &json!({"action": "plugin_configure", "name": "--help", "options": {}})
            )
            .unwrap_err(),
            "extInvalidName"
        );
    }

    #[test]
    fn parses_plugin_runtime_and_defaults_to_idle() {
        let raw = json!({
            "plugins": [{
                "name": "active-one",
                "status": "enabled",
                "runtime": { "state": "running", "rss_bytes": 25165824 },
                "auth_methods": ["oauth", {"label": "code"}],
                "configured": true,
                "approval": {
                    "entry": "index.js",
                    "package": "active-pkg",
                    "version": "1.0.0",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                }
            }, {
                "name": "idle-one",
                "status": "disabled",
                "approval": {
                    "entry": "index.js",
                    "package": "idle-pkg",
                    "version": "0.1.0",
                    "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                }
            }]
        });
        let rows = parse_plugin_host_list(raw.to_string().as_bytes()).unwrap();
        assert_eq!(rows[0].runtime.state, "running");
        assert_eq!(rows[0].runtime.rss_bytes, 25_165_824);
        assert_eq!(rows[0].auth_methods, vec!["oauth", "code"]);
        assert!(rows[0].configured);
        assert_eq!(rows[1].runtime.state, "idle");
        assert_eq!(rows[1].runtime.rss_bytes, 0);
        assert!(rows[1].auth_methods.is_empty());
        assert!(!rows[1].configured);
    }

    #[test]
    fn validates_plugin_sources_and_blocks_malicious_urls() {
        assert_eq!(
            parse_plugin_source("https://github.com/wnzai/demo-plugin").unwrap(),
            PluginSource::GitHub {
                owner: "wnzai".into(),
                repo: "demo-plugin".into(),
                git_ref: None,
            }
        );
        assert_eq!(
            parse_plugin_source("https://github.com/wnzai/demo-plugin/tree/v1.2.0").unwrap(),
            PluginSource::GitHub {
                owner: "wnzai".into(),
                repo: "demo-plugin".into(),
                git_ref: Some("v1.2.0".into()),
            }
        );
        assert_eq!(
            parse_plugin_source("@magpie-community/tools-calc@1.0.0").unwrap(),
            PluginSource::PackageSpec("@magpie-community/tools-calc@1.0.0".into())
        );
        assert_eq!(
            parse_plugin_source("./my-plugin").unwrap(),
            PluginSource::LocalDir(PathBuf::from("./my-plugin"))
        );
        assert_eq!(
            parse_plugin_source("/tmp/demo.zip").unwrap(),
            PluginSource::LocalArchive(PathBuf::from("/tmp/demo.zip"))
        );
        for bad in [
            "",
            "--help",
            "https://github.com/evil/../x",
            "https://github.com/wnzai/demo?token=1",
            "https://evil.example/wnzai/demo",
            "http://github.com/wnzai/demo",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/plain,abc",
            "../outside",
            "/tmp/../etc",
            "https://github.com/a/b/tree/../../x",
            "https://github.com/a/b/blob/main/index.js",
        ] {
            assert!(parse_plugin_source(bad).is_err(), "expected reject: {bad}");
        }
    }

    #[test]
    fn unpack_zip_and_targz_reject_traversal_and_symlinks() {
        // Safe ZIP unpack
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("pkg/package.json", opts).unwrap();
            zw.write_all(br#"{"name":"demo","version":"1.0.0"}"#)
                .unwrap();
            zw.start_file("pkg/index.js", opts).unwrap();
            zw.write_all(b"export default {};").unwrap();
            zw.finish().unwrap();
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = unpack_zip_safe(buf.get_ref(), tmp.path()).unwrap();
        assert!(root.join("package.json").is_file());

        // Traversal ZIP must fail
        let mut bad_zip = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut bad_zip);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("../evil.js", opts).unwrap();
            zw.write_all(b"pwn").unwrap();
            zw.finish().unwrap();
        }
        let tmp2 = tempfile::tempdir().unwrap();
        assert!(unpack_zip_safe(bad_zip.get_ref(), tmp2.path()).is_err());

        // Symlink TAR.GZ must fail
        let mut tar_buf = Vec::new();
        {
            let enc = flate2::write::GzEncoder::new(&mut tar_buf, flate2::Compression::fast());
            let mut tb = tar::Builder::new(enc);
            let mut hdr = tar::Header::new_gnu();
            hdr.set_entry_type(tar::EntryType::Symlink);
            hdr.set_size(0);
            hdr.set_mode(0o777);
            hdr.set_cksum();
            tb.append_link(&mut hdr, "pkg/link", "/etc/passwd").unwrap();
            tb.into_inner().unwrap().finish().unwrap();
        }
        let tmp3 = tempfile::tempdir().unwrap();
        assert!(unpack_targz_safe(&tar_buf, tmp3.path()).is_err());
    }

    #[test]
    fn github_specs_and_community_names_use_cli_resolution() {
        for spec in [
            "workbuddy",
            "trae",
            "zen-free",
            "doubao-work",
            "npm:some-pkg",
            "github:owner/repo",
            "github:owner/repo#feature/ref",
        ] {
            assert!(parse_plugin_source(spec).is_ok(), "{spec}");
        }
        for spec in [
            "github:../x",
            "github:a/b#",
            "github:a/b#../ref",
            "github:a/b#x#y",
        ] {
            assert!(parse_plugin_source(spec).is_err(), "{spec}");
        }
    }
    #[test]
    fn private_browser_events_require_https_or_loopback() {
        for url in [
            "https://login.example/authorize?x=1&y=2",
            "http://localhost:4040",
            "http://[::1]/",
            "http://127.0.0.1:9000/",
        ] {
            assert!(authorization_url(url).is_ok(), "{url}");
        }
        for url in [
            "http://login.example/",
            "https://user:pass@example.org",
            r"https://example.org\evil",
            "https://example.org/\n",
            "http://localhost.evil",
            "javascript:alert(1)",
            "file:///private/data",
        ] {
            assert!(authorization_url(url).is_err(), "{url}");
        }
    }
}
