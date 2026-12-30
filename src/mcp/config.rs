use super::{Command, Result};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    path::Path,
};

pub(super) const CLIENTS: &[&str] = &[
    "openwork", "opencode", "claude", "codex", "gemini", "cursor",
];

fn valid_plugin_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// Match only the exact standard local plugin host argv (`[abs_exe, "plugin", "host", "mcp", "--name", plugin]`).
pub(super) fn standard_plugin_route(argv: &[String]) -> Option<&str> {
    let [exe, plugin, host, mcp, flag, name] = argv else {
        return None;
    };
    if plugin == "plugin"
        && host == "host"
        && mcp == "mcp"
        && flag == "--name"
        && Path::new(exe).is_absolute()
        && valid_plugin_name(name)
    {
        Some(name.as_str())
    } else {
        None
    }
}

pub fn check_client(client: &str) -> Result<()> {
    if CLIENTS.contains(&client) {
        Ok(())
    } else {
        Err("unknown MCP client")
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub allow: Vec<String>,
    pub limit: Option<u64>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields, tag = "transport", rename_all = "lowercase")]
pub(super) enum Target {
    Stdio {
        argv: Vec<String>,
    },
    Http {
        url: String,
        bearer_env: Option<String>,
        #[serde(default)]
        oauth_token_env: Option<String>,
        #[serde(default)]
        oauth_refresh_env: Option<String>,
        #[serde(default)]
        oauth_token_url: Option<String>,
        #[serde(default)]
        oauth_client_id: Option<String>,
        #[serde(default)]
        sse: bool,
    },
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Server {
    // A disable/enable or remove/add cycle can complete between two registry reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    generation: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub share_stateless: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<super::pin::Snapshot>,
    pub enabled: bool,
    pub clients: Vec<String>,
    pub policies: BTreeMap<String, Policy>,
    pub timeout: u64,
    pub target: Target,
}

impl Server {
    pub fn visible(&self, client: &str) -> bool {
        self.enabled && (self.clients.is_empty() || self.clients.iter().any(|c| c == client))
    }
    pub fn allowed(&self, client: &str, tool: &str) -> bool {
        self.policies
            .get(client)
            .is_none_or(|p| p.allow.is_empty() || p.allow.iter().any(|n| n == tool))
    }

    fn validate(&self) -> Result<()> {
        if self.share_stateless
            && (self.clients.is_empty()
                || !matches!(&self.target, Target::Stdio { argv }
                    if argv.first().is_some_and(|exe| Path::new(exe).is_absolute())
                    && !argv.iter().any(|arg| arg == "plugin")))
        {
            return Err(
                "shared MCP requires explicit clients and an absolute stateless stdio command",
            );
        }
        for client in &self.clients {
            check_client(client)?;
        }
        for (client, policy) in &self.policies {
            check_client(client)?;
            if policy.allow.iter().any(|name| name.is_empty()) {
                return Err("empty MCP tool name");
            }
        }
        if !(1..=600).contains(&self.timeout) {
            return Err("MCP timeout must be 1..=600 seconds");
        }
        match &self.target {
            Target::Stdio { argv } => {
                if argv.first().is_none_or(|s| s.trim().is_empty())
                    || argv.iter().any(|s| s.contains('\0'))
                {
                    return Err("invalid MCP argv");
                }
                #[cfg(windows)]
                if matches!(
                    Path::new(&argv[0])
                        .extension()
                        .and_then(|s| s.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("bat" | "cmd")
                ) {
                    return Err("use an executable for MCP stdio");
                }
            }
            Target::Http {
                url,
                bearer_env,
                oauth_token_env,
                oauth_refresh_env,
                oauth_token_url,
                oauth_client_id,
                sse: _,
            } => {
                let url = Url::parse(url).map_err(|_| "invalid MCP URL")?;
                let local = match url.host() {
                    Some(url_host) => url_host
                        .to_string()
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback()),
                    None => false,
                };
                if !(url.scheme() == "https" || (url.scheme() == "http" && local))
                    || url.host().is_none()
                    || !url.username().is_empty()
                    || url.password().is_some()
                    || url.fragment().is_some()
                    || url.query().is_some()
                {
                    return Err(
                        "use an HTTPS or loopback HTTP MCP URL without credentials, query or fragment",
                    );
                }
                if let Some(key) = bearer_env
                    && (key.is_empty()
                        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                {
                    return Err("invalid MCP bearer environment name");
                }
                if bearer_env.is_some() && oauth_token_env.is_some() {
                    return Err("MCP bearer and OAuth credentials are mutually exclusive");
                }
                for key in [oauth_token_env.as_ref(), oauth_refresh_env.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    if key.is_empty()
                        || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        return Err("invalid MCP OAuth environment name");
                    }
                }
                if oauth_refresh_env.is_some()
                    && (oauth_token_env.is_none()
                        || oauth_token_url.is_none()
                        || oauth_client_id.is_none())
                {
                    return Err(
                        "OAuth refresh requires token environment, token URL and client ID",
                    );
                }
                if oauth_token_url.is_some() != oauth_refresh_env.is_some()
                    || oauth_client_id.is_some() != oauth_refresh_env.is_some()
                {
                    return Err("incomplete MCP OAuth configuration");
                }
                if let Some(token_url) = oauth_token_url {
                    let parsed =
                        Url::parse(token_url).map_err(|_| "invalid MCP OAuth token URL")?;
                    let token_local = parsed
                        .host()
                        .and_then(|h| h.to_string().parse::<std::net::IpAddr>().ok())
                        .is_some_and(|ip| ip.is_loopback());
                    if !(parsed.scheme() == "https" || (parsed.scheme() == "http" && token_local))
                        || parsed.username() != ""
                        || parsed.password().is_some()
                        || parsed.query().is_some()
                        || parsed.fragment().is_some()
                    {
                        return Err(
                            "use an HTTPS or loopback HTTP OAuth token URL without credentials, query or fragment",
                        );
                    }
                }
            }
        }
        Ok(())
    }
}

pub(super) type Servers = BTreeMap<String, Server>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    version: u32,
    servers: Servers,
}

fn validate(servers: &Servers) -> Result<()> {
    for (name, server) in servers {
        if name.is_empty()
            || name.len() > 64
            || name.contains("__")
            || name.ends_with('_')
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err("invalid MCP server name");
        }
        server.validate()?;
    }
    Ok(())
}

fn regular(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        _ => Err("expected a regular MCP file"),
    }
}

pub(super) fn load(path: &Path) -> Result<Servers> {
    read_config(path, fs2::FileExt::lock_shared)
}

pub(super) fn load_for_status(path: &Path) -> Result<Servers> {
    read_config(path, fs2::FileExt::try_lock_shared)
}

fn read_config(
    path: &Path,
    acquire: impl FnOnce(&fs::File) -> std::io::Result<()>,
) -> Result<Servers> {
    if !regular(path)? {
        return Ok(Servers::new());
    }
    let lock_path = path.with_file_name("mcp.lock");
    if !regular(&lock_path)? {
        return Err("missing MCP lock");
    }
    let lock = fs::File::open(lock_path).map_err(|_| "cannot read mcp.lock")?;
    acquire(&lock).map_err(|_| "cannot lock mcp.lock")?;
    load_locked(path)
}

fn load_locked(path: &Path) -> Result<Servers> {
    if !regular(path)? {
        return Ok(Servers::new());
    }
    let bytes = fs::read(path).map_err(|_| "cannot read mcp.json")?;
    let approval = path.with_file_name("mcp.approved");
    if !regular(&approval)? {
        return Err("MCP configuration lacks local registration");
    }
    let digest = fs::read(approval).map_err(|_| "cannot read MCP registration")?;
    if digest.as_slice() != Sha256::digest(&bytes).as_slice() {
        return Err("MCP configuration differs from local registration");
    }
    let config: Config = serde_json::from_slice(&bytes).map_err(|_| "invalid mcp.json")?;
    if config.version != 1 {
        return Err("unsupported mcp.json version");
    }
    validate(&config.servers)?;
    Ok(config.servers)
}

fn save(path: &Path, servers: Servers) -> Result<()> {
    validate(&servers)?;
    let bytes = serde_json::to_vec_pretty(&Config {
        version: 1,
        servers,
    })
    .map_err(|_| "cannot encode mcp.json")?;
    let approval = path.with_file_name("mcp.approved");
    regular(&approval)?;
    let previous = if regular(path)? {
        Some(fs::read(path).map_err(|_| "cannot read mcp.json")?)
    } else {
        None
    };
    let digest = Sha256::digest(&bytes);
    crate::paths::write_atomic(&approval, &digest, false, Some(0o600))
        .map_err(|_| "cannot save MCP registration")?;
    if crate::paths::write_atomic(path, &bytes, false, Some(0o600)).is_err() {
        if let Some(previous) = previous {
            let _ = crate::paths::write_atomic(
                &approval,
                &Sha256::digest(previous),
                false,
                Some(0o600),
            );
        }
        return Err("cannot save mcp.json");
    }
    Ok(())
}

pub(super) fn edit(path: &Path, command: Command) -> Result<()> {
    if matches!(command, Command::List | Command::Doctor { .. }) {
        let servers = load(path)?;
        if matches!(command, Command::Doctor { .. }) {
            println!("MCP configuration OK, {} registered servers", servers.len());
            let mut printed_home_note = false;
            let home_flag = if std::env::var_os("MAGPIE_RUST_HOME").is_some() {
                " --home DIR"
            } else {
                ""
            };
            for (name, server) in &servers {
                let Target::Stdio { argv } = &server.target else {
                    continue;
                };
                if super::stdio::local_host(argv) {
                    continue;
                }
                let Some(plugin) = standard_plugin_route(argv) else {
                    continue;
                };
                if !home_flag.is_empty() && !printed_home_note {
                    println!("Replace DIR with the original --home directory.");
                    printed_home_note = true;
                }
                match fs::metadata(&argv[0]) {
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        println!(
                            "Warning: {name} points to a missing plugin host executable. Run: magpie-rust{home_flag} mcp relink {name} --plugin {plugin}"
                        );
                    }
                    _ => {
                        println!(
                            "Note: {name} points to a different executable than this magpie-rust binary. Use the original binary or run: magpie-rust{home_flag} mcp relink {name} --plugin {plugin}"
                        );
                    }
                }
            }
        } else {
            for (name, s) in servers {
                let transport = match s.target {
                    Target::Stdio { .. } => "stdio",
                    Target::Http { .. } => "http",
                };
                let status = if s.enabled { "enabled" } else { "disabled" };
                let clients = if s.clients.is_empty() {
                    "all".into()
                } else {
                    s.clients.join(",")
                };
                println!("{name}\t{transport}\t{status}\t{clients}");
            }
        }
        return Ok(());
    }
    let mut add_hints = None;
    let mut relink_hint = None;
    update(path, |servers| {
        match command {
            Command::Pin {
                name, revoke: true, ..
            } => {
                servers.get_mut(&name).ok_or("unknown MCP server")?.pin = Some(Default::default());
            }
            Command::Add {
                name,
                argv,
                url,
                plugin,
                mut client,
                timeout,
                bearer_env,
                oauth_token_env,
                oauth_refresh_env,
                oauth_token_url,
                oauth_client_id,
                sse,
                share_stateless,
            } => {
                if let Some(existing) = servers.get(&name) {
                    if let Some(plugin) = plugin.as_deref()
                        && let Target::Stdio { argv } = &existing.target
                        && standard_plugin_route(argv) == Some(plugin)
                    {
                        return Err(
                            "MCP server already exists; use mcp relink NAME --plugin PLUGIN to update its host executable",
                        );
                    }
                    return Err("MCP server already exists");
                }
                let mut seen = BTreeSet::new();
                client.retain(|name| seen.insert(name.clone()));
                let target = match (url, plugin) {
                    (Some(url), None) => Target::Http {
                        url,
                        bearer_env,
                        oauth_token_env,
                        oauth_refresh_env,
                        oauth_token_url,
                        oauth_client_id,
                        sse,
                    },
                    (None, Some(plugin)) => {
                        for client in &client {
                            check_client(client)?;
                        }
                        crate::plugin::check_mcp_plugin(&plugin)?;
                        let binary = crate::mcp_client::resolve_binary(None, false)
                            .map_err(|_| "cannot resolve the current magpie-rust executable")?;
                        add_hints = Some((name.clone(), client.clone()));
                        Target::Stdio {
                            argv: vec![
                                binary,
                                "plugin".into(),
                                "host".into(),
                                "mcp".into(),
                                "--name".into(),
                                plugin,
                            ],
                        }
                    }
                    (None, None) => Target::Stdio { argv },
                    _ => return Err("conflicting MCP targets"),
                };
                let server = Server {
                    generation: None,
                    share_stateless,
                    pin: None,
                    enabled: true,
                    clients: client,
                    policies: BTreeMap::new(),
                    timeout,
                    target,
                };
                servers.insert(name, server);
            }
            Command::Relink { name, plugin } => {
                let server = servers.get_mut(&name).ok_or("unknown MCP server")?;
                let Target::Stdio { argv } = &mut server.target else {
                    return Err("MCP server is not a standard local plugin route");
                };
                let existing_plugin = standard_plugin_route(argv)
                    .ok_or("MCP server is not a standard local plugin route")?;
                if existing_plugin != plugin {
                    return Err("MCP server is registered for a different local plugin");
                }
                crate::plugin::check_mcp_plugin(&plugin)?;
                let binary = crate::mcp_client::resolve_binary(None, false)
                    .map_err(|_| "cannot resolve the current magpie-rust executable")?;
                if !Path::new(&binary).is_absolute() {
                    return Err("cannot resolve the current magpie-rust executable");
                }
                argv[0] = binary;
                // Even a same-path replacement invalidates old sessions.
                server.generation = Some(next_generation(server.generation)?);
                relink_hint = Some((name, server.enabled));
            }
            Command::Remove { name } => {
                servers.remove(&name).ok_or("unknown MCP server")?;
            }
            Command::Enable { ref name } | Command::Disable { ref name } => {
                servers.get_mut(name).ok_or("unknown MCP server")?.enabled =
                    matches!(command, Command::Enable { .. });
            }
            Command::Policy {
                name,
                client,
                allow,
                limit,
            } => {
                let server = servers.get_mut(&name).ok_or("unknown MCP server")?;
                if !server.clients.is_empty() && !server.clients.contains(&client) {
                    return Err("client outside MCP server scope");
                }
                server.policies.insert(client, Policy { allow, limit });
            }
            _ => unreachable!(),
        }
        Ok(())
    })?;
    if let Some((name, clients)) = add_hints {
        let home = if std::env::var_os("MAGPIE_RUST_HOME").is_some() {
            println!("Replace DIR with the original --home directory.");
            " --home DIR"
        } else {
            ""
        };
        println!("Registered {name}. Next steps (use the same configuration root)");
        println!("  magpie-rust{home} mcp doctor --probe {name} --json");
        for client in clients {
            println!("  magpie-rust{home} mcp-client preview {client} --project .");
        }
    }
    if let Some((name, enabled)) = relink_hint {
        let home = if std::env::var_os("MAGPIE_RUST_HOME").is_some() {
            println!("Replace DIR with the original --home directory.");
            " --home DIR"
        } else {
            ""
        };
        if enabled {
            println!("Relinked {name}. Next steps (use the same configuration root)");
            println!("  magpie-rust{home} mcp doctor --probe {name} --json");
        } else {
            println!(
                "Relinked {name} (kept disabled). Next steps (use the same configuration root)"
            );
            println!("  magpie-rust{home} mcp enable {name}");
            println!("  magpie-rust{home} mcp doctor --probe {name} --json");
        }
    }
    Ok(())
}

fn next_generation(previous: Option<u64>) -> Result<u64> {
    let next = getrandom::u64().map_err(|_| "cannot identify MCP registration")?;
    Ok(if Some(next) == previous {
        next.wrapping_add(1)
    } else {
        next
    })
}

pub(super) fn update(path: &Path, change: impl FnOnce(&mut Servers) -> Result<()>) -> Result<()> {
    let dir = path.parent().ok_or("missing MCP directory")?;
    fs::create_dir_all(dir).map_err(|_| "cannot create MCP directory")?;
    let lock_path = dir.join("mcp.lock");
    regular(&lock_path)?;
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(lock_path)
        .map_err(|_| "cannot open mcp.lock")?;
    fs2::FileExt::lock_exclusive(&lock).map_err(|_| "cannot lock mcp.lock")?;
    let mut servers = load_locked(path)?;
    let previous = servers.clone();
    change(&mut servers)?;
    for (name, server) in &mut servers {
        if previous.get(name) != Some(server) {
            let prev_gen = previous.get(name).and_then(|s| s.generation);
            if server.generation.is_none() || server.generation == prev_gen {
                server.generation = Some(next_generation(prev_gen)?);
            }
        }
    }
    save(path, servers)
}
