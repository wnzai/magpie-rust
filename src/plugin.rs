//! Original Magpie bridge and opt-in local plugin host.
#[path = "plugin_host/mod.rs"]
mod plugin_host;
use crate::{Gateway, PreparedCandidate, registry, share};
use axum::body::Bytes;
use clap::{Args, FromArgMatches, Subcommand};
pub(crate) use plugin_host::direct::{Direct, available, bindable, direct_id};
pub(crate) use plugin_host::{agent, check_mcp_plugin, gateway};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    io::{ErrorKind, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

const LIMIT: usize = 4 * 1024 * 1024;
const BAD_REGISTRY: &str = "cannot safely access the Magpie-Rust registry";

#[derive(Args)]
pub(crate) struct PluginArgs {
    #[command(subcommand)]
    command: PluginCmd,
    /// Print a redacted JSON result.
    #[arg(long, global = true)]
    json: bool,
}

/// Parse only standard host arguments. A different configuration root cannot be
/// diagnosed against the router's local registry.
pub(crate) async fn mcp_start_issue(argv: &[String]) -> Option<(&'static str, String)> {
    let matches = PluginArgs::augment_args(clap::Command::new("plugin"))
        .try_get_matches_from(&argv[1..])
        .ok()?;
    let args = PluginArgs::from_arg_matches(&matches).ok()?;
    let PluginCmd::Host(plugin_host::Command::Mcp { plugin, .. }) = args.command else {
        return None;
    };
    plugin_host::mcp_start_issue(&plugin.name).await
}

#[derive(Subcommand)]
enum PluginCmd {
    /// Check packages before installation. Use ./path for local files. No plugin code runs.
    Check {
        #[arg(required=true,num_args=1..=32)]
        packages: Vec<String>,
    },
    /// Manage explicitly trusted local Bun plugins (runs with your OS privileges).
    #[command(subcommand)]
    Host(plugin_host::Command),
    /// Read original plugin metadata. No network or plugin execution.
    List {
        /// Original Magpie configuration directory, for example a portable installation.
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// List qualified model IDs from the specified original gateway.
    Discover(GatewayArgs),
    /// Install a package for review, or register an original gateway model.
    #[command(visible_alias = "install")]
    Add {
        /// Community short name, @scope/pkg, npm:pkg, github:owner/repo[#ref], GitHub URL or ./path.
        #[arg(conflicts_with_all = ["gateway","model","key_env"])]
        package: Option<String>,
        /// Pin a trusted sha512 integrity value for the downloaded package.
        #[arg(long, requires = "package")]
        integrity: Option<String>,
        /// Review the digest in a terminal and confirm to trust and enable.
        #[arg(long, requires = "package", conflicts_with = "dry_run")]
        trust: bool,
        #[arg(long, required_unless_present = "package", requires = "model")]
        gateway: Option<String>,
        #[arg(long, requires = "gateway")]
        key_env: Option<String>,
        #[arg(long, requires = "gateway")]
        model: Option<String>,
        #[arg(long)]
        dry_run: bool,
    },
    /// Show saved plugin routes without contacting their gateways.
    Routes,
    /// Remove only a matching route, even when the original gateway is offline.
    Remove {
        #[arg(long)]
        gateway: String,
        #[arg(long)]
        model: String,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Args)]
struct GatewayArgs {
    /// Explicit loopback origin, e.g. http://127.0.0.1:3425.
    #[arg(long)]
    gateway: String,
    /// Environment variable containing a dedicated original Magpie gateway key.
    #[arg(long)]
    key_env: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    gateway: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protocol: Option<String>,
}

impl Route {
    /// Strictly redacted summary for `/api/status` (never exposes `key_env`).
    pub(crate) fn public_json(&self, model: &str) -> Value {
        json!({
            "model": model,
            "gateway": self.gateway,
            "key_required": self.key_env.is_some(),
        })
    }
}

pub(crate) fn host_status_summary() -> Vec<Value> {
    plugin_host::status_summary()
}

fn origin(input: &str) -> Result<SocketAddr, &'static str> {
    let invalid = "expected http://127.0.0.1:PORT or http://[::1]:PORT";
    let addr: SocketAddr = input
        .strip_prefix("http://")
        .ok_or(invalid)?
        .parse()
        .map_err(|_| invalid)?;
    if !addr.ip().is_loopback() || addr.port() == 0 || input != format!("http://{addr}") {
        return Err(invalid);
    }
    Ok(addr)
}

fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.+".contains(&c))
        && !s.starts_with("sk-")
        && !s.starts_with("mgp_")
        && !(s.starts_with("local-") && s.len() > 22)
}

pub(crate) fn qualified(model: &str) -> bool {
    model.len() <= 512
        && model.contains('/')
        && !model.starts_with("group/")
        && !model.starts_with("auto/")
        && model.split('/').all(safe_name)
}

fn bearer(key_env: Option<&str>) -> Result<String, &'static str> {
    let Some(name) = key_env else {
        return Ok("magpie".into());
    };
    let invalid = "missing or invalid original gateway key environment variable";
    if !name.starts_with("MAGPIE_PLUGIN_")
        || !name.ends_with("_KEY")
        || !name
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(invalid);
    }
    let value = env::var(name).map_err(|_| invalid)?;
    let suffix = value
        .strip_prefix("sk-magpie-")
        .or_else(|| value.strip_prefix("local-"))
        .ok_or(invalid)?;
    if !safe_name(suffix) {
        return Err(invalid);
    }
    Ok(value)
}

#[derive(Deserialize)]
struct Inventory {
    #[serde(default)]
    plugins: Option<Vec<Entry>>,
}

#[derive(Deserialize)]
struct Entry {
    spec: String,
    #[serde(default)]
    off: bool,
    #[serde(default, rename = "autoUpdate")]
    auto_update: String,
}

#[derive(Deserialize)]
struct CachedProvider {
    spec: String,
    id: String,
    #[serde(rename = "signedIn")]
    signed_in: Option<bool>,
}

fn metadata<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, &'static str> {
    let error = "cannot read original plugin metadata as a bounded regular file";
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(error),
    };
    if !meta.is_file() || meta.len() > LIMIT as u64 {
        return Err(error);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| error)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error)?;
    if bytes.len() > LIMIT {
        return Err(error);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "invalid original plugin metadata")
}

fn inspect(home: Option<&Path>, dir: Option<PathBuf>) -> Result<Value, &'static str> {
    let dir = dir
        .or_else(|| home.map(|h| h.join(".config/magpie")))
        .or_else(|| {
            env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("magpie"))
        })
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join(".config/magpie"))
        })
        .ok_or("specify the original configuration directory with --dir")?;
    let Some(list) = metadata::<Inventory>(&dir.join("plugins.json"))? else {
        return Ok(json!({"found":false,"plugins":[]}));
    };
    let (cache, providers) =
        match metadata::<Vec<CachedProvider>>(&dir.join("plugin-providers.json")) {
            Ok(Some(providers)) => ("last_seen", providers),
            Ok(None) => ("missing", Vec::new()),
            Err(_) => ("unreadable", Vec::new()),
        };
    let plugins: Vec<_> = list
        .plugins
        .unwrap_or_default()
        .into_iter()
        .map(|entry| {
            let spec = entry.spec.as_str();
            let name = if spec.contains("://")
                || spec.contains('?')
                || spec.contains('#')
                || spec.contains(':')
            {
                None
            } else if let Some(scope) = spec.strip_prefix('@') {
                scope
                    .split_once('/')
                    .filter(|(a, b)| safe_name(a) && safe_name(b))
                    .map(|_| spec)
            } else {
                spec.rsplit(['/', '\\']).next().filter(|s| safe_name(s))
            };
            let kind = if spec.ends_with(".middleware.js") || spec.ends_with(".middleware.ts") {
                "middleware"
            } else if spec.ends_with(".hooks.js") || spec.ends_with(".hooks.ts") {
                "hooks"
            } else {
                "unknown"
            };
            let update = match entry.auto_update.as_str() {
                "on" => "on",
                "off" => "off",
                _ => "default",
            };
            let cached: Vec<_> = providers
                .iter()
                .filter(|p| p.spec == spec && safe_name(&p.id))
                .map(|p| json!({"id":p.id,"signed_in":p.signed_in}))
                .collect();
            json!({
                "name": name,
                "enabled": !entry.off,
                "auto_update": update,
                "kind": kind,
                "requires_original": true,
                "cached_providers": cached,
            })
        })
        .collect();
    Ok(json!({"found":true,"provider_cache":cache,"plugins":plugins}))
}

fn check_target(addr: SocketAddr, reg: &registry::Registry) -> Result<(), &'static str> {
    let configured = crate::setup::load()
        .map_err(|_| "cannot read listen settings")?
        .and_then(|(_, settings)| {
            settings
                .into_iter()
                .rev()
                .find(|(k, _)| k == "MAGPIE_RUST_LISTEN")
                .map(|(_, v)| v)
        });
    let listen = env::var("MAGPIE_RUST_LISTEN")
        .ok()
        .or(configured)
        .or_else(|| {
            reg.share
                .enabled
                .then(|| reg.share.listen.clone())
                .flatten()
        })
        .unwrap_or_else(|| "127.0.0.1:8787".into());
    let listen: SocketAddr = listen.parse().map_err(|_| "invalid listen setting")?;
    if listen.port() == addr.port()
        || crate::background::active_managed_listen().is_some_and(|s| s.port() == addr.port())
    {
        return Err("gateway port overlaps the Magpie-Rust listener");
    }
    Ok(())
}

struct Catalog {
    caps: BTreeMap<String, crate::model_caps::ModelCaps>,
    ids: BTreeSet<String>,
    protocols: BTreeMap<String, &'static str>,
}

fn declared_protocol(row: &Value) -> Option<&'static str> {
    if let Some(protocol) = row["magpie_protocol"].as_str() {
        return match protocol {
            "messages" => Some("messages"),
            "responses" => Some("responses"),
            "chat" => Some("chat"),
            _ => None,
        };
    }

    // Native endpoint metadata describes what the original host already
    // serves without translation. Infer a protocol only for an unambiguous
    // single endpoint. A multi-endpoint model must keep each native path: a
    // preference is not permission to translate it a second time.
    let endpoints = row["native_endpoints"].as_array()?;
    if endpoints.len() != 1 {
        return None;
    }
    let endpoint = endpoints[0].as_str()?;
    if let Some(preferred) = row["magpie_prefers"].as_str()
        && preferred != endpoint
    {
        return None;
    }
    match endpoint {
        "/v1/messages" => Some("messages"),
        "/v1/responses" => Some("responses"),
        "/v1/chat/completions" => Some("chat"),
        _ => None,
    }
}

async fn discover(args: &GatewayArgs) -> Result<Catalog, &'static str> {
    let error = "original gateway discovery failed";
    let proxy = crate::upstream_proxy::UpstreamProxy::load_effective().unwrap_or_default();
    let client = proxy
        .apply_to_builder(
            reqwest::Client::builder()
                .user_agent(crate::GATEWAY_UA)
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(8)),
        )
        .build()
        .map_err(|_| error)?;
    let mut response = client
        .get(format!("{}/v1/models", args.gateway))
        .bearer_auth(bearer(args.key_env.as_deref())?)
        .send()
        .await
        .map_err(|_| error)?;
    match response.status().as_u16() {
        200 => (),
        401 | 403 => return Err("gateway denied access; check the dedicated gateway key"),
        300..=399 => return Err("gateway redirect refused"),
        _ => return Err(error),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| error)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err("model list too large");
        }
        bytes.extend_from_slice(&chunk);
    }
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| error)?;
    let invalid = "expected the original Magpie model catalog";
    if data["object"] != "list" || data["has_more"] != false {
        return Err(invalid);
    }
    let mut ids = BTreeSet::new();
    let mut protocols = BTreeMap::new();
    let mut caps = BTreeMap::new();
    for row in data["data"].as_array().ok_or(invalid)? {
        let id = row["id"].as_str().ok_or(invalid)?;
        if row["object"] != "model" || !row["magpie_label"].is_string() {
            return Err(invalid);
        }
        if !qualified(id) || row["owned_by"].as_str() != id.split_once('/').map(|(p, _)| p) {
            continue;
        }
        if !ids.insert(id.to_owned()) {
            return Err("ambiguous gateway model ID");
        }
        if let Some(info) = crate::model_caps::ModelCaps::from_row(row) {
            caps.insert(id.to_owned(), info);
        }
        // Explicit local-host metadata wins. For original Magpie catalogs,
        // accept only a single native endpoint; never infer from a preference
        // when the host advertises multiple native paths.
        if let Some(protocol) = declared_protocol(row) {
            protocols.insert(id.to_owned(), protocol);
        }
    }
    Ok(Catalog {
        ids,
        protocols,
        caps,
    })
}

fn registry_path() -> Result<PathBuf, &'static str> {
    let path = registry::registry_path().ok_or(BAD_REGISTRY)?;
    let dir = path.parent().ok_or(BAD_REGISTRY)?;
    if dir.file_name() != Some("magpie-rust".as_ref()) || dir.join("plugins.json").exists() {
        return Err(BAD_REGISTRY);
    }
    for candidate in [dir, &path, &dir.join("magpie.lock")] {
        match fs::symlink_metadata(candidate) {
            Ok(meta) if meta.is_symlink() || (candidate != dir && !meta.is_file()) => {
                return Err(BAD_REGISTRY);
            }
            Ok(_) => (),
            Err(e) if e.kind() == ErrorKind::NotFound => (),
            Err(_) => return Err(BAD_REGISTRY),
        }
    }
    Ok(path)
}

fn edit(
    path: &Path,
    model: &str,
    route: Route,
    caps: Option<crate::model_caps::ModelCaps>,
    remove: bool,
    dry_run: bool,
) -> Result<Value, &'static str> {
    if !qualified(model) {
        return Err("expected a qualified provider/model ID");
    }
    let change = |reg: &mut registry::Registry| -> Result<(), &'static str> {
        let existing = reg.plugin_routes.get(model);
        let mut bindings = reg
            .agent_routes
            .values()
            .chain(reg.profiles.values().flat_map(|p| p.agent_routes.values()))
            .filter_map(|s| s.strip_prefix("plugin/"));
        if remove {
            if existing.is_none_or(|r| r.gateway != route.gateway) {
                return Err("no matching route for that model and gateway");
            }
            if bindings.any(|id| id == model) {
                return Err(
                    "plugin model is still bound. Reset the client or update its profile first",
                );
            }
            reg.plugin_routes.remove(model);
        } else {
            if reg.providers.contains_key("plugin")
                || existing.is_some()
                || bindings.any(|id| !reg.plugin_routes.contains_key(id))
                || reg
                    .groups
                    .values()
                    .any(|g| g.targets.iter().any(|t| t.provider == "plugin"))
            {
                return Err("route or plugin namespace already in use");
            }
            check_target(origin(&route.gateway)?, reg)?;
            reg.plugin_routes.insert(model.to_owned(), route.clone());
        }
        reg.plugin_model_caps.remove(model);
        if let Some(caps) = caps {
            reg.plugin_model_caps.insert(model.to_owned(), caps);
        }
        Ok(())
    };
    registry::update_plugin_routes(path, dry_run, change).map_err(|_| BAD_REGISTRY)??;
    Ok(json!({
        "action": if remove {"remove"} else {"add"},
        "dry_run": dry_run,
        "model": format!("plugin/{model}"),
        "gateway": route.gateway,
    }))
}

async fn execute(command: PluginCmd, home: Option<&Path>) -> Result<Value, &'static str> {
    if let PluginCmd::Check { packages } = command {
        return plugin_host::install::check(&packages).await;
    }
    if let PluginCmd::Host(host) = command {
        return plugin_host::run(host).await;
    }
    if let PluginCmd::List { dir } = command {
        return inspect(home, dir);
    }
    let path = registry_path()?;
    let reg = registry::load_from_path(&path).map_err(|_| BAD_REGISTRY)?;
    match command {
        PluginCmd::Check { .. } | PluginCmd::List { .. } | PluginCmd::Host(_) => unreachable!(),
        PluginCmd::Routes => {
            let mut routes = Vec::new();
            for (model, route) in &reg.plugin_routes {
                if !qualified(model) || origin(&route.gateway).is_err() {
                    return Err(BAD_REGISTRY);
                }
                routes.push(json!({"model":format!("plugin/{model}"),"gateway":route.gateway,"key_required":route.key_env.is_some()}));
            }
            Ok(json!({"routes":routes}))
        }
        PluginCmd::Discover(args) => {
            check_target(origin(&args.gateway)?, &reg)?;
            let Catalog {
                ids,
                protocols,
                caps,
            } = discover(&args).await?;
            let mut capabilities = BTreeMap::new();
            for (id, info) in caps {
                let mut row = json!({});
                info.publish(&mut row);
                capabilities.insert(id, row);
            }
            Ok(
                json!({"gateway":args.gateway,"models":ids,"protocols":protocols,"capabilities":capabilities,"plugin_ownership":"unverified"}),
            )
        }
        PluginCmd::Add {
            gateway,
            model,
            key_env,
            dry_run,
            ..
        } => {
            let gateway = GatewayArgs {
                gateway: gateway.ok_or("missing gateway")?,
                key_env,
            };
            let model = model.ok_or("missing model")?;
            if !qualified(&model) {
                return Err("expected a qualified provider/model ID");
            }
            check_target(origin(&gateway.gateway)?, &reg)?;
            let mut catalog = discover(&gateway).await?;
            if !catalog.ids.contains(&model) {
                return Err("model absent from the original gateway catalog");
            }
            edit(
                &path,
                &model,
                Route {
                    gateway: gateway.gateway,
                    key_env: gateway.key_env,
                    protocol: catalog.protocols.get(&model).map(|s| (*s).to_owned()),
                },
                catalog.caps.remove(&model),
                false,
                dry_run,
            )
        }
        PluginCmd::Remove {
            gateway,
            model,
            dry_run,
        } => {
            origin(&gateway)?;
            edit(
                &path,
                &model,
                Route {
                    gateway,
                    key_env: None,
                    protocol: None,
                },
                None,
                true,
                dry_run,
            )
        }
    }
}

pub(crate) fn run(args: PluginArgs, home: Option<PathBuf>) -> ExitCode {
    let preflight = matches!(args.command, PluginCmd::Check { .. });
    let mail_preview = matches!(
        args.command,
        PluginCmd::Host(plugin_host::Command::MailWatch { .. })
    );
    let check = matches!(
        args.command,
        PluginCmd::Host(plugin_host::Command::CheckMiddleware { .. })
    );
    let stdio = matches!(
        args.command,
        PluginCmd::Host(plugin_host::Command::Mcp { .. })
    );
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "cannot start plugin command".to_owned())
        .and_then(|runtime| {
            if let PluginCmd::Add {
                package: Some(spec),
                integrity,
                dry_run,
                trust,
                ..
            } = &args.command
            {
                return runtime.block_on(plugin_host::install::run(
                    spec,
                    integrity.as_deref(),
                    *dry_run,
                    *trust,
                ));
            }
            runtime.block_on(plugin_host::bun::command(execute(
                args.command,
                home.as_deref(),
            )))
        });
    let value = match result {
        Ok(value) => value,
        Err(error) => {
            if args.json {
                eprintln!("{}", json!({"error":error}))
            } else {
                eprintln!("magpie-rust plugin: {error}")
            }
            return ExitCode::FAILURE;
        }
    };
    if stdio {
        return ExitCode::SUCCESS;
    }
    if args.json {
        println!("{value}")
    } else if mail_preview {
        plugin_host::mail_watch::display(&value);
    } else if preflight {
        plugin_host::install::display(&value);
    } else {
        println!("{value:#}")
    }
    if (check || preflight) && value["failed"] != 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

pub(crate) fn models(reg: &registry::Registry) -> impl Iterator<Item = &String> {
    reg.plugin_routes.iter().filter_map(|(model, route)| {
        (qualified(model)
            && origin(&route.gateway).is_ok()
            && !reg.providers.contains_key("plugin"))
        .then_some(model)
    })
}

pub(crate) fn validate_listener(
    reg: &registry::Registry,
    listen: SocketAddr,
) -> Result<(), &'static str> {
    for (model, route) in &reg.plugin_routes {
        if !qualified(model) || reg.providers.contains_key("plugin") {
            return Err("invalid or conflicting plugin route");
        }
        if origin(&route.gateway)?.port() == listen.port() {
            return Err("plugin gateway port overlaps the Magpie-Rust listener");
        }
    }
    Ok(())
}

pub(crate) fn workbuddy_queue_error() -> Value {
    json!({"error":{
        "type":"rate_limit_error",
        "code":"workbuddy_queue_waiting",
        "message":"provider queue is busy; retry later"
    }})
}

// Recognize only the host's normalized envelope. Do not forward raw vendor text.
pub(crate) fn is_workbuddy_queue(model: Option<&str>, body: &[u8]) -> bool {
    matches!(
        model.and_then(|id| id.split_once('/')),
        Some(("workbuddy" | "workbuddy-ai", _))
    ) && body.len() <= 512
        && serde_json::from_slice::<Value>(body).is_ok_and(|v| v == workbuddy_queue_error())
}

// Apply the gateway's display redaction even when request privacy is off.
// Cut off credential lists as a unit, before limiting the displayed length.
fn safe_host_message(message: &str) -> String {
    static CREDENTIAL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?ix)
            authorization | bearer\s | basic\s | cookie | password | credential | secret |
            api[-_\x20]?key | (?:access|refresh|id)[-_\x20]?token | token\s*[:=] | \btoken\b |
            \b(?:key|session|sid|passwd)\s*[:=] | \bsk- | https?:// | [a-z0-9_+=/.-]{28,}
        ",
        )
        .unwrap()
    });
    let prefix = CREDENTIAL
        .find(message)
        .map_or(message, |m| {
            message[..m.start()].trim_end_matches(|c: char| {
                c.is_whitespace()
                    || matches!(c, '(' | '[' | '{' | ':' | '-' | '–' | '—' | '（' | '：')
            })
        })
        .trim();
    if prefix.is_empty() {
        return "Plugin upstream request failed".into();
    }
    crate::privacy::PrivacyVault::default()
        .redact_display(prefix)
        .chars()
        .take(1024)
        .collect()
}

// A saved loopback host can sit behind a second protocol bridge. Rebuild
// only its normalized errors in the client protocol, never relay extra fields.
pub(crate) fn host_diagnostic(
    status: axum::http::StatusCode,
    body: &[u8],
) -> Option<(&'static str, String)> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let error = &value["error"];
    let code = match error["code"].as_str()? {
        "plugin_login_required" if status.as_u16() == 401 => "plugin_login_required",
        "plugin_upstream_error" if status.is_client_error() || status.is_server_error() => {
            "plugin_upstream_error"
        }
        _ => return None,
    };
    let message = error["message"].as_str()?;
    if message.is_empty() || message.len() > 4096 || message.chars().any(char::is_control) {
        return None;
    }
    Some((code, safe_host_message(message)))
}

pub(crate) fn filter_response(headers: &mut axum::http::HeaderMap) {
    headers.retain(|name, value| {
        matches!(
            name.as_str(),
            "content-type" | "content-length" | "content-encoding" | "retry-after"
        ) || (name.as_str() == "x-should-retry" && value == "false")
    });
}

pub(crate) fn selection<'a>(
    reg: &registry::Registry,
    requested: Option<&'a str>,
) -> Option<&'a str> {
    let requested = requested?;
    let normalized = requested
        .strip_prefix("magpie-rust/")
        .or_else(|| requested.strip_prefix("magpie/"))
        .or_else(|| crate::legacy::strip_model_prefix(requested))
        .unwrap_or(requested);
    if reg.plugin_routes.is_empty() && reg.providers.contains_key("plugin") {
        return None;
    }
    normalized.strip_prefix("plugin/")
}

pub(crate) enum PrepareError {
    Rejected,
    BridgeReject(crate::bridge::BridgeReject),
}

// Only the three native text-generation endpoints are supported. A missing or unsafe route fails closed,
// even if another agent binding or a legacy default upstream is configured.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    state: &Gateway,
    history: &mut crate::sessions::HistoryReader<'_>,
    reg: &registry::Registry,
    model: &str,
    method: &axum::http::Method,
    route: &str,
    body: &Bytes,
    parsed_json: Option<&mut Value>,
    raw_idx: Option<&crate::RawObjectIndex>,
    caller: Option<&share::CallerKey>,
) -> Result<PreparedCandidate, PrepareError> {
    if method != axum::http::Method::POST
        || !matches!(
            route,
            "/v1/chat/completions" | "/v1/responses" | "/v1/messages"
        )
        || (!qualified(model) && !direct_id(model))
        || reg.providers.contains_key("plugin")
        || !state.listen.ip().is_loopback()
        || state.share_enabled(reg)
        || caller.is_some_and(|c| !c.allows_model(Some(&format!("plugin/{model}")), None))
    {
        return Err(PrepareError::Rejected);
    }
    let (target, headers, protocol) = if let Some(saved) = reg.plugin_routes.get(model) {
        let addr = origin(&saved.gateway).map_err(|_| PrepareError::Rejected)?;
        if addr.port() == state.listen.port() {
            return Err(PrepareError::Rejected);
        }
        let key = bearer(saved.key_env.as_deref()).map_err(|_| PrepareError::Rejected)?;
        (
            Url::parse(&saved.gateway).map_err(|_| PrepareError::Rejected)?,
            crate::openai_bridge_headers(&key, None).ok_or(PrepareError::Rejected)?,
            saved.protocol.as_deref(),
        )
    } else if plugin_host::direct::registered(model) {
        (
            Url::parse("magpie-plugin://local").map_err(|_| PrepareError::Rejected)?,
            axum::http::HeaderMap::new(),
            None,
        )
    } else {
        return Err(PrepareError::Rejected);
    };
    // The local session store has no caller namespace.
    let translated = translate(
        route,
        protocol,
        || crate::prepare_value_with_model(body, parsed_json.as_deref(), model, false),
        reg.plugin_model_caps.get(model),
        caller.is_none().then_some(history),
    )
    .map_err(PrepareError::BridgeReject)?;
    let (path, mode, body, streaming, include_usage) = match translated {
        Some((path, mode, body, stream, usage)) => (path, Some(mode), body, stream, usage),
        None => (
            route,
            None,
            crate::rewrite_model_from(
                body,
                parsed_json,
                raw_idx,
                model,
                target.scheme() != "magpie-plugin" || route == "/v1/chat/completions",
            )
            .ok_or(PrepareError::Rejected)?,
            false,
            false,
        ),
    };
    Ok(PreparedCandidate {
        route_leaf: None,
        demoted: false,
        provider_name: "plugin".into(),
        group_name: None,
        model: model.to_owned(),
        key_slot: None,
        credential: None,
        oauth_cfg: None,
        codex_collect_sse: false,
        target,
        path: path.to_owned(),
        mode,
        body,
        headers,
        streaming,
        include_usage,
        apply_privacy: false,
        privacy_redacted: false,
        redacted_count: 0,
    })
}

// Both saved gateway routes and in-process plugins use the same wire conversions.
type Translation = (&'static str, crate::bridge::Mode, Bytes, bool, bool);

fn translate(
    route: &str,
    protocol: Option<&str>,
    input: impl FnOnce() -> Option<Value>,
    caps: Option<&crate::model_caps::ModelCaps>,
    sessions: Option<&mut crate::sessions::HistoryReader<'_>>,
) -> Result<Option<Translation>, crate::bridge::BridgeReject> {
    use crate::bridge::{self, Mode};
    let invalid = ("invalid_request", "invalid plugin request");
    let value = || input().ok_or(invalid);
    Ok(Some(match (route, protocol) {
        ("/v1/messages", Some("chat")) => {
            let (translated, stream) = bridge::request_from_value_with_caps(value()?, caps)?;
            (
                "/v1/chat/completions",
                Mode::MessagesToChat,
                translated,
                stream,
                false,
            )
        }
        ("/v1/messages", Some("responses")) => {
            let (translated, stream) =
                bridge::messages_to_responses_request_from_value(&value()?, caps)?;
            (
                "/v1/responses",
                Mode::MessagesToResponses,
                translated,
                stream,
                false,
            )
        }
        ("/v1/chat/completions", Some("messages")) => {
            let (translated, stream, usage) = bridge::chat_request_from_value(&value()?)?;
            (
                "/v1/messages",
                Mode::ChatToMessages,
                translated,
                stream,
                usage,
            )
        }
        ("/v1/responses", Some("chat")) => {
            let converted = bridge::responses_chat::responses_to_chat_request_with_sessions(
                &value()?,
                sessions,
            )?;
            let stream = converted["stream"] == true;
            (
                "/v1/chat/completions",
                Mode::ResponsesToChat,
                serde_json::to_vec(&converted).map_err(|_| invalid)?.into(),
                stream,
                false,
            )
        }
        ("/v1/responses", Some("messages")) => {
            let (translated, stream) =
                bridge::responses_request_with_sessions_from_value(&value()?, sessions)?;
            (
                "/v1/messages",
                Mode::ResponsesToMessages,
                translated,
                stream,
                false,
            )
        }
        _ => return Ok(None),
    }))
}

#[test]
fn plugin_host_message_trims_dangling_url_delimiters() {
    let prefix = "Free usage limit reached. Free models work in OpenCode";
    for separator in [" (", " [", ": - ", "（"] {
        assert_eq!(
            safe_host_message(&format!(
                "{prefix}{separator}https://example.org/?key=private)"
            )),
            prefix
        );
    }
    assert_eq!(
        safe_host_message("http://example.org"),
        "Plugin upstream request failed"
    );
    assert_eq!(safe_host_message("Retry (later)"), "Retry (later)");
}
