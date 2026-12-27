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
    path::Path,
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
pub struct PluginHostRow {
    pub name: String,
    pub status: String,
    pub package: Option<String>,
    pub version: Option<String>,
    pub entry: Option<String>,
    pub digest_prefix: Option<String>,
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
    if lower.contains("lacks local registration") || lower.contains("differs from local registration")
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
        rows.push(PluginHostRow {
            name: name.to_owned(),
            status: status.to_owned(),
            package: sanitize_package_name(
                approval.and_then(|a| a.get("package")).and_then(Value::as_str),
            ),
            version: sanitize_version(
                approval.and_then(|a| a.get("version")).and_then(Value::as_str),
            ),
            entry: sanitize_entry_basename(
                approval.and_then(|a| a.get("entry")).and_then(Value::as_str),
            ),
            digest_prefix: sanitize_digest_prefix(
                approval.and_then(|a| a.get("sha256")).and_then(Value::as_str),
            ),
        });
    }
    Ok(rows)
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

/// Single enumerated dispatcher for the `extensions` Tauri IPC command.
pub fn handle(binary: &Path, config: &Path, request: &Value) -> Result<Value, String> {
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
        "mcp_probe_all" => {
            serde_json::to_value(mcp_probe(binary, config, None)?)
                .map_err(|_| "extParseError".into())
        }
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
            handle(missing, cfg, &json!({"action": "mcp_enable", "name": "--help"})).unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(missing, cfg, &json!({"action": "plugin_enable", "name": "../p"})).unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(missing, cfg, &json!({"action": "mcp_probe", "name": "bad__id"})).unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(missing, cfg, &json!({"action": "mcp_probe_server"})).unwrap_err(),
            "extInvalidName"
        );
        assert_eq!(
            handle(missing, cfg, &json!({"action": "mcp_probe_server", "name": ""})).unwrap_err(),
            "extInvalidName"
        );
    }
}
