mod backend;
mod config;
mod demand;
mod grant;
mod http;
mod hub;
mod pin;
mod probe;
mod router;
mod stdio;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, &'static str>;
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Args)]
pub(crate) struct McpArgs {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Register a trusted executable after --, a Streamable HTTP endpoint, or an enabled local plugin.
    Add {
        name: String,
        #[arg(long, conflicts_with = "argv", required_unless_present_any = ["argv", "plugin"])]
        url: Option<String>,
        /// Use a trusted, enabled local plugin. Requires at least one --client.
        #[arg(long, requires = "client", conflicts_with_all = ["url", "argv"])]
        plugin: Option<String>,
        #[arg(last=true, num_args=1.., allow_hyphen_values=true)]
        argv: Vec<String>,
        /// Restrict the server to these clients (repeatable).
        #[arg(long)]
        client: Vec<String>,
        /// Set the request deadline in seconds.
        #[arg(long, default_value_t = 50)]
        timeout: u64,
        /// Read a bearer token from this environment variable at connection time.
        #[arg(long, requires = "url")]
        bearer_env: Option<String>,
        /// Read an OAuth access token from this environment variable. The token is refreshed
        /// with `--oauth-refresh-env` when the server returns 401.
        #[arg(long, requires = "url")]
        oauth_token_env: Option<String>,
        /// Read an OAuth refresh token from this environment variable.
        #[arg(long, requires = "oauth_token_env")]
        oauth_refresh_env: Option<String>,
        /// OAuth token endpoint used for refresh-token grants.
        #[arg(long, requires = "oauth_refresh_env")]
        oauth_token_url: Option<String>,
        /// OAuth client identifier used for refresh-token grants.
        #[arg(long, requires = "oauth_refresh_env")]
        oauth_client_id: Option<String>,
        /// Use the legacy MCP HTTP+SSE transport (GET endpoint discovery).
        #[arg(long, requires = "url")]
        sse: bool,
        /// Trust this stateless stdio server to share one process across hub clients.
        #[arg(long, requires_all = ["argv", "client"])]
        share_stateless: bool,
    },
    /// Update an existing standard local plugin route to use this executable without changing its settings.
    Relink {
        name: String,
        /// Trusted, enabled local plugin already referenced by this route.
        #[arg(long)]
        plugin: String,
    },
    /// Replace one client's tool policy for this server.
    Policy {
        name: String,
        #[arg(long)]
        client: String,
        /// Permit only these original tool names (repeatable).
        #[arg(long)]
        allow: Vec<String>,
        /// Maximum call attempts per serve or hub process for this server and client.
        #[arg(long)]
        limit: Option<u64>,
    },
    List,
    Remove {
        name: String,
    },
    Enable {
        name: String,
    },
    Disable {
        name: String,
    },
    /// Validate local configuration without starting servers or making network requests.
    Doctor {
        /// Connect for discovery only. Omit NAME to check all enabled servers.
        #[arg(long,num_args=0..=1,default_missing_value="")]
        probe: Option<String>,
        #[arg(long, requires = "probe")]
        json: bool,
        /// Exit unsuccessfully after reporting all results if any probe failed.
        #[arg(long, requires = "probe")]
        strict: bool,
    },
    /// Pin tool definitions or review changes to an existing pin.
    Pin {
        name: String,
        /// Approve exactly the reviewed snapshot digest.
        #[arg(long, conflicts_with = "revoke")]
        accept: Option<String>,
        /// Revoke all approved tools until a new snapshot is accepted.
        #[arg(long)]
        revoke: bool,
    },
    /// Serve one client over stdio.
    Serve {
        #[arg(long)]
        client: String,
        /// Start with find_tools only. Clients must refresh tools/list after a search.
        #[arg(long)]
        on_demand: bool,
    },
    /// Serve authenticated MCP sessions on 127.0.0.1 only.
    Hub {
        /// Start each session with find_tools only. Clients must refresh tools/list after a search.
        #[arg(long)]
        on_demand: bool,
        /// Enable NAME using mcp-hub-NAME.token beside mcp.json (repeatable).
        #[arg(long, required = true)]
        client: Vec<String>,
        /// Loopback port, or 0 for an ephemeral port.
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Reap inactive backends after this many seconds.
        #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u64).range(1..=86400))]
        idle: u64,
    },
}

/// Count visible routes once for a status report. Never start a backend or
/// wait on a registry writer, and never export the registered commands.
pub(crate) fn configured_visibility() -> Option<impl Fn(&str) -> usize> {
    let path = crate::paths::config_path()?.with_file_name("mcp.json");
    let servers = config::load_for_status(&path).ok()?;
    Some(move |client: &str| servers.values().filter(|s| s.visible(client)).count())
}

/// Strictly redacted read-only summary of registered MCP servers for `/api/status`.
/// Never starts servers, never waits on writers, and never exposes argv, URLs, or bearer envs.
pub(crate) fn status_summary() -> Vec<Value> {
    let Some(path) = crate::paths::config_path().map(|p| p.with_file_name("mcp.json")) else {
        return Vec::new();
    };
    let Ok(servers) = config::load_for_status(&path) else {
        return Vec::new();
    };
    servers
        .into_iter()
        .map(|(name, s)| {
            let transport = match s.target {
                config::Target::Stdio { .. } => "stdio",
                config::Target::Http { .. } => "http",
            };
            let all_clients = s.clients.is_empty();
            let visible_clients: Vec<&str> = config::CLIENTS
                .iter()
                .copied()
                .filter(|c| s.visible(c))
                .collect();
            json!({
                "name": name,
                "transport": transport,
                "enabled": s.enabled,
                "all_clients": all_clients,
                "clients": s.clients,
                "visible_clients": visible_clients,
            })
        })
        .collect()
}

pub(crate) fn run(args: McpArgs) -> std::result::Result<(), String> {
    let path = crate::paths::config_path()
        .ok_or("missing configuration path")?
        .with_file_name("mcp.json");
    let result = match args.command {
        Command::Doctor {
            probe: Some(name),
            json,
            strict,
        } => runtime()?.block_on(probe::doctor(&path, &name, json, strict)),
        Command::Pin {
            name,
            accept,
            revoke: false,
        } => runtime()?.block_on(pin::review(&path, &name, accept.as_deref())),
        Command::Serve { client, on_demand } => {
            config::check_client(&client)?;
            runtime()?.block_on(router::serve(path, client, on_demand))
        }
        Command::Hub {
            client,
            port,
            idle,
            on_demand,
        } => runtime()?.block_on(hub::serve(path, client, port, idle, on_demand)),
        command => config::edit(&path, command),
    };
    result.map_err(String::from)
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Runtime::new().map_err(|_| "cannot start MCP runtime")
}

fn notification(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}

fn request(id: Value, method: &str, params: Value) -> Value {
    let mut msg = notification(method, params);
    msg["id"] = id;
    msg
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn response(id: Value, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn valid_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}
