mod antigravity_usage;
mod background;
mod block_patterns;
mod bridge;
mod clients;
mod count_tokens;
mod dashboard_html;
mod decompress;
mod gate;
mod gemini;
mod http_server;
mod import;
pub mod kimi_desktop;
mod ledger;
mod legacy;
mod mcp;
mod mcp_client;
mod model_caps;
mod oauth;
mod observability;
mod paths;
mod plugin;
mod pricing;
mod privacy;
mod process_stats;
mod process_tree;
mod provider_test;
mod proxy_origin;
mod registry;
mod request_encoding;
mod resume;
mod routes;
mod service;
mod sessions;
mod setup;
mod share;
mod slow;
mod sse;
mod status;
mod task;
mod update;
mod upstream_proxy;
mod upstream_quota;
mod usage;
mod visibility;
mod wizard;

use std::{
    collections::{HashMap, VecDeque},
    error::Error,
    fmt,
    net::SocketAddr,
    ops::Range,
    process::ExitCode,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};
use futures_util::{Stream, StreamExt, pin_mut};
use request_encoding::BodyRoomGuard;
use reqwest::Url;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::{Value, json, value::RawValue};
use sha2::{Digest, Sha256};

const QUICK_START: &str = "\
Quick start:
  magpie-rust setup
  magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
  magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,deepseek/deepseek-v4 routing=failover
  magpie-rust claude group/opus-pool
  magpie-rust up && magpie-rust doctor && magpie-rust quota

Settings come from flags, then MAGPIE_RUST_* environment variables, then
the config file (MAGPIE_RUST_CONFIG, default ~/.config/magpie-rust/magpie-rust.env).";

const MAIN_HELP_TEMPLATE: &str = "\
{about-with-newline}
Usage: {usage}

Start:
  setup          Interactive first-run wizard (provider, agent, start, smoke test)
  import-magpie  Import providers, key pools, quotaGroups, and OAuth logins from original Magpie
  auth           Import and inspect official subscription OAuth accounts (Codex / Claude / Gemini)
  up             Start the configured gateway in the background
  down           Stop the managed gateway
  reset          Restore client settings, keeping accounts and usage (try --dry-run)

Routing:
  provider    Manage named upstream providers and multi-account pools
  plugin      Manage trusted local plugins and original Magpie gateway routes
  mcp         Register plugins or other MCP backends and serve clients
  mcp-client  Preview, connect, inspect, or disconnect client MCP configs
  group       Manage failover, round-robin, usage, and pace routing groups
  claude      Bind Claude Code to <provider/model | group/name | passthrough>
  codex       Bind Codex CLI to <provider/model | group/name | passthrough>
  opencode    Bind OpenCode to <provider/model | group/name | passthrough>
  gemini      Bind Gemini CLI to <provider/model | group/name | passthrough>
  use         Bind an agent (`use <agent> <target>`) or activate a saved profile
  save        Save current agent routes as a named scene profile
  privacy     Toggle in-memory secret redaction (`on` / `off` / `status`)
  guard       Block request text (`check FILE` / `on FILE` / `off` / `status`)
  price       View or override model pricing ($/M tokens) for quota costs
  share       Toggle LAN sharing (`on` / `off` / `status`)
  key         Manage per-caller API keys and daily/monthly quotas (`add` / `list` / `remove`)

Observe:
  status      Show gateway status, alerts, privacy redactions, and connected clients
  doctor      Diagnose port, config, upstream reachability, and client wiring
  quota       Show tokens, USD cost, cache savings, burn rate, quotas, and --watch monitor
  tail        Stream live sanitized request traces (-n, -f/--follow, --json, --errors-only)
  update      Check for stable updates and show upgrade instructions (alias: `upgrade`)
  service     Install, uninstall, or inspect the per-user gateway service

Options:
{options}
{after-help}";

/// Pure-Rust multi-provider AI gateway for Claude Code, Codex, OpenCode, and Gemini CLI:
/// provider pools, failover/usage groups, cross-protocol bridges, privacy redaction, and cost ledger.
#[derive(Parser)]
#[command(version, help_template = MAIN_HELP_TEMPLATE, after_help = QUICK_START)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Isolate gateway and client configuration under this directory.
    #[arg(long, global = true, env = "MAGPIE_RUST_HOME")]
    home: Option<std::path::PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// Interactive first-run setup wizard (also supports `--yes` for scripts and CI).
    Setup(wizard::SetupArgs),
    /// Import providers, multi-key pools, models, quotaGroups, and OAuth logins from original Magpie.
    ImportMagpie(import::ImportMagpieArgs),
    /// Manage trusted local plugins and original Magpie gateway routes.
    Plugin(plugin::PluginArgs),
    /// Preview or manage reviewed agent adapters without executing plugin code.
    #[command(subcommand)]
    Agent(plugin::agent::Agent),
    /// Register plugins or other MCP backends and serve clients.
    Mcp(mcp::McpArgs),
    /// Preview, connect, inspect, or disconnect MCP client configurations.
    McpClient(mcp_client::McpClientArgs),
    /// Import, inspect, and refresh official subscription OAuth accounts (pure Rust, zero browser runtime).
    Auth {
        #[command(subcommand)]
        command: oauth::AuthCmd,
    },
    /// Run the gateway in the foreground.
    #[command(hide = true, after_help = QUICK_START)]
    Serve(Box<Config>),
    /// Start the configured gateway in the background.
    Up {
        /// Address to listen on (overrides MAGPIE_RUST_LISTEN and configured address).
        #[arg(long)]
        listen: Option<SocketAddr>,
        /// Upstream HTTP/HTTPS proxy URL, `env` (use HTTPS_PROXY/HTTP_PROXY/ALL_PROXY/NO_PROXY),
        /// or `off` to connect directly. Persisted for background restarts.
        #[arg(
            long,
            env = "MAGPIE_RUST_UPSTREAM_PROXY",
            value_parser = upstream_proxy::UpstreamProxy::parse,
            hide_env_values = true
        )]
        upstream_proxy: Option<upstream_proxy::UpstreamProxy>,
    },
    /// Stop only the managed gateway.
    Down,
    /// Install, uninstall, or inspect the per-user gateway service.
    Service {
        #[command(subcommand)]
        command: service::ServiceCmd,
    },
    /// Show gateway, client and recent traffic information.
    Status {
        #[arg(long)]
        json: bool,
        /// Skip non-blocking update check notices and background cache refresh.
        #[arg(long)]
        offline: bool,
    },
    /// Write a config file plus Codex and OpenCode snippets that point at the gateway.
    #[command(hide = true)]
    Init(setup::Init),
    /// Back up client files and set local API endpoints.
    #[command(hide = true)]
    Connect(clients::Client),
    /// Undo built-in client bindings. Keep providers, accounts, usage, MCP and plugins.
    Reset {
        /// Restore one client or all four. A conflict stops the whole reset.
        #[arg(default_value="all",value_parser=["claude","codex","opencode","gemini","all"])]
        client: String,
        /// Check for conflicts without writing files or testing write permissions.
        #[arg(long, visible_alias = "preview")]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Move existing client bindings between two loopback gateway addresses.
    Rewire(clients::Rewire),
    /// Restore client files after checking for conflicts.
    #[command(hide = true)]
    Disconnect(clients::Client),
    /// Diagnose client wiring, configuration, port and TCP reachability.
    Doctor {
        #[arg(long)]
        clients_only: bool,
        /// Print raw machine-readable JSON instead of the human checklist.
        #[arg(long)]
        json: bool,
        /// Skip non-blocking update check notices and background cache refresh.
        #[arg(long)]
        offline: bool,
        /// Test an unsaved set of URLs instead of the saved routes.
        #[arg(long, requires = "upstream")]
        preview: bool,
        #[arg(long,value_parser=upstream_url,requires="preview")]
        upstream: Option<Url>,
        #[command(flatten)]
        routes: routes::Routes,
    },
    /// Replace only the routing section of an existing configuration.
    #[command(hide = true)]
    Configure {
        #[arg(long,value_parser=upstream_url)]
        upstream: Url,
        #[command(flatten)]
        routes: routes::Routes,
    },
    /// Manage named upstream providers and multi-account pools.
    Provider {
        #[command(subcommand)]
        command: registry::ProviderCmd,
    },
    /// Manage named failover / round-robin / usage routing groups (`group/<name>`).
    Group {
        #[command(subcommand)]
        command: registry::GroupCmd,
    },
    /// Bind an agent (`use <agent> <target>`) or activate a saved profile (`use <profile>`).
    Use(registry::UseArgs),
    /// Shortcut for `profile save <name>`: save current agent routes as a named profile.
    Save(registry::SaveShortcutArgs),
    /// Shortcut: bind Claude Code to `<provider/model | group/name>` and wire losslessly.
    Claude(registry::AgentShortcutArgs),
    /// Shortcut: bind Codex CLI to `<provider/model | group/name>` and wire losslessly.
    Codex(registry::AgentShortcutArgs),
    /// Shortcut: bind OpenCode to `<provider/model | group/name>` and wire losslessly.
    Opencode(registry::AgentShortcutArgs),
    /// Shortcut: bind Gemini CLI to `<provider/model | group/name>` and wire losslessly.
    Gemini(registry::AgentShortcutArgs),
    /// Save, list, or switch full-stack agent routing scene profiles (`work`, `budget`, `local`, ...).
    #[command(hide = true)]
    Profile {
        #[command(subcommand)]
        command: registry::ProfileCmd,
    },
    /// Toggle in-memory privacy redaction (`on` / `off` / `status`).
    Privacy {
        #[command(subcommand)]
        command: registry::PrivacyCmd,
    },
    /// Validate or configure native block-patterns rules. Restart the gateway after changes.
    Guard {
        #[command(subcommand)]
        command: block_patterns::Command,
    },
    /// View built-in model pricing or override rates (`price set <provider/model> --input $/M --output $/M`).
    Price {
        #[command(subcommand)]
        command: pricing::PriceCmd,
    },
    /// Enable or disable LAN sharing (`share on [--listen 0.0.0.0:8787] [--require-key-local]`).
    Share {
        #[command(subcommand)]
        command: share::ShareCmd,
    },
    /// Manage per-caller API keys and token/USD quotas for LAN sharing (`key add|list|remove`).
    Key {
        #[command(subcommand)]
        command: share::KeyCmd,
    },
    /// Show real persisted usage, USD cost, cache savings, burn rate, upstream quotas, alerts, and `--watch` live dashboard.
    Quota(ledger::QuotaArgs),
    /// Tail live sanitized request traces from the gateway ring buffer (`-n`, `-f`, `--json`, `--errors-only`).
    Tail(status::TailArgs),
    /// Check for stable updates and print platform-appropriate upgrade instructions (no silent install).
    #[command(alias = "upgrade")]
    Update(update::UpdateArgs),
}

#[derive(Args)]
struct Config {
    #[command(flatten)]
    middleware: plugin::gateway::Settings,
    /// Renew these enabled OAuth providers near expiry even without requests.
    /// Only use after other apps have stopped renewing the same sign-in.
    #[arg(long, env = "MAGPIE_RUST_RENEW_IDLE", value_delimiter = ',')]
    renew_idle: Vec<String>,
    /// Loopback checks proxy Host, Origin and cross-site requests. Sharing or a non-loopback
    /// bind uses caller keys for remote clients (also local with --require-key-local).
    #[arg(long, env = "MAGPIE_RUST_LISTEN", default_value = "127.0.0.1:8787")]
    listen: SocketAddr,
    /// Base URL of the OpenAI- or Anthropic-compatible API, without /v1
    /// (for example https://api.anthropic.com or http://127.0.0.1:8080).
    #[arg(long, env = "MAGPIE_RUST_UPSTREAM", value_parser = upstream_url)]
    upstream: Option<Url>,
    /// Startup health probe for a registry-only gateway.
    #[arg(skip)]
    registry_probe: Option<Url>,
    #[command(flatten)]
    routes: routes::Routes,
    /// Largest request body, in bytes, forwarded in a single request (default 32 MiB, maximum 64 MiB).
    #[arg(long, env = "MAGPIE_RUST_MAX_REQUEST_BYTES", default_value_t = 33_554_432, value_parser = clap::value_parser!(u64).range(1..=MAX_REQUEST_BYTES_CEILING))]
    max_request_bytes: u64,
    /// Requests allowed per X-Magpie-Task-Id.
    #[arg(long, env = "MAGPIE_RUST_MAX_TASK_REQUESTS", default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..))]
    max_task_requests: u32,
    /// Total request-body bytes allowed per X-Magpie-Task-Id.
    #[arg(long, env = "MAGPIE_RUST_MAX_TASK_INPUT_BYTES", default_value_t = 8_388_608, value_parser = clap::value_parser!(u64).range(1..=1_099_511_627_776))]
    max_task_input_bytes: u64,
    /// Maximum wait for room before reading an identity upload of at least
    /// 1 MiB with a known length (0 disables waiting). With waiting enabled,
    /// only `Expect: 100-continue` clients queue unless eager uploads are
    /// explicitly allowed. Compressed and unknown-length uploads never queue.
    #[arg(long, env = "MAGPIE_RUST_BODY_ROOM_WAIT_MS", default_value_t = 0, value_parser = clap::value_parser!(u64).range(0..=120_000))]
    body_room_wait_ms: u64,
    /// Also let large uploads sent without `Expect: 100-continue` wait for
    /// body room. Their body bytes hide a client's FIN or RST, so a waiter
    /// that disconnects may keep its place until the wait ends. Requires
    /// a nonzero `--body-room-wait-ms`.
    #[arg(long, env = "MAGPIE_RUST_BODY_ROOM_WAIT_EAGER_UPLOADS", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    body_room_wait_eager_uploads: bool,
    /// Window for counting identical requests, in milliseconds. 0 disables duplicate blocking.
    #[arg(long, env = "MAGPIE_RUST_DUPLICATE_WINDOW_MS", default_value_t = 2_000)]
    duplicate_window_ms: u64,
    /// Identical requests allowed inside the duplicate window.
    #[arg(long, env = "MAGPIE_RUST_MAX_IDENTICAL_REQUESTS", default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..))]
    max_identical_requests: u32,
    /// Private directory shared with the optional companion. Missing gate file blocks requests.
    #[arg(long)]
    control_dir: Option<std::path::PathBuf>,
    /// Allow keyed writes to fail over only when every target shares deduplication.
    #[arg(long, env = "MAGPIE_RUST_SHARED_IDEMPOTENCY", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    shared_idempotency: bool,
    /// Explicitly allow group POST failover on 5xx, timeouts or disconnects before headers
    /// without an Idempotency-Key (may double-bill if the first upstream already processed it).
    #[arg(long, env = "MAGPIE_RUST_FAILOVER_ON_5XX", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    failover_on_5xx: bool,
    /// Upper bound on connection attempts per request.
    #[arg(long, env = "MAGPIE_RUST_MAX_ATTEMPTS", default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=10))]
    max_attempts: u32,
    /// Retries after an upstream connection failure. HTTP errors are never retried.
    #[arg(long, env = "MAGPIE_RUST_RETRIES", default_value_t = 0, value_parser = clap::value_parser!(u32).range(0..=9))]
    retries: u32,
    /// Seconds to wait for upstream response headers before returning 504 Gateway Timeout.
    #[arg(long, env = "MAGPIE_RUST_UPSTREAM_TIMEOUT_SECS", default_value_t = 120, value_parser = clap::value_parser!(u64).range(1..=3_600))]
    upstream_timeout_secs: u64,
    /// Maximum idle time in seconds between upstream events or chunks (1–3600).
    #[arg(long, env = "MAGPIE_RUST_STREAM_IDLE_SECS", default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..=3_600))]
    stream_idle_secs: u64,
    /// Independent API key used only when forwarding to an Anthropic upstream.
    #[arg(long, env = "MAGPIE_RUST_ANTHROPIC_API_KEY", hide_env_values = true)]
    anthropic_api_key: Option<String>,
    /// Independent API key used only when forwarding to an OpenAI upstream.
    #[arg(long, env = "MAGPIE_RUST_OPENAI_API_KEY", hide_env_values = true)]
    openai_api_key: Option<String>,
    /// TTL in seconds for local Responses API session chaining (`previous_response_id`, `conversation`).
    #[arg(long, env = "MAGPIE_RUST_SESSION_TTL_SECS", default_value_t = 3_600)]
    session_ttl_secs: u64,
    /// Maximum stored Responses sessions / conversations kept in memory (LRU eviction).
    #[arg(long, env = "MAGPIE_RUST_SESSION_MAX_ENTRIES", default_value_t = 1_024, value_parser = clap::value_parser!(u32).range(1..=65_536))]
    session_max_entries: u32,
    /// Maximum normalized input and output JSON bytes per locally stored turn.
    #[arg(long, env = "MAGPIE_RUST_SESSION_MAX_ENTRY_BYTES", default_value_t = sessions::DEFAULT_ENTRY_BYTES)]
    session_max_entry_bytes: usize,
    /// Total in-memory history budget across responses and conversations.
    #[arg(long, env = "MAGPIE_RUST_SESSION_MAX_BYTES", default_value_t = sessions::DEFAULT_TOTAL_BYTES)]
    session_max_bytes: usize,
    /// Persist local Responses sessions to disk (`responses-sessions.json` in config dir).
    #[arg(long, env = "MAGPIE_RUST_PERSIST_SESSIONS", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    persist_sessions: bool,
    /// Explicit file path for persisting local Responses sessions (implies persistence).
    #[arg(long, env = "MAGPIE_RUST_SESSION_STORE_PATH")]
    session_store_path: Option<std::path::PathBuf>,
    /// Enable in-memory privacy redaction (also controlled by `magpie-rust privacy on|off`).
    #[arg(long, env = "MAGPIE_RUST_PRIVACY", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    privacy: bool,
    /// Additional exact, case-sensitive secrets. Use the environment for sensitive values.
    #[arg(long = "privacy-literal", env = "MAGPIE_RUST_PRIVACY_LITERALS", value_delimiter = ',', hide_env_values = true, value_parser = privacy::parse_literal)]
    privacy_literals: Vec<String>,
    /// Enable LAN sharing authentication enforcement (also controlled by `magpie-rust share on|off`).
    #[arg(long, env = "MAGPIE_RUST_SHARE", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    share: bool,
    /// Additional exact trusted local proxy origins. Cross-site requests stay blocked.
    #[arg(long = "proxy-origin", env = "MAGPIE_RUST_PROXY_ORIGINS", value_delimiter = ',', value_parser = proxy_origin::parse_origin)]
    proxy_origins: Vec<String>,
    /// Require a valid caller key even for localhost (`127.0.0.1`) requests when LAN sharing is active.
    #[arg(long, env = "MAGPIE_RUST_REQUIRE_KEY_LOCAL", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    require_key_local: bool,
    /// Upstream HTTP/HTTPS proxy URL, `env` (use HTTPS_PROXY/HTTP_PROXY/ALL_PROXY/NO_PROXY),
    /// or `off` to connect directly (default: direct; loopback always bypasses proxy).
    #[arg(
        long,
        env = "MAGPIE_RUST_UPSTREAM_PROXY",
        value_parser = upstream_proxy::UpstreamProxy::parse,
        hide_env_values = true
    )]
    upstream_proxy: Option<upstream_proxy::UpstreamProxy>,
    /// Resume a passthrough SSE reply cut off after it started: ask the same provider
    /// once, then the next same-protocol group member, with the partial answer sent back.
    #[arg(long, env = "MAGPIE_RUST_STREAM_RESUME", action = clap::ArgAction::SetTrue, value_parser = parse_bool_flag)]
    stream_resume: bool,
    /// Move a group member to the back when its output speed stays below this many
    /// tokens per second. 0 (default) turns slow-member protection off.
    #[arg(long, env = "MAGPIE_RUST_SLOW_MEMBER_TPS", default_value_t = 0.0, value_parser = parse_tps)]
    slow_member_tps: f64,
    /// Seconds a member must stay below `--slow-member-tps` before it is moved back.
    #[arg(long, env = "MAGPIE_RUST_SLOW_MEMBER_SECS", default_value_t = 300, value_parser = clap::value_parser!(u64).range(0..=86_400))]
    slow_member_secs: u64,
    /// Seconds a slow member stays at the back before a probe request measures it again.
    #[arg(long, env = "MAGPIE_RUST_SLOW_MEMBER_COOLDOWN_SECS", default_value_t = 600, value_parser = clap::value_parser!(u64).range(1..=86_400))]
    slow_member_cooldown_secs: u64,
    /// Maximum upstream Retry-After in seconds for account cooldowns and client waits.
    #[arg(long, env = "MAGPIE_RUST_RETRY_AFTER_CAP_SECS", default_value_t = observability::DEFAULT_RETRY_AFTER_CAP_SECS, value_parser = clap::value_parser!(u64).range(1..=observability::MAX_COOLDOWN_SECS))]
    retry_after_cap_secs: u64,
}

fn parse_tps(raw: &str) -> Result<f64, String> {
    match raw.trim().parse::<f64>() {
        Ok(v) if v.is_finite() && (0.0..=100_000.0).contains(&v) => Ok(v),
        _ => Err("expected tokens per second between 0 and 100000".to_owned()),
    }
}

fn strip_windows_verbatim(path: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(rest) = raw.strip_prefix(r"\\?\")
            && !rest.starts_with("UNC\\")
        {
            return std::path::PathBuf::from(rest);
        }
    }
    path
}

/// Resolves a directory path physically (following OS symlink semantics for `..`
/// such as `H/a/..` where `a -> b/nested` resolves to `H/b` rather than `H`).
/// Canonicalizes the deepest existing prefix and re-appends any non-existing tail.
fn resolve_physical_dir_path(raw: &std::path::Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf};

    let has_rel_comp = raw
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir));
    if raw.is_absolute() && !has_rel_comp {
        return raw.to_path_buf();
    }

    let abs = if raw.is_absolute() {
        raw.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(raw)
    } else {
        return raw.to_path_buf();
    };

    if let Ok(canon) = std::fs::canonicalize(&abs) {
        return strip_windows_verbatim(canon);
    }

    let mut cur = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        } else {
            break;
        }
        cur = parent;
        if let Ok(canon) = std::fs::canonicalize(cur) {
            let mut out = strip_windows_verbatim(canon);
            for part in tail.into_iter().rev() {
                let p = std::path::Path::new(&part);
                if p.components().all(|c| matches!(c, Component::CurDir)) {
                    continue;
                }
                out.push(part);
            }
            return out;
        }
    }

    // Fallback when no existing prefix can be canonicalized: clean only `.` segments
    // without lexically popping `..` across potential symlinks.
    let mut out = PathBuf::new();
    for comp in abs.components() {
        if !matches!(comp, Component::CurDir) {
            out.push(comp.as_os_str());
        }
    }
    out
}

/// Normalizes a relative (or `.`/`..`-containing) `MAGPIE_RUST_CONFIG` path to an
/// absolute path while preserving symlink detection on the final lease directory.
fn normalize_config_path_env(raw: &std::path::Path) -> std::path::PathBuf {
    use std::path::Component;

    let has_rel_comp = raw
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir));
    if raw.is_absolute() && !has_rel_comp {
        return raw.to_path_buf();
    }
    // Only normalize when the final segment is a normal file name (never `.` or `..`).
    let Some(Component::Normal(file_name)) = raw.components().next_back() else {
        return raw.to_path_buf();
    };
    let raw_parent = match raw.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    let abs_parent = if raw_parent.is_absolute() {
        raw_parent.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(raw_parent)
    } else {
        return raw.to_path_buf();
    };

    // If the final parent component is NOT `..` and is itself a symlink directory
    // (e.g. `link-dir/custom.env`), keep that symlink segment intact so lease
    // validation still refuses symlinked lease directories.
    let parent_ends_in_dotdot = matches!(
        raw_parent.components().next_back(),
        Some(Component::ParentDir)
    );
    if !parent_ends_in_dotdot
        && std::fs::symlink_metadata(&abs_parent).is_ok_and(|m| m.file_type().is_symlink())
        && let Some(dir_name) = abs_parent.file_name()
        && let Some(grand) = abs_parent.parent()
    {
        return resolve_physical_dir_path(grand)
            .join(dir_name)
            .join(file_name);
    }

    resolve_physical_dir_path(&abs_parent).join(file_name)
}

fn normalize_home_path(raw: &std::path::Path) -> std::path::PathBuf {
    resolve_physical_dir_path(raw)
}

fn parse_bool_flag(raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err("expected one of: true, false, 1, 0, yes, no".to_owned()),
    }
}

fn upstream_url(input: &str) -> Result<Url, String> {
    let url = Url::parse(input).map_err(|err| err.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "expected an http:// or https:// base URL such as http://127.0.0.1:8080, without credentials, query, or fragment"
                .into(),
        );
    }
    if url.path().trim_end_matches('/').ends_with("/v1") {
        return Err(format!(
            "drop the trailing /v1: clients already send /v1/... paths, so use {}",
            url.as_str().trim_end_matches('/').trim_end_matches("/v1")
        ));
    }
    Ok(url)
}

#[derive(Default)]
struct DuplicateTracker {
    entries: HashMap<[u8; 32], (Instant, u32)>,
    order: VecDeque<([u8; 32], Instant)>,
}

impl DuplicateTracker {
    const CAPACITY: usize = 4096;

    fn check(
        &mut self,
        key: [u8; 32],
        now: Instant,
        window: Duration,
        limit: u32,
    ) -> Result<(), task::Rejection> {
        while let Some(&(oldest_key, first_seen)) = self.order.front() {
            if now.saturating_duration_since(first_seen) < window {
                break;
            }
            self.order.pop_front();
            if let Some(&(entry_first, _)) = self.entries.get(&oldest_key)
                && entry_first == first_seen
            {
                self.entries.remove(&oldest_key);
            }
        }
        if let Some((_, seen)) = self.entries.get_mut(&key) {
            if *seen >= limit {
                return Err((
                    "duplicate_request",
                    u64::from(*seen) + 1,
                    u64::from(limit),
                    "requests",
                ));
            }
            *seen += 1;
            return Ok(());
        }
        while self.entries.len() >= Self::CAPACITY {
            let Some((oldest_key, first_seen)) = self.order.pop_front() else {
                self.entries.clear();
                break;
            };
            if let Some(&(entry_first, _)) = self.entries.get(&oldest_key)
                && entry_first == first_seen
            {
                self.entries.remove(&oldest_key);
            }
        }
        self.entries.insert(key, (now, 1));
        self.order.push_back((key, now));
        Ok(())
    }

    fn release(&mut self, key: [u8; 32]) {
        if let Some((_, seen)) = self.entries.get_mut(&key) {
            *seen = seen.saturating_sub(1);
        }
    }
}

// Small turns bypass admission even with a reduced per-upload limit.
// Keep the 64 MiB floor independent of that limit, with room for two
// maximum uploads when the operator explicitly allows larger requests.
const BODY_ROOM_FREE: u64 = 1 << 20;
/// Largest accepted --max-request-bytes.
const MAX_REQUEST_BYTES_CEILING: u64 = 64 << 20;
fn body_room_bytes(limit: u64) -> u64 {
    (2 * limit).max(64 << 20)
}

// Waiters have not read or decoded their bodies, but still hold a connection.
const BODY_ROOM_MAX_WAITERS: usize = 8;
/// How often a waiting client's socket is looked at for a FIN or RST.
const BODY_ROOM_PEER_CHECK: Duration = Duration::from_millis(50);

enum RoomWait {
    Taken(tokio::sync::OwnedSemaphorePermit),
    /// Waited `wait`, or saw body bytes it may not wait behind.
    NoRoom,
    ClientGone,
    ShuttingDown,
}

/// Waits up to `wait` for `bytes` of `room`. With `peer`, the client's socket
/// is checked every `BODY_ROOM_PEER_CHECK`: a FIN or RST ends the wait and so
/// frees its place in the queue for the ones behind it. Bytes on the socket
/// hide a later FIN or RST; the wait then goes on only if `blind_ok`.
async fn wait_for_body_room(
    room: &Arc<tokio::sync::Semaphore>,
    bytes: u32,
    wait: Duration,
    mut peer: Option<&http_server::PeerSocket>,
    blind_ok: bool,
    shutdown: &tokio_util::sync::CancellationToken,
) -> RoomWait {
    let deadline = tokio::time::sleep(wait);
    let acquire = room.clone().acquire_many_owned(bytes);
    tokio::pin!(deadline, acquire);
    let mut check = tokio::time::interval(BODY_ROOM_PEER_CHECK);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            biased;
            () = shutdown.cancelled() => return RoomWait::ShuttingDown,
            permit = &mut acquire => {
                return permit.map_or(RoomWait::NoRoom, RoomWait::Taken);
            }
            () = &mut deadline => return RoomWait::NoRoom,
            _ = check.tick(), if peer.is_some() => {
                match peer.map(http_server::PeerSocket::state) {
                    Some(http_server::PeerState::Gone) => return RoomWait::ClientGone,
                    Some(http_server::PeerState::Unknown) if !blind_ok => return RoomWait::NoRoom,
                    Some(http_server::PeerState::Unknown) => peer = None,
                    _ => {}
                }
            }
        }
    }
}

struct Gateway {
    plugins: plugin::Direct,
    body_room: Arc<tokio::sync::Semaphore>,
    body_room_waiters: tokio::sync::Semaphore,
    decoders: request_encoding::Decoders,
    kimi_roles: Option<kimi_desktop::Roles>,
    shutdown: tokio_util::sync::CancellationToken,
    middleware: Option<plugin::gateway::Binding>,
    guard: Option<block_patterns::Guard>,
    gate: Option<tokio::sync::watch::Receiver<gate::Gate>>,
    config: Config,
    listen: SocketAddr,
    started: Instant,
    client: reqwest::Client,
    upstream_proxy: upstream_proxy::UpstreamProxy,
    tasks: Arc<task::Ledger>,
    caller_reservations: Arc<CallerReservations>,
    recent: Mutex<DuplicateTracker>,
    requests: Arc<status::Recent>,
    in_flight: Arc<status::InFlightTracker>,
    rate_limits: Arc<observability::RateLimitStore>,
    cooldowns: Arc<observability::CooldownStore>,
    slow: Arc<slow::Store>,
    classifier_failures: ClassifierFailures,
    health: status::Health,
    history: Mutex<routes::History>,
    registry: Arc<registry::RegistryStore>,
    oauth: Arc<oauth::OAuthManager>,
    usage_ledger: Arc<ledger::UsageLedger>,
    sessions: Arc<sessions::SessionStore>,
    privacy: Arc<privacy::PrivacyVault>,
    local_control_token_hash: [u8; 32],
    provider_test_lock: tokio::sync::Mutex<()>,
}

impl Gateway {
    pub fn privacy_enabled(&self, reg: &registry::Registry) -> bool {
        self.config.privacy || reg.privacy_enabled
    }

    pub fn share_enabled(&self, reg: &registry::Registry) -> bool {
        self.config.share || reg.share.enabled || !self.listen.ip().is_loopback()
    }

    pub fn require_key_local(&self, reg: &registry::Registry) -> bool {
        self.config.require_key_local || reg.share.require_key_local
    }
}

pub fn run_cli(bin_name: &'static str) -> ExitCode {
    // Migrate legacy environment variables before reading any settings.
    // SAFETY: runs before any runtime or worker threads exist. `main` may run
    // this on a larger-stack thread while the original thread only waits in
    // `join`, so nothing else reads or writes the environment concurrently.
    unsafe { legacy::migrate_env_vars() };
    // Resolve the isolation root before reading any settings.
    let mut args = std::env::args_os().skip(1);
    let mut home = std::env::var_os("MAGPIE_RUST_HOME").filter(|v| !v.is_empty());
    let mut subcommand = None;
    let mut provider_subcommand = None;
    let mut preview = false;
    let mut has_listen_arg = false;
    let mut has_upstream_proxy_arg = false;
    while let Some(arg) = args.next() {
        if subcommand.as_deref() == Some(std::ffi::OsStr::new("mcp")) && arg == "--" {
            break;
        }
        if arg == "--home" {
            let Some(path) = args.next() else {
                return fatal(bin_name, "missing --home directory");
            };
            home = Some(path);
        } else if let Some(value) = arg.to_str().and_then(|v| v.strip_prefix("--home=")) {
            home = Some(value.into());
        } else if arg == "--preview" {
            preview = true;
        } else if arg == "--upstream-proxy"
            || arg
                .to_str()
                .is_some_and(|v| v.starts_with("--upstream-proxy="))
        {
            has_upstream_proxy_arg = true;
        } else if arg == "--listen" || arg.to_str().is_some_and(|v| v.starts_with("--listen=")) {
            has_listen_arg = true;
        } else if subcommand.is_none() {
            subcommand = Some(arg);
        } else if subcommand.as_deref() == Some(std::ffi::OsStr::new("provider"))
            && provider_subcommand.is_none()
        {
            provider_subcommand = Some(arg);
        }
    }
    let cmd = subcommand.as_deref().and_then(|s| s.to_str());
    let probe = provider_subcommand.as_deref() == Some(std::ffi::OsStr::new("test"));
    if let Some(home) = home {
        if home.is_empty() {
            return fatal(bin_name, "empty --home");
        }
        let home_path = normalize_home_path(&std::path::PathBuf::from(&home));
        let cfg_base = home_path.join(".config");
        if !probe
            && !matches!(
                cmd,
                Some("plugin" | "agent" | "mcp" | "mcp-client" | "reset" | "rewire")
            )
        {
            legacy::migrate_config_dir(&cfg_base);
        }
        let cfg = paths::config_path_in_config_dir(&cfg_base);
        // SAFETY: this runs before creating threads, as below.
        unsafe {
            std::env::set_var("MAGPIE_RUST_HOME", &home_path);
            std::env::set_var("MAGPIE_RUST_CONFIG", &cfg);
        }
    } else {
        if let Some(raw_cfg) = std::env::var_os("MAGPIE_RUST_CONFIG").filter(|v| !v.is_empty()) {
            let normalized = normalize_config_path_env(&std::path::PathBuf::from(&raw_cfg));
            if normalized.as_os_str() != raw_cfg.as_os_str() {
                // SAFETY: this runs before creating threads, as below.
                unsafe {
                    std::env::set_var("MAGPIE_RUST_CONFIG", &normalized);
                }
            }
        }
        if !probe
            && !matches!(
                cmd,
                Some("plugin" | "agent" | "mcp" | "mcp-client" | "reset" | "rewire")
            )
        {
            legacy::migrate_default_config_dir();
        }
    }
    let explicit_env_listen = std::env::var_os("MAGPIE_RUST_LISTEN").is_some_and(|v| !v.is_empty());
    clients::set_explicit_listen_env(explicit_env_listen);
    let explicit_env_upstream_proxy = std::env::var_os(upstream_proxy::ENV_VAR).is_some();
    let persist_upstream_proxy = has_upstream_proxy_arg || explicit_env_upstream_proxy;
    let replace = cmd == Some("configure") || (cmd == Some("doctor") && preview);
    let config = if matches!(
        cmd,
        Some(
            "configure"
                | "disconnect"
                | "reset"
                | "rewire"
                | "down"
                | "service"
                | "update"
                | "upgrade"
                | "import-magpie"
                | "auth"
                | "plugin"
                | "agent"
                | "mcp"
                | "mcp-client"
                | "guard"
        )
    ) {
        None
    } else {
        match setup::load() {
            Ok(config) => config,
            Err(_) if probe => {
                return fatal(bin_name, "cannot load connection test settings");
            }
            Err(err) => return fatal(bin_name, &err),
        }
    };
    if replace {
        // SAFETY: no runtime or threads exist at this point.
        unsafe {
            for key in setup::ROUTE_KEYS
                .iter()
                .chain(legacy::LEGACY_ROUTE_KEYS.iter())
            {
                std::env::remove_var(key);
            }
        }
    }
    let config_file = config.map(|(path, settings)| {
        for (key, value) in settings {
            if replace && setup::ROUTE_KEYS.contains(&key.as_str()) {
                continue;
            }
            let canonical = setup::canonical_key(&key);
            // SAFETY: no other threads exist yet; the runtime starts below.
            unsafe { std::env::set_var(canonical, value) };
        }
        path
    });
    // If LAN sharing is configured in magpie.json and --listen / MAGPIE_RUST_LISTEN wasn't set,
    // default `serve` to the configured share listen address (e.g. 0.0.0.0:8787).
    if cmd == Some("serve")
        && !has_listen_arg
        && std::env::var_os("MAGPIE_RUST_LISTEN").is_none()
        && let Ok(reg) = registry::load()
        && reg.share.enabled
        && let Some(listen) = reg.share.listen
    {
        // SAFETY: no other threads exist yet.
        unsafe { std::env::set_var("MAGPIE_RUST_LISTEN", listen) };
    }
    // Inherit persisted upstream proxy from magpie.json when neither CLI flag nor env/config set it.
    if matches!(cmd, Some("serve" | "up" | "doctor"))
        && !has_upstream_proxy_arg
        && std::env::var_os(upstream_proxy::ENV_VAR).is_none()
        && let Ok(reg) = registry::load()
        && let Some(saved_proxy) = reg.upstream_proxy
    {
        // SAFETY: no other threads exist yet.
        unsafe { std::env::set_var(upstream_proxy::ENV_VAR, saved_proxy) };
    }
    let matches = match Cli::command()
        .name(bin_name)
        .bin_name(bin_name)
        .try_get_matches()
    {
        Ok(matches) => matches,
        Err(err) => err.exit(),
    };
    let mut cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(err) => err.exit(),
    };
    cli.home = cli.home.map(|h| normalize_home_path(&h));
    if let Command::Serve(config) = &mut cli.command
        && config.upstream.is_none()
    {
        let reg = match registry::load() {
            Ok(reg) => reg,
            Err(err) => return fatal(bin_name, &err),
        };
        if let Some(provider) = reg.primary_provider() {
            match upstream_url(&provider.base_url) {
                Ok(url) => config.registry_probe = Some(url),
                Err(err) => return fatal(bin_name, &err),
            }
        }
        if config.registry_probe.is_none() && reg.plugin_routes.is_empty() && !plugin::available() {
            let place = setup::config_path().map_or_else(
                || "a config file".to_owned(),
                |path| path.display().to_string(),
            );
            return fatal(
                bin_name,
                &format!(
                    "no upstream configured. Run `{bin_name} setup` for interactive onboarding, \
                     or `{bin_name} provider add <name> ...`, \
                     or `{bin_name} init --upstream <URL>` to write {place}, \
                     or pass --upstream <URL>, or set MAGPIE_RUST_UPSTREAM."
                ),
            );
        }
    }
    let done = |r: Result<(), String>| match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fatal(bin_name, &e),
    };
    match cli.command {
        Command::Setup(args) => {
            let interactive = !args.yes;
            let code = done(wizard::run(args, cli.home));
            if code == ExitCode::SUCCESS && interactive {
                update::maybe_notify_cli_stderr();
            }
            code
        }
        Command::ImportMagpie(args) => done(import::run(args, cli.home)),
        Command::Agent(args) => done(plugin::agent::run(args, cli.home)),
        Command::Plugin(args) => plugin::run(args, cli.home),
        Command::Mcp(args) => done(mcp::run(args)),
        Command::McpClient(args) => done(mcp_client::run(args, cli.home)),
        Command::Auth { command } => done(oauth::run_auth(command, cli.home)),
        Command::Up {
            listen,
            upstream_proxy,
        } => {
            let code = done(
                background::run(
                    Command::Up {
                        listen,
                        upstream_proxy,
                    },
                    cli.home,
                    persist_upstream_proxy,
                )
                .map_err(|e| e.to_string()),
            );
            if code == ExitCode::SUCCESS {
                update::maybe_notify_cli_stderr();
            }
            code
        }
        Command::Down => {
            if service::installed() {
                eprintln!(
                    "A user service is installed and may restart the gateway. Run `magpie-rust service uninstall` to disable it."
                );
            }
            done(background::run(Command::Down, cli.home, false).map_err(|e| e.to_string()))
        }
        Command::Service { command } => done(service::run(command)),
        Command::Status { json, offline } => {
            let code = done(
                background::run(Command::Status { json, offline }, cli.home, false)
                    .map_err(|e| e.to_string()),
            );
            if code == ExitCode::SUCCESS && !json && !offline {
                update::maybe_notify_cli_stderr();
            }
            code
        }
        Command::Connect(c) => {
            paths::write_stderr_line(format_args!(
                "Tip: use `{bin_name} <claude|codex|opencode|gemini> <target>` or `{bin_name} setup` instead of `connect`."
            ));
            let json = c.json;
            done(clients::run(cli.home, Some((c, true)), false, json, false))
        }
        Command::Reset {
            client,
            dry_run,
            json,
        } => {
            let c = clients::Client {
                client,
                json,
                listen: None,
            };
            done(clients::run(
                cli.home,
                Some((c, false)),
                false,
                json,
                dry_run,
            ))
        }
        Command::Rewire(args) => done(clients::rewire(cli.home, args)),
        Command::Disconnect(c) => {
            let json = c.json;
            done(clients::run(cli.home, Some((c, false)), false, json, false))
        }
        Command::Doctor {
            clients_only,
            json,
            offline,
            preview,
            upstream,
            routes,
        } => {
            if let Some(url) = upstream {
                // SAFETY: the CLI has not started the runtime yet.
                unsafe {
                    std::env::set_var("MAGPIE_RUST_UPSTREAM", url.as_str());
                    for (key, value) in setup::parse(&routes.settings()).expect("validated routes")
                    {
                        std::env::set_var(setup::canonical_key(&key), value);
                    }
                }
            }
            let code = match clients::run_doctor(cli.home, clients_only, json, preview) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(e) => fatal(bin_name, &e),
            };
            if code == ExitCode::SUCCESS && !json && !clients_only && !offline {
                update::maybe_notify_cli_stderr();
            }
            code
        }
        Command::Configure { upstream, routes } => {
            paths::write_stderr_line(format_args!(
                "Tip: use `{bin_name} provider add` and `{bin_name} group add` (or `{bin_name} setup`) instead of `configure`."
            ));
            done(setup::configure(upstream, routes))
        }
        Command::Init(args) => {
            paths::write_stderr_line(format_args!(
                "Tip: use `{bin_name} setup` (interactive) or `{bin_name} provider add` instead of `init`."
            ));
            match setup::init(args) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => fatal(bin_name, &err),
            }
        }
        Command::Provider { command } => done(registry::run_provider(command)),
        Command::Group { command } => done(registry::run_group(command)),
        Command::Use(args) => done(registry::run_use(args, cli.home)),
        Command::Save(args) => done(registry::run_save(args, cli.home)),
        Command::Claude(args) => done(registry::run_agent_shortcut("claude", args, cli.home)),
        Command::Codex(args) => done(registry::run_agent_shortcut("codex", args, cli.home)),
        Command::Opencode(args) => done(registry::run_agent_shortcut("opencode", args, cli.home)),
        Command::Gemini(args) => done(registry::run_agent_shortcut("gemini", args, cli.home)),
        Command::Profile { command } => {
            paths::write_stderr_line(format_args!(
                "Tip: use `{bin_name} save <name>` and `{bin_name} use <name>` as shortcuts for `profile`."
            ));
            done(registry::run_profile(command, cli.home))
        }
        Command::Privacy { command } => done(registry::run_privacy(command)),
        Command::Guard { command } => done(block_patterns::run(command)),
        Command::Price { command } => done(pricing::run_price(command)),
        Command::Share { command } => done(share::run_share(command)),
        Command::Key { command } => done(share::run_key(command)),
        Command::Quota(args) => {
            let silent_notify =
                args.json || args.reset || args.offline || args.watch || args.export.is_some();
            let code = done(ledger::run_quota(args));
            if code == ExitCode::SUCCESS && !silent_notify {
                update::maybe_notify_cli_stderr();
            }
            code
        }
        Command::Tail(args) => done(status::run_tail(args)),
        Command::Update(args) => done(update::run(args)),
        Command::Serve(config) => {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            match runtime.block_on(serve(*config, config_file)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(err) => fatal(bin_name, &err.to_string()),
            }
        }
    }
}

fn fatal(bin_name: &str, message: &str) -> ExitCode {
    paths::write_stderr_line(format_args!("{bin_name}: {message}"));
    ExitCode::FAILURE
}

async fn serve(
    mut config: Config,
    config_file: Option<std::path::PathBuf>,
) -> Result<(), Box<dyn Error>> {
    // Reject invalid/mismatched/symlinked MAGPIE_RUST_BACKGROUND_LEASE before any side effects.
    background::validate_lease_env()?;
    let kimi_roles = kimi_desktop::Roles::load().map_err(|_| {
        "Invalid MAGPIE_RUST_KIMI_ROLES. Expected a primary and optionally a secondary model binding."
    })?;
    let guard = block_patterns::load()?;
    let middleware = plugin::gateway::Binding::start(&config).await?;
    let registry_path = registry::registry_path();
    let registry = Arc::new(registry::RegistryStore::open(registry_path.clone())?);
    let initial = registry.snapshot();
    plugin::validate_listener(&initial, config.listen)?;
    config.renew_idle.sort();
    config.renew_idle.dedup();
    for name in &config.renew_idle {
        if !initial.providers.get(name).is_some_and(|provider| {
            provider.enabled
                && provider.auth == registry::AuthMode::Oauth
                && provider
                    .oauth
                    .as_ref()
                    .is_some_and(|c| c.has_refresh_token() && c.effective_expires_at().is_some())
        }) {
            return Err("--renew-idle needs an enabled OAuth provider with a known expiry and refresh token. Check auth status.".into());
        }
    }
    if !config.renew_idle.is_empty() {
        let path = registry_path
            .as_deref()
            .ok_or("Idle renewal needs a writable registry")?;
        paths::preflight_atomic_write(path).map_err(|err| paths::display_io_error(&err, path))?;
    }
    if config.diagnostic_upstream().is_none()
        && initial.plugin_routes.is_empty()
        && !plugin::available()
    {
        return Err("no upstream configured. Run magpie-rust setup or add a provider.".into());
    }
    let oauth = Arc::new(oauth::OAuthManager::new(registry_path));
    let mut _managed = background::running_lock()?;
    let ledger_dir = ledger::ledger_dir();
    let _profile_lock = ledger::lock_probe_profile(ledger_dir.as_deref(), false)
        .map_err(|_| "provider connection test is active or the profile lock is unavailable")?;
    let usage_ledger = Arc::new(ledger::UsageLedger::try_open(ledger_dir)?);
    let listener = match tokio::net::TcpListener::bind(config.listen).await {
        Ok(listener) => listener,
        Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
            return Err(background::port_conflict(
                config.listen,
                background::ListenCommand::for_serve(),
            )
            .await
            .into());
        }
        Err(err) => {
            return Err(format!(
                "cannot listen on {}: {err}. Run `magpie-rust doctor`, or {}.",
                config.listen,
                background::listen_suggestion(
                    config.listen,
                    background::ListenCommand::for_serve()
                )
            )
            .into());
        }
    };
    let upstream_proxy = config.upstream_proxy.clone().unwrap_or_default();
    let client = upstream_proxy
        .apply_to_builder(
            reqwest::Client::builder()
                .user_agent(crate::GATEWAY_UA)
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(10)),
        )
        .build()?;
    let address = listener.local_addr()?;
    background::claim_lease()?;
    let random_token = share::generate_caller_key();
    let online_provider_test = cfg!(unix) && address.ip().is_loopback() && random_token.is_ok();
    let local_control_token = random_token
        .unwrap_or_else(|_| format!("lcl_{}_{}", std::process::id(), share::now_unix_ms()));
    let local_control_token_hash = share::hash_key(&local_control_token);
    let live_endpoint = ledger::LiveEndpointGuard::register(
        ledger::ledger_dir(),
        address,
        &local_control_token,
        online_provider_test,
    );
    let persist_path = config.session_store_path.clone().or_else(|| {
        config
            .persist_sessions
            .then(|| ledger::ledger_dir().map(|d| d.join("responses-sessions.json")))
            .flatten()
    });
    let sessions = Arc::new(sessions::SessionStore::open(sessions::SessionConfig {
        ttl: Duration::from_secs(config.session_ttl_secs),
        max_entries: config.session_max_entries as usize,
        max_entry_bytes: config.session_max_entry_bytes,
        max_bytes: config.session_max_bytes,
        persist_path,
    }));
    let state = Arc::new(Gateway {
        plugins: plugin::Direct::default(),
        body_room: Arc::new(tokio::sync::Semaphore::new(
            body_room_bytes(config.max_request_bytes) as usize,
        )),
        body_room_waiters: tokio::sync::Semaphore::new(BODY_ROOM_MAX_WAITERS),
        decoders: request_encoding::Decoders::new(config.max_request_bytes as usize),
        kimi_roles,
        shutdown: tokio_util::sync::CancellationToken::new(),
        middleware,
        guard,
        gate: config.control_dir.as_deref().map(gate::watch),
        health: Default::default(),
        classifier_failures: Default::default(),
        privacy: Arc::new(privacy::PrivacyVault::with_literals(std::mem::take(
            &mut config.privacy_literals,
        ))),
        slow: Arc::new(slow::Store::new(slow::Settings {
            tps: config.slow_member_tps,
            sustain: Duration::from_secs(config.slow_member_secs),
            cooldown: Duration::from_secs(config.slow_member_cooldown_secs),
        })),
        listen: address,
        started: Instant::now(),
        client,
        upstream_proxy: upstream_proxy.clone(),
        tasks: Arc::default(),
        caller_reservations: Arc::default(),
        recent: Mutex::new(DuplicateTracker::default()),
        requests: Arc::new(status::Recent::default()),
        in_flight: Arc::new(status::InFlightTracker::default()),
        rate_limits: Arc::new(observability::RateLimitStore::default()),
        cooldowns: Arc::new(observability::CooldownStore::new(
            config.retry_after_cap_secs,
        )),
        config,
        history: Mutex::default(),
        registry,
        oauth,
        usage_ledger,
        sessions,
        local_control_token_hash,
        provider_test_lock: tokio::sync::Mutex::new(()),
    });
    paths::write_stderr_line(json!({
        "event": "listening",
        "address": address,
        "upstream": state.config.diagnostic_upstream().map(|url| url.origin().ascii_serialization()),
        "upstream_proxy": state.upstream_proxy.redacted_display(),
        "config_file": config_file,
        "message": format!(
            "Magpie-Rust is listening on http://{address}. Point clients at http://{address}."
        ),
    }));
    state
        .health
        .demand(&state, &state.registry.snapshot(), false);
    let renewal = if state.config.renew_idle.is_empty() {
        None
    } else {
        let (stop, rx) = tokio::sync::oneshot::channel();
        Some((stop, tokio::spawn(oauth::renew_idle(state.clone(), rx))))
    };
    let shutdown_ledger = Arc::clone(&state.usage_ledger);
    let shutdown = state.shutdown.clone();
    let app = Router::new()
        .route("/healthz", get(|| async { "ok\n" }))
        // Eta checks this protocol identifier before requesting the catalog.
        .route("/api/hello", get(|| async {
            axum::Json(json!({"name":"magpie","implementation":"magpie-rust","version":env!("CARGO_PKG_VERSION")}))
        }))
        .route(legacy::LEGACY_STATUS_ROUTE, get(status::handler))
        .route("/api/status", get(status::handler))
        .route("/api/quota", get(status::quota_handler))
        .route("/api/recent", get(status::recent_handler))
        .route("/api/events", get(status::events_handler))
        .route("/dashboard", get(status::dashboard_handler))
        .route("/favicon.ico", get(|| async { StatusCode::NO_CONTENT }))
        .fallback(logged_proxy);
    let app = if online_provider_test && live_endpoint.supports_online_test() {
        app.route(
            provider_test::PATH,
            axum::routing::post(provider_test::handler),
        )
    } else {
        app
    };
    let app = app.with_state(Arc::clone(&state));
    let result = http_server::serve(listener, app, async move {
        background::shutdown().await;
        shutdown.cancel();
    })
    .await;
    if let Some((stop, task)) = renewal {
        let _ = stop.send(());
        // Do not drop a token rotation between exchange and persistence.
        let _ = task.await;
    }
    // A disconnected local client may have left a billable probe in progress.
    let _probe = state.provider_test_lock.lock().await;
    let shutdown_outcome = shutdown_ledger.shutdown();
    drop(live_endpoint);
    background::record_shutdown_result(_managed.as_mut(), &shutdown_outcome);
    drop(_managed);
    shutdown_outcome.check_shutdown()?;
    result?;
    Ok(())
}

const RESPONSES_COMPACT: &str = "/v1/responses/compact";

fn public_path(path: &str) -> &str {
    let stripped = strip_agent_prefix(path).1;
    match stripped {
        "/v1/messages"
        | "/v1/messages/count_tokens"
        | "/bridge/v1/messages"
        | "/bridge/v1/chat/completions"
        | "/bridge/v1/responses"
        | "/v1/chat/completions"
        | "/v1/responses"
        | RESPONSES_COMPACT
        | "/v1/embeddings"
        | "/v1/models" => stripped,
        p if gemini::parse_route(p).is_some() => "/v1beta/models:generateContent",
        _ => "/other",
    }
}

/// Strips optional `/agent/<name>` path prefix (e.g. `/agent/claude/v1/messages`).
fn split_agent_path(path: &str) -> (Option<&str>, &str) {
    if let Some(rest) = path.strip_prefix("/agent/")
        && let Some((agent, _)) = rest.split_once('/')
        && !agent.is_empty()
    {
        return (Some(agent), &rest[agent.len()..]);
    }
    (None, path)
}

fn strip_agent_prefix(path: &str) -> (Option<&str>, &str) {
    let (agent, route) = split_agent_path(path);
    if agent.is_some() && (route.starts_with("/v1/") || gemini::parse_route(route).is_some()) {
        (agent, route)
    } else {
        (None, path)
    }
}

// Only inference operations have a model that can authorize the request.
// Resource operations must never inherit permission from a JSON body.
fn restricted_route_model<'a>(method: &Method, route: &'a str) -> Result<Option<&'a str>, ()> {
    if *method != Method::POST {
        return Err(());
    }
    if matches!(
        route,
        "/v1/messages"
            | "/v1/messages/count_tokens"
            | "/v1/chat/completions"
            | "/v1/completions"
            | "/v1/complete"
            | "/v1/responses"
            | RESPONSES_COMPACT
            | "/v1/embeddings"
            | "/v1/images/generations"
            | "/v1/audio/speech"
            | "/v1/moderations"
            | "/bridge/v1/messages"
            | "/bridge/v1/chat/completions"
            | "/bridge/v1/responses"
    ) {
        return Ok(None);
    }
    let (model, operation) = route
        .strip_prefix("/v1beta/models/")
        .and_then(|tail| tail.split_once(':'))
        .ok_or(())?;
    if !matches!(
        operation,
        "generateContent" | "streamGenerateContent" | "countTokens"
    ) || model.is_empty()
        || model == "."
        || model.contains("..")
        || !model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(());
    }
    Ok(Some(model))
}

fn log(route: &str, status: StatusCode, estimate: u64, attempts: u32, reason: Option<&str>) {
    #[derive(serde::Serialize)]
    struct RequestLog<'a> {
        event: &'static str,
        time_unix_ms: u128,
        route: &'a str,
        status: u16,
        estimate_bytes: u64,
        attempts: u32,
        reason: Option<&'a str>,
    }
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    paths::write_stderr_json(&RequestLog {
        event: "request",
        time_unix_ms: time.as_millis(),
        route: public_path(route),
        status: status.as_u16(),
        estimate_bytes: estimate,
        attempts,
        reason,
    });
}

/// Status for requests the gateway itself refuses (budgets, duplicates, bad task IDs).
///
/// Claude Code, Codex, and OpenCode all print `error.message` for a 400 and
/// stop. With 429 they treat the refusal as an upstream rate limit: Codex hides
/// the message and OpenCode keeps retrying.
const REJECTED: StatusCode = StatusCode::BAD_REQUEST;

/// Explains a rejection in one sentence that tells the user what to change.
fn message(reason: &str, estimate: u64, limit: u64) -> String {
    let text = match reason {
        "kimi_roles_not_configured" => "Set MAGPIE_RUST_KIMI_ROLES before starting the gateway.".into(),
        "kimi_agent_mismatch" => "Use the same Kimi role in the URL and agent header.".into(),
        "kimi_model_unavailable" => "Select a visible model from this role’s /v1/models list.".into(),
        "kimi_role_model_mismatch" => "Use the model bound to this Kimi role.".into(),
        "unsupported_reasoning_effort" => "Choose a reasoning level advertised by this model.".into(),
        "unsupported_context_length" => "Use a budget within the model’s published context window.".into(),
        "context_length_exceeded" => "The estimated input exceeds this role’s context budget. Shorten the conversation.".into(),
        "context_count_unavailable" => "Cannot estimate this input. Check the text and tools or remove unsupported media.".into(),
        "request_bytes_exceeded" if limit >= MAX_REQUEST_BYTES_CEILING => format!(
            "request body is {estimate} bytes, over the per-request limit of {limit}, the largest magpie-rust allows; the provider was not asked. Compact the conversation (for example /compact) or start a new one."
        ),
        "request_bytes_exceeded" => format!(
            "request body is {estimate} bytes, over the per-request limit of {limit}; the provider was not asked. Compact the conversation, or restart magpie-rust with a larger --max-request-bytes (or MAGPIE_RUST_MAX_REQUEST_BYTES, at most {MAX_REQUEST_BYTES_CEILING})."
        ),
        "task_requests_exceeded" => format!(
            "this task already used its {limit} requests. Start a new X-Magpie-Task-Id, or restart magpie-rust with a larger --max-task-requests."
        ),
        "task_input_bytes_exceeded" => format!(
            "this task would reach {estimate} request-body bytes, over its limit of {limit}. Start a new X-Magpie-Task-Id, or restart magpie-rust with a larger --max-task-input-bytes."
        ),
        "duplicate_request" => format!(
            "identical request #{estimate} inside the duplicate window (limit {limit}). The client looks stuck in a retry loop. Change the prompt, wait for --duplicate-window-ms, or raise --max-identical-requests."
        ),
        "duplicate_tracker_capacity" => format!(
            "already tracking {limit} distinct recent requests. Wait for --duplicate-window-ms to pass, or set --duplicate-window-ms 0 to disable duplicate blocking."
        ),
        "task_tracker_capacity" => format!(
            "already tracking {limit} tasks. Restart magpie-rust to clear task budgets, or send requests without X-Magpie-Task-Id."
        ),
        "upstream_connect_failed" => format!(
            "could not connect to the upstream after {estimate} attempt(s). Check --upstream or run `magpie-rust doctor` to verify reachability."
        ),
        "upstream_proxy_unreachable" => format!(
            "could not connect to the configured upstream proxy after {estimate} attempt(s). Check --upstream-proxy (or MAGPIE_RUST_UPSTREAM_PROXY) and verify the proxy is running."
        ),
        "header_timeout" => format!(
            "upstream did not send response headers within {limit}s (504 Gateway Timeout). Request was not replayed to avoid duplicate billing; retry or raise --upstream-timeout-secs (MAGPIE_RUST_UPSTREAM_TIMEOUT_SECS)."
        ),
        "invalid_upstream_json" => "the upstream returned a truncated or invalid JSON response body (502 Bad Gateway).".to_owned(),
        "middleware_unsupported_request" => "middleware requires uncompressed Chat Completions with unique JSON keys. Use stream:true only with the event hook.".to_owned(),
        "middleware_unsupported_route" => "middleware requires direct Chat Completions without a query, named routing or privacy mode.".to_owned(),
        "middleware_rejected" => "the approved middleware rejected this request.".to_owned(),
        "middleware_failed" => "middleware approval, execution or output validation failed. Check the enabled digest and hook. An upstream response may already have been billed.".to_owned(),
        "middleware_timeout" => "middleware exceeded its one-second worker timeout. An upstream response may already have been billed.".to_owned(),
        "upstream_body_error" => "the upstream connection closed before the full response body arrived (502 Bad Gateway).".to_owned(),
        "upstream_body_timeout" => "the upstream stalled while sending the response body (502 Bad Gateway).".to_owned(),
        "upstream_decompression_budget_exceeded" => "the gateway response decoding budget is exhausted (502 Bad Gateway).".to_owned(),
        "upstream_json_too_large" => "the upstream JSON response exceeded the maximum inspectable size (502 Bad Gateway).".to_owned(),
        "plugin_redirect" => "the plugin gateway returned an HTTP redirect, which Magpie-Rust refuses (502 Bad Gateway).".to_owned(),
        "invalid_bridge_json" => "the upstream returned a JSON response that could not be translated for this protocol (502 Bad Gateway).".to_owned(),
        "all_accounts_in_cooldown" => "all eligible accounts are cooling down; retry after Retry-After.".to_owned(),
        "upstream_disconnected_before_headers" => "the upstream disconnected before response headers arrived. It may have processed the request. Check its status before retrying.".to_owned(),
        "upstream_request_failed" => "the upstream request failed before a response arrived. Run `magpie-rust doctor` to check upstream status and URLs.".to_owned(),
        "unsupported_request_encoding" => "expected one Content-Encoding of identity, gzip, x-gzip or zstd.".to_owned(),
        "invalid_request_gzip" => "expected a complete gzip stream with valid checksums.".to_owned(),
        "invalid_request_zstd" => "expected one complete zstd frame with a window of at most 8 MiB.".to_owned(),
        "request_body_busy" => format!(
            "not enough room for this body in the gateway's {limit}-byte large-request budget; the provider was not asked. Retry after other large requests finish."
        ),
        "request_decoder_busy" => "request decompression is busy. Retry later.".to_owned(),
        "request_client_closed" => "the client closed the connection while its request waited for body room; nothing was read or forwarded.".to_owned(),
        "gateway_shutting_down" => "magpie-rust is shutting down; the provider was not asked. Retry once it is running again.".to_owned(),
        "request_body_error" => "the request body could not be read. Retry the request or check `magpie-rust status`.".to_owned(),
        "request_body_timeout" => format!(
            "the client stopped sending the request body for {limit}s (408 Request Timeout). Nothing was forwarded upstream; retry the request."
        ),
        "invalid_request_json" => "request body must be a valid non-empty JSON object.".to_owned(),
        "invalid_task_id" => "X-Magpie-Task-Id must be sent once, as 1-64 characters of A-Z, a-z, 0-9, '.', '_' or '-'.".to_owned(),
        "unsupported_sse_encoding" => "the upstream compressed an SSE stream with an unsupported Content-Encoding that Magpie-Rust cannot decode (502 Bad Gateway).".to_owned(),
        "unsupported_content_encoding" => "the upstream returned an unsupported Content-Encoding that Magpie-Rust cannot decode (502 Bad Gateway).".to_owned(),
        "unknown_route_group" => "unknown routing group. Create it with `magpie-rust group add <name> --models ...` or inspect `magpie-rust group list`.".to_owned(),
        "unknown_provider" => "unknown provider prefix in model. Check configured providers with `magpie-rust provider list`, or add one with `magpie-rust provider add <name> ...`.".to_owned(),
        "unroutable_model" => "no route matched this request. Check `magpie-rust provider list` and use a provider/model, bind the client (for example `magpie-rust claude <provider/model>`), or create a routing group with `magpie-rust group add`.".to_owned(),
        "agent_model_not_allowed" => "The selected model is not allowed on the bound group's first provider.".to_owned(),
        "invalid_model_group_alias" => "This model alias no longer points to a same-model Responses failover group.".to_owned(),
        "invalid_agent_model_group" => "The bound group no longer has a valid first provider for its agent model allowlist.".to_owned(),
        "empty_route_group" => "routing group has no enabled provider targets. Check `magpie-rust group list` and `magpie-rust provider list`.".to_owned(),
        "provider_disabled" => "selected provider is disabled. Re-enable it with `magpie-rust provider add <name> ...`.".to_owned(),
        "missing_provider_credential" => "cross-protocol target provider has no API key configured. Run `magpie-rust provider add <name> --api-key-env <ENV>` or `magpie-rust setup`.".to_owned(),
        "passthrough_cross_protocol_blocked" => "passthrough providers only forward a client's own credentials to their matching same-protocol endpoint; never cross-protocol. Configure an API-key provider with `magpie-rust provider add <name> --api-key-env <ENV>`.".to_owned(),
        "bridge_translation_failed" => "request could not be translated for the target provider protocol. Check `magpie-rust provider list` and `magpie-rust doctor`.".to_owned(),
        other => other.to_owned(),
    };
    format!("Magpie-Rust: {text}")
}

/// Builds a rejection that Anthropic and OpenAI SDK clients both display.
fn credential_failure(detail: &str, estimate: u64) -> Response {
    let reason = "missing_provider_credential";
    (
        StatusCode::UNAUTHORIZED,
        [("x-should-retry", "false")],
        Json(json!({"type": "error", "error": {
            "type": "authentication_error",
            "code": reason,
            "message": format!("Magpie-Rust: {detail}"),
            "reason": reason,
            "estimate": estimate,
            "limit": 0,
            "unit": "credentials",
        }})),
    )
        .into_response()
}

fn failure(status: StatusCode, reason: &str, estimate: u64, limit: u64, unit: &str) -> Response {
    let error_type = if status.is_server_error() {
        "api_error"
    } else if status == StatusCode::UNAUTHORIZED {
        "authentication_error"
    } else {
        "invalid_request_error"
    };
    let mut response = (
        status,
        [("x-should-retry", "false")],
        Json(json!({"type": "error", "error": {
            "type": error_type,
            "code": reason,
            "message": message(reason, estimate, limit),
            "reason": reason,
            "estimate": estimate,
            "limit": limit,
            "unit": unit,
        }})),
    )
        .into_response();
    response
        .extensions_mut()
        .insert(status::Rejected(static_reason(reason)));
    response
}

fn proxy_unreachable_failure(redacted_proxy: &str, estimate: u64, limit: u64) -> Response {
    let reason = "upstream_proxy_unreachable";
    let msg = format!(
        "Magpie-Rust: could not connect to upstream proxy {redacted_proxy} after {estimate} attempt(s). Check --upstream-proxy (or MAGPIE_RUST_UPSTREAM_PROXY) and verify the proxy is running."
    );
    let mut response = (
        StatusCode::BAD_GATEWAY,
        [("x-should-retry", "false")],
        Json(json!({"type": "error", "error": {
            "type": "api_error",
            "code": reason,
            "message": msg,
            "reason": reason,
            "proxy": redacted_proxy,
            "estimate": estimate,
            "limit": limit,
            "unit": "attempts",
        }})),
    )
        .into_response();
    response
        .extensions_mut()
        .insert(status::Rejected(static_reason(reason)));
    response
}

/// serde_json rejects arrays/objects nested this deep (its fixed recursion
/// limit without the `unbounded_depth` feature), so at most one level less
/// is accepted.
const JSON_REJECTED_DEPTH: usize = 128;
const JSON_MAX_DEPTH: usize = JSON_REJECTED_DEPTH - 1;

/// Builds an `invalid_request_json` message with a next step for the client.
/// Only the parser's category and line/column are reported, never body bytes.
fn invalid_json_detail(route: &str, body: &[u8], err: &serde_json::Error) -> String {
    let next = if std::str::from_utf8(body).is_err() {
        "The request body must be UTF-8 encoded JSON; check the client's encoding.".to_owned()
    } else if err.to_string().starts_with("recursion limit exceeded") {
        format!(
            "JSON nesting exceeds the limit of {JSON_MAX_DEPTH} levels; reduce the nesting depth."
        )
    } else {
        format!(
            "Check the JSON your client generates near line {} column {}.",
            err.line(),
            err.column()
        )
    };
    format!("invalid JSON request body for POST {route}: {err}. {next}")
}

fn invalid_json_failure(reason: &'static str, detail: String, estimate: u64) -> Response {
    let mut response = (
        REJECTED,
        [("x-should-retry", "false")],
        Json(json!({"type": "error", "error": {
            "type": "invalid_request_error",
            "code": reason,
            "message": format!("Magpie-Rust: {detail}"),
            "reason": reason,
            "estimate": estimate,
            "limit": 0,
            "unit": "bytes",
        }})),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(reason));
    response
}

/// Maps a rejection reason to its `'static` name for the request log.
fn static_reason(reason: &str) -> &'static str {
    const REASONS: &[&str] = &[
        "request_bytes_exceeded",
        "task_requests_exceeded",
        "task_input_bytes_exceeded",
        "duplicate_request",
        "duplicate_tracker_capacity",
        "task_tracker_capacity",
        "upstream_connect_failed",
        "upstream_proxy_unreachable",
        "header_timeout",
        "invalid_upstream_json",
        "upstream_body_error",
        "upstream_body_timeout",
        "upstream_decompression_budget_exceeded",
        "upstream_json_too_large",
        "plugin_redirect",
        "invalid_bridge_json",
        "all_accounts_in_cooldown",
        "upstream_request_failed",
        "upstream_disconnected_before_headers",
        "unsupported_request_encoding",
        "invalid_request_gzip",
        "invalid_request_zstd",
        "request_decoder_busy",
        "request_body_busy",
        "request_body_error",
        "request_body_timeout",
        "invalid_request_json",
        "middleware_rejected",
        "middleware_failed",
        "middleware_timeout",
        "middleware_unsupported_request",
        "middleware_unsupported_route",
        "invalid_task_id",
        "unsupported_sse_encoding",
        "unsupported_content_encoding",
        "unknown_route_group",
        "unknown_provider",
        "unroutable_model",
        "empty_route_group",
        "agent_model_not_allowed",
        "invalid_agent_model_group",
        "invalid_model_group_alias",
        "provider_disabled",
        "missing_provider_credential",
        "oauth_refresh_failed",
        "codex_oauth_requires_responses",
        "passthrough_cross_protocol_blocked",
        "bridge_translation_failed",
        "invalid_caller_key",
        "caller_model_forbidden",
        "caller_daily_tokens_exceeded",
        "caller_monthly_usd_exceeded",
    ];
    REASONS
        .iter()
        .find(|known| **known == reason)
        .copied()
        .unwrap_or("rejected")
}

/// Forwards a request and records it (without query string or body) for
/// `/api/status` and `/api/events`. Forwarded responses register their own
/// full trace entry with streaming completion; blocked/early responses are
/// recorded here.
async fn logged_proxy(State(state): State<Arc<Gateway>>, request: Request) -> Response {
    // Never forward a control request or its token through the ordinary proxy.
    if request.uri().path() == provider_test::PATH
        || request
            .headers()
            .contains_key(ledger::LOCAL_CONTROL_TOKEN_HEADER)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let started = Instant::now();
    let method = request.method().as_str().to_owned();
    let (path_agent, stripped_route) = strip_agent_prefix(request.uri().path());
    let path = public_path(request.uri().path()).to_owned();
    let header_agent = request
        .headers()
        .get("x-magpie-agent")
        .or_else(|| request.headers().get(legacy::LEGACY_AGENT_HEADER))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let agent = header_agent
        .or_else(|| path_agent.map(str::to_owned))
        .unwrap_or_else(|| infer_agent(stripped_route, request.headers()).to_owned());
    let ua = request
        .headers()
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let client = observability::normalize_client(&agent, ua.as_deref()).to_owned();
    let task = task::label(request.headers()).ok().flatten().map(|id| {
        let reg = state.registry.snapshot();
        if state.privacy_enabled(&reg) {
            state.privacy.redact_display(&id)
        } else {
            id
        }
    });
    let response = gate::forward(Arc::clone(&state), request).await;
    if response
        .extensions()
        .get::<status::TraceRecorded>()
        .is_none()
    {
        let reason = response
            .extensions()
            .get::<status::Rejected>()
            .map(|rejected| rejected.0);
        state.requests.push(
            &method,
            &path,
            &client,
            &agent,
            response.status(),
            started,
            reason,
            task,
        );
    }
    response
}

fn request_busy(route: &str, reason: &str, limit: u64) -> Response {
    let mut response = body_failure(route, StatusCode::SERVICE_UNAVAILABLE, reason, 0, limit);
    response
        .headers_mut()
        .insert("x-should-retry", HeaderValue::from_static("true"));
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
    response
}

fn body_failure(
    route: &str,
    status: StatusCode,
    reason: &str,
    estimate: u64,
    limit: u64,
) -> Response {
    log(route, status, estimate, 0, Some(reason));
    failure(status, reason, estimate, limit, "bytes")
}

impl Gateway {
    fn duplicate_key(
        &self,
        method: &Method,
        uri: &str,
        caller_scope: &[u8; 32],
        body: &Bytes,
        task: Option<&[u8; 32]>,
    ) -> Option<[u8; 32]> {
        (self.config.duplicate_window_ms != 0).then(|| {
            digest(&[
                method.as_str().as_bytes(),
                uri.as_bytes(),
                caller_scope,
                task.map_or(&[][..], |key| key.as_slice()),
                body.as_ref(),
            ])
        })
    }

    fn check_duplicate(&self, key: Option<[u8; 32]>) -> Result<(), task::Rejection> {
        let Some(key) = key else { return Ok(()) };
        let now = Instant::now();
        let window = Duration::from_millis(self.config.duplicate_window_ms);
        let limit = self.config.max_identical_requests;
        let mut recent = self.recent.lock().expect("duplicate tracker poisoned");
        recent.check(key, now, window, limit)
    }

    /// Un-counts a request that never reached the upstream, so a client that
    /// retries a connect failure sees the upstream error, not `duplicate_request`.
    fn release_duplicate(&self, key: Option<[u8; 32]>) {
        let Some(key) = key else { return };
        let mut recent = self.recent.lock().expect("duplicate tracker poisoned");
        recent.release(key);
    }
}

fn digest(fields: &[&[u8]]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for field in fields {
        digest.update(field.len().to_be_bytes());
        digest.update(field);
    }
    digest.finalize().into()
}

const GATEWAY_UA: &str = concat!("magpie-rust/", env!("CARGO_PKG_VERSION"));

#[derive(Debug)]
enum RequestBodyError {
    Busy(usize),
    Limit,
    Read,
    Timeout,
}

/// Closing HTTP/1 with unread upload data can reset the socket before the
/// client sees our 503. Discard frames without retaining them. Bound both
/// bytes and wall time, even for an endless trickle of chunked input.
async fn drain_rejected_upload(mut stream: axum::body::BodyDataStream, mut remaining: usize) {
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(Ok(chunk)) = stream.next().await {
            let Some(left) = remaining.checked_sub(chunk.len()) else {
                break;
            };
            remaining = left;
        }
    })
    .await;
}

/// Reads the request body within `limit`. `http_server` wraps every body in a
/// per-frame idle timer, so a client that advertises a larger body and then
/// stalls gets a 408 and is disconnected, while a slow upload that keeps
/// making progress still finishes.
async fn read_request_body(
    stream: &mut axum::body::BodyDataStream,
    limit: usize,
    room: &mut BodyRoomGuard,
) -> Result<Bytes, RequestBodyError> {
    let mut out = decompress::Segments::default();
    while let Some(frame) = stream.next().await {
        let chunk = frame.map_err(|err| {
            if http_server::is_client_read_timeout(&err) {
                RequestBodyError::Timeout
            } else {
                RequestBodyError::Read
            }
        })?;
        if chunk.len() > limit.saturating_sub(out.len()) {
            return Err(RequestBodyError::Limit);
        }
        let size = out.len() + chunk.len();
        if !room.reserve(size) && size > BODY_ROOM_FREE as usize {
            return Err(RequestBodyError::Busy(size));
        }
        // A length hint alone cannot rule out a late error or another frame.
        if out.is_empty() && http_body::Body::is_end_stream(stream) {
            return Ok(chunk);
        }
        out.extend(&chunk);
    }
    Ok(out.flatten().into())
}

#[cfg(test)]
#[tokio::test]
async fn single_frame_reuses_storage_and_checks_trailing_frames() {
    let frame = Bytes::from(vec![42; 4096]);
    let mut room = BodyRoomGuard::new(Arc::new(tokio::sync::Semaphore::new(0)), None);
    let received = read_request_body(
        &mut Body::from(frame.clone()).into_data_stream(),
        frame.len(),
        &mut room,
    )
    .await
    .unwrap();
    assert_eq!(received.as_ptr(), frame.as_ptr());
    assert_eq!(received, frame);

    let frames = [
        Ok(frame.clone()),
        Err(std::io::Error::other("late read error")),
    ];
    let body = Body::from_stream(futures_util::stream::iter(frames));
    assert!(matches!(
        read_request_body(&mut body.into_data_stream(), frame.len(), &mut room).await,
        Err(RequestBodyError::Read)
    ));
}

fn caller_user_agent(headers: &HeaderMap) -> Option<HeaderValue> {
    let value = headers.get(header::USER_AGENT)?;
    let ua = value.to_str().ok()?.trim();
    if ua.is_empty()
        || ua.starts_with("magpie/")
        || ua.starts_with("magpie-")
        || ua.ends_with(" magpie-image/1")
    {
        return None;
    }
    Some(value.clone())
}

fn provider_user_agent(
    provider: &registry::Provider,
    caller: Option<&HeaderValue>,
) -> Result<Option<HeaderValue>, PrepError> {
    if provider.auth == registry::AuthMode::Oauth || provider.oauth.is_some() {
        return Ok(None);
    }
    if let Some(ua) = &provider.user_agent {
        return ua.parse().map(Some).map_err(|_| PrepError::Translate);
    }
    if provider.magpie_user_agent {
        return Ok(None);
    }
    if dedicated_client(&provider.parsed_url().ok_or(PrepError::Translate)?) {
        return Ok(None);
    }
    Ok(caller.cloned())
}

fn direct_user_agent(
    registry: &registry::Registry,
    target: &Url,
    caller: Option<&HeaderValue>,
) -> Option<HeaderValue> {
    // Direct routing has only a URL. Match the same base used to build the
    // wire request, including its path but excluding trailing slashes.
    let base = target.as_str().trim_end_matches('/');
    let mut matches = registry.providers.values().filter(|provider| {
        provider.enabled
            && provider
                .parsed_url()
                .is_some_and(|url| url.as_str().trim_end_matches('/') == base)
    });
    let Some(provider) = matches.next() else {
        return if dedicated_client(target) {
            None
        } else {
            caller.cloned()
        };
    };
    if matches.next().is_some() {
        return None;
    }
    provider_user_agent(provider, caller).unwrap_or_default()
}

fn dedicated_client(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    matches!(
        host,
        "api.kilo.ai" | "api.kilocode.ai" | "cline.bot" | "opencode.ai"
    ) || host.ends_with(".cline.bot")
        || host.ends_with(".opencode.ai")
}

#[cfg(test)]
#[test]
fn user_agent_policy() {
    let mut headers = HeaderMap::new();
    for ua in [
        "",
        "magpie/1",
        "magpie-router/1",
        "magpie-rust/1",
        "app/1 magpie-image/1",
    ] {
        headers.insert(header::USER_AGENT, HeaderValue::from_static(ua));
        assert!(caller_user_agent(&headers).is_none());
    }
    headers.insert(header::USER_AGENT, HeaderValue::from_static("sample/1"));
    let mut p: registry::Provider = serde_json::from_value(json!({
        "name":"example","protocol":"openai","base_url":"https://notopencode.ai"
    }))
    .unwrap();
    assert_eq!(
        provider_user_agent(&p, headers.get(header::USER_AGENT))
            .unwrap()
            .unwrap(),
        "sample/1"
    );
    for host in [
        "api.opencode.ai",
        "api.cline.bot",
        "api.kilo.ai",
        "api.kilocode.ai",
    ] {
        p.base_url = format!("https://{host}");
        assert!(
            provider_user_agent(&p, headers.get(header::USER_AGENT))
                .unwrap()
                .is_none()
        );
    }
    p.user_agent = Some("custom/1".into());
    assert_eq!(
        provider_user_agent(&p, headers.get(header::USER_AGENT))
            .unwrap()
            .unwrap(),
        "custom/1"
    );
    p.auth = registry::AuthMode::Oauth;
    assert!(
        provider_user_agent(&p, headers.get(header::USER_AGENT))
            .unwrap()
            .is_none()
    );
}

fn strip_hop_by_hop(forwarded: &mut HeaderMap) {
    if forwarded.contains_key(header::CONNECTION) {
        let extra: Vec<axum::http::HeaderName> = forwarded
            .get_all(header::CONNECTION)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .filter_map(|name| axum::http::HeaderName::from_bytes(name.trim().as_bytes()).ok())
            .collect();
        for name in extra {
            forwarded.remove(name);
        }
    }
    for name in [
        "connection",
        "keep-alive",
        "proxy-connection",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
        "upgrade",
    ] {
        forwarded.remove(name);
    }
}

fn end_to_end(headers: &HeaderMap) -> HeaderMap {
    let mut forwarded = headers.clone();
    strip_hop_by_hop(&mut forwarded);
    forwarded
}

fn end_to_end_owned(mut headers: HeaderMap) -> HeaderMap {
    strip_hop_by_hop(&mut headers);
    headers
}

fn configured_key(key: &Option<String>) -> Option<&str> {
    key.as_deref().map(str::trim).filter(|k| !k.is_empty())
}

fn openai_bridge_headers(api_key: &str, idem: Option<&HeaderValue>) -> Option<HeaderMap> {
    let auth: HeaderValue = format!("Bearer {api_key}").parse().ok()?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    headers.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
    headers.insert(header::AUTHORIZATION, auth);
    if let Some(i) = idem {
        headers.insert("idempotency-key", i.clone());
    }
    Some(headers)
}

fn openai_noauth_headers(idem: Option<&HeaderValue>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    headers.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
    if let Some(i) = idem {
        headers.insert("idempotency-key", i.clone());
    }
    headers
}

fn anthropic_bridge_headers(api_key: &str, idem: Option<&HeaderValue>) -> Option<HeaderMap> {
    let key: HeaderValue = api_key.parse().ok()?;
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    headers.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
    headers.insert("x-api-key", key);
    headers.insert("anthropic-version", "2023-06-01".parse().unwrap());
    if let Some(i) = idem {
        headers.insert("idempotency-key", i.clone());
    }
    Some(headers)
}

fn is_target_using_unreachable_proxy(
    upstream_proxy: &upstream_proxy::UpstreamProxy,
    target: &Url,
    unreachable_proxies: &[String],
) -> bool {
    if unreachable_proxies.is_empty() {
        return false;
    }
    upstream_proxy
        .proxy_for_url(target)
        .map(|u| upstream_proxy::redact_proxy_url(&u))
        .is_some_and(|key| unreachable_proxies.iter().any(|p| p == &key))
}

#[derive(Clone, Copy)]
enum LegacyNext {
    Target(usize),
    Cross,
}

fn find_next_legacy<'a>(
    used_cross: bool,
    index: usize,
    targets: &[&'a Url],
    cross_plan: Option<&'a CrossPlan<'a>>,
    skip_target: Option<&Url>,
    upstream_proxy: &upstream_proxy::UpstreamProxy,
    unreachable_proxies: &[String],
) -> Option<(LegacyNext, &'a Url)> {
    if used_cross {
        return None;
    }
    if let Some(next_i) = ((index + 1)..targets.len()).find(|&i| {
        let cand = targets[i];
        skip_target.is_none_or(|skip| cand != skip)
            && !is_target_using_unreachable_proxy(upstream_proxy, cand, unreachable_proxies)
    }) {
        return Some((LegacyNext::Target(next_i), targets[next_i]));
    }
    cross_plan
        .filter(|plan| {
            skip_target.is_none_or(|skip| plan.target != skip)
                && !is_target_using_unreachable_proxy(
                    upstream_proxy,
                    plan.target,
                    unreachable_proxies,
                )
        })
        .map(|plan| (LegacyNext::Cross, plan.target))
}

struct CrossPlan<'a> {
    target: &'a Url,
    path: &'static str,
    mode: bridge::Mode,
    body: Bytes,
    headers: HeaderMap,
    streaming: bool,
    include_usage: bool,
}

struct PreparedCandidate {
    /// Leaf of the request's [`registry::RouteCursor`] this candidate came
    /// from; `None` outside group/provider routing.
    route_leaf: Option<usize>,
    /// Moved behind healthy members by slow-member protection.
    demoted: bool,
    provider_name: String,
    group_name: Option<String>,
    model: String,
    key_slot: Option<(usize, usize)>,
    credential: Option<observability::CredentialId>,
    oauth_cfg: Option<Arc<oauth::CachedOAuthEntry>>,
    codex_collect_sse: bool,
    target: Url,
    path: String,
    mode: Option<bridge::Mode>,
    body: Bytes,
    headers: HeaderMap,
    streaming: bool,
    include_usage: bool,
    apply_privacy: bool,
    privacy_redacted: bool,
    redacted_count: u64,
}

/// The routing key stays "*" for wildcard bindings. Attribute each attempt
/// before dispatch, even if no response model (or no response) ever arrives.
fn ledger_model_for_attempt(target: &str, body: &[u8]) -> String {
    if target != "*" {
        return target.to_owned();
    }
    // Skip messages and tool payloads without building a second JSON tree.
    #[derive(serde::Deserialize)]
    struct Outbound {
        model: String,
    }
    serde_json::from_slice::<Outbound>(body)
        .ok()
        .map(|request| request.model)
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| target.to_owned())
}

#[derive(Debug)]
enum PrepError {
    Auth(&'static str),
    MissingCredential(String),
    ResponsesReject(&'static str, &'static str),
    BridgeReject(&'static str, &'static str),
    /// A reasoning effort the target model cannot take, with its name.
    Effort {
        model: String,
        detail: &'static str,
        responses: bool,
    },
    Translate,
}

impl PrepError {
    /// A bridge rejection, naming `model` when the effort is what failed.
    fn bridge(model: &str, responses: bool) -> impl Fn(bridge::BridgeReject) -> Self + '_ {
        move |(reason, detail)| {
            if reason == bridge::UNSUPPORTED_EFFORT {
                Self::Effort {
                    model: model.to_owned(),
                    detail,
                    responses,
                }
            } else if responses {
                Self::ResponsesReject(reason, detail)
            } else {
                Self::BridgeReject(reason, detail)
            }
        }
    }
}

fn bridge_reject_response(reason: &'static str, detail: &str) -> Response {
    let mut response = (
        REJECTED,
        [("x-should-retry", "false")],
        Json(json!({
            "type": "error",
            "error": {
                "type": "invalid_request_error",
                "code": reason,
                "message": format!("Magpie-Rust: cross-protocol bridge rejected request: {detail}"),
            }
        })),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(reason));
    response
}

fn effort_message(model: &str, detail: &str) -> String {
    format!("reasoning effort is not supported by model {model:?}: {detail}")
}

impl PrepError {
    fn describe(&self) -> (&'static str, String) {
        match self {
            Self::Auth(r) => (
                r,
                "provider authentication configuration is invalid".to_owned(),
            ),
            Self::MissingCredential(detail) => ("missing_provider_credential", detail.clone()),
            Self::ResponsesReject(r, d) | Self::BridgeReject(r, d) => (r, (*d).to_owned()),
            Self::Effort { model, detail, .. } => {
                (bridge::UNSUPPORTED_EFFORT, effort_message(model, detail))
            }
            Self::Translate => (
                "bridge_translation_failed",
                "request could not be translated for target provider protocol".to_owned(),
            ),
        }
    }
}

fn apply_oauth_headers(
    headers: &mut HeaderMap,
    entry: &oauth::CachedOAuthEntry,
) -> Result<(), PrepError> {
    let auth_val = match entry.auth_header.as_ref() {
        Some(v) => v.clone(),
        None => {
            let token = entry
                .config
                .effective_access_token()
                .ok_or(PrepError::Auth("missing_provider_credential"))?;
            format!("Bearer {token}")
                .parse()
                .map_err(|_| PrepError::Translate)?
        }
    };
    headers.insert(header::AUTHORIZATION, auth_val);
    headers.remove("x-api-key");
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );

    match entry.config.provider {
        oauth::OAuthProviderKind::Codex => {
            headers.remove("chatgpt-account-id");
            if let Some(acct_val) = entry.account_id_header.as_ref() {
                headers.insert("chatgpt-account-id", acct_val.clone());
            } else if let Some(account_id) = entry.config.effective_account_id() {
                let acct_val: HeaderValue = account_id.parse().map_err(|_| PrepError::Translate)?;
                headers.insert("chatgpt-account-id", acct_val);
            }
            headers.insert(
                "openai-beta",
                HeaderValue::from_static("responses=experimental"),
            );
            headers.insert("originator", HeaderValue::from_static("codex_cli_rs"));
            headers.insert(
                header::ACCEPT,
                HeaderValue::from_static("text/event-stream"),
            );
        }
        oauth::OAuthProviderKind::Claude => {
            if !headers.contains_key("anthropic-version") {
                headers.insert("anthropic-version", HeaderValue::from_static("2023-06-01"));
            }
            merge_anthropic_betas(headers, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        }
        oauth::OAuthProviderKind::Gemini => {}
    }
    Ok(())
}

/// Folds every `anthropic-beta` header line into one comma-separated line:
/// each value is split on commas and trimmed, empty entries and repeats
/// (compared case-insensitively) are dropped, and the first spelling and
/// order are kept. `required` is appended once when it is not already
/// present. Running it again on its own output changes nothing, so a retry
/// or failover that reapplies it never repeats a beta.
fn merge_anthropic_betas(headers: &mut HeaderMap, required: Option<&str>) {
    const NAME: &str = "anthropic-beta";
    let mut betas: Vec<String> = Vec::new();
    for value in headers.get_all(NAME) {
        let Ok(text) = value.to_str() else {
            // A value outside visible ASCII cannot be split safely: leave
            // every line as the client sent it and only add what is missing.
            if let Some(required) = required
                && !headers.get_all(NAME).iter().any(|v| {
                    v.to_str().is_ok_and(|t| {
                        t.split(',')
                            .any(|b| b.trim().eq_ignore_ascii_case(required))
                    })
                })
                && let Ok(value) = HeaderValue::from_str(required)
            {
                headers.append(NAME, value);
            }
            return;
        };
        for beta in text.split(',').map(str::trim).filter(|b| !b.is_empty()) {
            if !betas.iter().any(|seen| seen.eq_ignore_ascii_case(beta)) {
                betas.push(beta.to_owned());
            }
        }
    }
    if let Some(required) = required
        && !betas.iter().any(|seen| seen.eq_ignore_ascii_case(required))
    {
        betas.push(required.to_owned());
    }
    if betas.is_empty() {
        headers.remove(NAME);
        return;
    }
    if let Ok(value) = HeaderValue::from_str(&betas.join(",")) {
        headers.remove(NAME);
        headers.insert(NAME, value);
    }
}

fn clean_oauth_headers(idem: Option<&HeaderValue>) -> HeaderMap {
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    h.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
    if let Some(i) = idem {
        h.insert("idempotency-key", i.clone());
    }
    h
}

fn is_safe_unprocessed_failover(reason: &str) -> bool {
    matches!(
        reason,
        "http_429" | "http_529" | "quota_exhausted" | "upstream_error_in_200"
    )
}

/// How long a subscription member sits out after the gateway failed over
/// from it, by why it failed (after yetone/magpie's rests: a revoked sign-in
/// or a disabled account is not mended by a short wait, a used-up plan stays
/// out for a while, a passing outage only briefly).
fn subscription_cooldown_ms(reason: &str) -> u64 {
    match reason {
        "http_401" | "http_403" | "oauth_refresh_failed" | "account_disabled" => 30 * 60_000,
        "quota_exhausted" => 15 * 60_000,
        _ => 60_000,
    }
}

/// Cools a subscription member down after failing over from it, so the
/// next requests in its group go straight to the members after it.
fn cool_subscription_member(
    state: &Gateway,
    provider: &str,
    credential: Option<observability::CredentialId>,
    account: Option<&str>,
    group: Option<&str>,
    reason: &str,
) {
    let key = observability::cooldown_key(provider, credential);
    let cd = state.cooldowns.record_failure(
        &key,
        provider,
        account,
        group,
        None,
        reason,
        subscription_cooldown_ms(reason),
    );
    paths::write_stderr_line(json!({
        "event": "account_cooldown",
        "key": cd.key,
        "provider": cd.provider,
        "account": cd.account,
        "group": cd.group,
        "reason": cd.reason,
        "retry_after_seconds": cd.retry_after_seconds,
    }));
}

enum RawJsonError {
    NotObject,
    Invalid(serde_json::Error),
}

pub(crate) struct RawObjectIndex {
    entries: Vec<(String, Range<usize>)>,
    has_dup: bool,
    model: Option<String>,
}

/// Validates a JSON object in a single zero-DOM pass using `&RawValue` slices,
/// recording top-level field byte ranges and extracting `"model"`.
fn inspect_json_object(bytes: &[u8]) -> Result<RawObjectIndex, RawJsonError> {
    struct IndexVisitor {
        base_ptr: usize,
        total_len: usize,
    }

    impl<'de> Visitor<'de> for IndexVisitor {
        type Value = RawObjectIndex;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a JSON object")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: MapAccess<'de>,
        {
            let mut entries: Vec<(String, Range<usize>)> = Vec::with_capacity(8);
            let mut has_dup = false;
            let mut model = None;
            while let Some((key, raw)) = map.next_entry::<String, &'de RawValue>()? {
                let slice = raw.get().as_bytes();
                let start = (slice.as_ptr() as usize).saturating_sub(self.base_ptr);
                let end = start.saturating_add(slice.len());
                if end > self.total_len {
                    has_dup = true;
                }
                if !has_dup && entries.iter().any(|(prev, _)| prev == &key) {
                    has_dup = true;
                }
                if key == "model" {
                    model = serde_json::from_str::<Option<String>>(raw.get())
                        .ok()
                        .flatten();
                }
                entries.push((key, start..end));
            }
            Ok(RawObjectIndex {
                entries,
                has_dup,
                model,
            })
        }
    }

    let first = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if first != Some(b'{') {
        return match serde_json::from_slice::<&RawValue>(bytes) {
            Ok(_) => Err(RawJsonError::NotObject),
            Err(err) => Err(RawJsonError::Invalid(err)),
        };
    }
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let idx = de
        .deserialize_map(IndexVisitor {
            base_ptr: bytes.as_ptr() as usize,
            total_len: bytes.len(),
        })
        .map_err(RawJsonError::Invalid)?;
    de.end().map_err(RawJsonError::Invalid)?;
    Ok(idx)
}

/// Moves a `/v1/responses` body's top-level `reasoning_effort`, the Chat
/// Completions spelling some clients send (yetone/magpie#12129), into
/// `reasoning.effort`, where the Responses API reads it. Strict Responses
/// upstreams refuse the top-level name as an unknown argument.
///
/// * With no `reasoning`, or one without an effort, the level goes into
///   `reasoning.effort` and the other members of `reasoning` (Codex's
///   `summary`) are kept.
/// * A request that already names `reasoning.effort` keeps that one; the
///   repeated top-level field is dropped.
/// * An empty or null top-level value is dropped and nothing is moved.
/// * Any other shape (a non-string level, a non-object `reasoning`,
///   duplicate keys) goes as it came, for the upstream or bridge to judge.
///
/// Returns None when the body is to go as it came, which is always the case
/// for a body without a top-level `reasoning_effort`: only the changed keys
/// are spliced, every other byte is kept as the client sent it.
fn normalize_responses_reasoning_effort(body: &[u8]) -> Option<Vec<u8>> {
    // Cheap reject first: nearly no request names the field.
    // A top-level JSON key can encode characters of `reasoning_effort` with
    // `\uXXXX` escapes (e.g. `reasoning\u005feffort`), so only skip when
    // neither the literal key nor `\u` appears in the raw bytes.
    const KEY: &[u8] = b"reasoning_effort";
    if !body.windows(KEY.len()).any(|w| w == KEY) && !body.windows(2).any(|w| w == b"\\u") {
        return None;
    }
    let idx = inspect_json_object(body).ok()?;
    if idx.has_dup {
        return None;
    }
    let pos = idx
        .entries
        .iter()
        .position(|(k, _)| k == "reasoning_effort")?;
    let effort_range = idx.entries[pos].1.clone();
    let effort: Value = serde_json::from_slice(&body[effort_range]).ok()?;
    let effort = match &effort {
        Value::Null => None,
        Value::String(s) if s.trim().is_empty() => None,
        Value::String(s) => Some(s.trim().to_owned()),
        _ => return None,
    };
    let reasoning = idx
        .entries
        .iter()
        .find(|(k, _)| k == "reasoning")
        .map(|(_, r)| r.clone());
    // What to write for `reasoning`: (range to replace, new bytes).
    let mut reasoning_edit: Option<(Range<usize>, Vec<u8>)> = None;
    let mut append_reasoning: Option<Vec<u8>> = None;
    if let Some(level) = effort {
        let effort_json = serde_json::to_string(&level).ok()?;
        match reasoning {
            None => {
                append_reasoning =
                    Some(format!(r#""reasoning":{{"effort":{effort_json}}}"#).into_bytes());
            }
            Some(range) => {
                let raw = &body[range.clone()];
                if raw == b"null" {
                    reasoning_edit =
                        Some((range, format!(r#"{{"effort":{effort_json}}}"#).into_bytes()));
                } else {
                    let inner = inspect_json_object(raw).ok()?;
                    if inner.has_dup {
                        return None;
                    }
                    match inner.entries.iter().find(|(k, _)| k == "effort") {
                        // An explicit nested level wins.
                        Some((_, r)) if &raw[r.clone()] != b"null" => {}
                        Some((_, r)) => {
                            let at = range.start + r.start..range.start + r.end;
                            reasoning_edit = Some((at, effort_json.into_bytes()));
                        }
                        None => {
                            let open = range.start + raw.iter().position(|b| *b == b'{')?;
                            let sep = if inner.entries.is_empty() { "" } else { "," };
                            reasoning_edit = Some((
                                open + 1..open + 1,
                                format!(r#""effort":{effort_json}{sep}"#).into_bytes(),
                            ));
                        }
                    }
                }
            }
        }
    }
    // The bytes of the `reasoning_effort` member with one separating comma.
    let member = if pos > 0 {
        idx.entries[pos - 1].1.end..idx.entries[pos].1.end
    } else {
        let open = body.iter().position(|b| *b == b'{')? + 1;
        let end = idx.entries[pos].1.end;
        let mut cut = end;
        match body[end..].iter().position(|b| !b.is_ascii_whitespace()) {
            Some(off) if body[end + off] == b',' => cut = end + off + 1,
            _ => {}
        }
        open..cut
    };
    let mut edits: Vec<(Range<usize>, Vec<u8>)> = vec![(member, Vec::new())];
    if let Some(edit) = reasoning_edit {
        edits.push(edit);
    }
    if let Some(member) = append_reasoning {
        let close = body.iter().rposition(|b| *b == b'}')?;
        // After the removal there is at least one other member unless the
        // field was the only one.
        let sep = if idx.entries.len() > 1 { "," } else { "" };
        let mut bytes = sep.as_bytes().to_vec();
        bytes.extend_from_slice(&member);
        edits.push((close..close, bytes));
    }
    edits.sort_by_key(|(r, _)| r.start);
    let mut out = Vec::with_capacity(body.len() + 32);
    let mut at = 0;
    for (range, bytes) in edits {
        if range.start < at {
            return None;
        }
        out.extend_from_slice(&body[at..range.start]);
        out.extend_from_slice(&bytes);
        at = range.end;
    }
    out.extend_from_slice(&body[at..]);
    Some(out)
}

/// Rewrites `"model"` and/or injects `"stream_options": {"include_usage": true}`
/// directly from pre-indexed top-level byte ranges without re-parsing or building a DOM.
fn rewrite_model_from_index(
    body: &Bytes,
    idx: &RawObjectIndex,
    new_model: &str,
    ensure_chat_stream_usage: bool,
) -> Option<Bytes> {
    if idx.has_dup {
        return None;
    }
    let want_model_override = new_model != "*" && new_model != "passthrough";
    let mut has_model = false;
    let mut model_matches = false;
    let mut stream_true = false;
    let mut has_non_null_stream_options = false;
    for (k, range) in &idx.entries {
        let raw = body.get(range.clone())?;
        if k == "model" {
            has_model = true;
            if want_model_override && idx.model.as_deref() == Some(new_model) {
                model_matches = true;
            }
        } else if k == "stream" {
            stream_true = raw == b"true";
        } else if k == "stream_options" {
            has_non_null_stream_options = raw != b"null";
        }
    }
    let need_model_write = want_model_override && !model_matches;
    let need_stream_opts_write =
        ensure_chat_stream_usage && stream_true && !has_non_null_stream_options;

    if !need_model_write && !need_stream_opts_write {
        return Some(body.clone());
    }

    let mut out = Vec::with_capacity(body.len() + new_model.len() + 64);
    out.push(b'{');
    let mut first = true;
    let mut wrote_stream_options = false;
    for (k, range) in &idx.entries {
        if !first {
            out.push(b',');
        }
        first = false;
        serde_json::to_writer(&mut out, k).ok()?;
        out.push(b':');
        if need_model_write && k == "model" {
            serde_json::to_writer(&mut out, new_model).ok()?;
        } else if need_stream_opts_write && k == "stream_options" {
            out.extend_from_slice(br#"{"include_usage":true}"#);
            wrote_stream_options = true;
        } else {
            out.extend_from_slice(body.get(range.clone())?);
        }
    }
    if need_model_write && !has_model {
        if !first {
            out.push(b',');
        }
        first = false;
        out.extend_from_slice(br#""model":"#);
        serde_json::to_writer(&mut out, new_model).ok()?;
    }
    if need_stream_opts_write && !wrote_stream_options {
        if !first {
            out.push(b',');
        }
        out.extend_from_slice(br#""stream_options":{"include_usage":true}"#);
    }
    out.push(b'}');
    Some(Bytes::from(out))
}

fn rewrite_model_value(
    v: &mut Value,
    new_model: &str,
    ensure_chat_stream_usage: bool,
) -> Option<()> {
    let obj = v.as_object_mut()?;
    if new_model != "*" && new_model != "passthrough" {
        obj.insert("model".into(), json!(new_model));
    }
    if ensure_chat_stream_usage
        && obj.get("stream").and_then(Value::as_bool) == Some(true)
        && obj.get("stream_options").is_none_or(Value::is_null)
    {
        obj.insert("stream_options".into(), json!({"include_usage": true}));
    }
    Some(())
}

pub(crate) fn rewrite_model_from(
    body: &Bytes,
    parsed_json: Option<&mut Value>,
    raw_idx: Option<&RawObjectIndex>,
    new_model: &str,
    ensure_chat_stream_usage: bool,
) -> Option<Bytes> {
    if let Some(idx) = raw_idx
        && let Some(spliced) =
            rewrite_model_from_index(body, idx, new_model, ensure_chat_stream_usage)
    {
        return Some(spliced);
    }
    if let Some(val) = parsed_json {
        let obj = val.as_object_mut()?;
        let want_model_override = new_model != "*" && new_model != "passthrough";
        let need_model_write =
            want_model_override && obj.get("model").and_then(Value::as_str) != Some(new_model);
        let need_stream_opts_write = ensure_chat_stream_usage
            && obj.get("stream").and_then(Value::as_bool) == Some(true)
            && obj.get("stream_options").is_none_or(Value::is_null);
        if !need_model_write && !need_stream_opts_write {
            return Some(body.clone());
        }
        // Temporarily mutate only top-level `model` / `stream_options` in-place, serialize
        // directly without cloning the whole JSON tree, then restore them for any sibling target.
        let prev_model = if need_model_write {
            Some(obj.insert("model".into(), json!(new_model)))
        } else {
            None
        };
        let prev_stream_opts = if need_stream_opts_write {
            Some(obj.insert("stream_options".into(), json!({"include_usage": true})))
        } else {
            None
        };
        let mut buf = Vec::with_capacity(body.len() + new_model.len() + 64);
        let serialized = serde_json::to_writer(&mut buf, obj)
            .ok()
            .map(|()| Bytes::from(buf));
        if let Some(prev) = prev_model {
            match prev {
                Some(old) => {
                    obj.insert("model".into(), old);
                }
                None => {
                    obj.remove("model");
                }
            }
        }
        if let Some(prev) = prev_stream_opts {
            match prev {
                Some(old) => {
                    obj.insert("stream_options".into(), old);
                }
                None => {
                    obj.remove("stream_options");
                }
            }
        }
        return serialized;
    }
    if let Ok(idx) = inspect_json_object(body)
        && let Some(spliced) =
            rewrite_model_from_index(body, &idx, new_model, ensure_chat_stream_usage)
    {
        return Some(spliced);
    }
    let mut v: Value = serde_json::from_slice(body).ok()?;
    rewrite_model_value(&mut v, new_model, ensure_chat_stream_usage)?;
    serde_json::to_vec(&v).ok().map(Bytes::from)
}

fn prepare_value_with_model(
    body: &Bytes,
    parsed_json: Option<&Value>,
    new_model: &str,
    ensure_chat_stream_usage: bool,
) -> Option<Value> {
    let mut v = match parsed_json {
        Some(existing) => existing.clone(),
        None => serde_json::from_slice(body).ok()?,
    };
    rewrite_model_value(&mut v, new_model, ensure_chat_stream_usage)?;
    Some(v)
}

fn allows_keyless_loopback(cand: &registry::Candidate) -> bool {
    if cand.provider.auth != registry::AuthMode::ApiKey || !cand.provider.is_loopback() {
        return false;
    }
    let configured_env = |raw: &str| {
        let trimmed = raw.trim();
        trimmed.starts_with("env:") || trimmed.starts_with('$')
    };
    cand.provider.api_key_env.is_none()
        && !cand.provider.api_key.as_deref().is_some_and(configured_env)
        && !cand.provider.api_keys.iter().any(|key| configured_env(key))
        && cand
            .provider
            .api_key
            .as_deref()
            .is_none_or(|key| key.trim().is_empty())
        && cand
            .provider
            .api_keys
            .iter()
            .all(|key| key.trim().is_empty())
}

fn missing_credential(cand: &registry::Candidate) -> PrepError {
    let mut names = Vec::new();
    let mut blank_api_key_env = false;
    fn push_env(raw: &str, names: &mut Vec<String>, blank: &mut bool) {
        let trimmed = raw.trim();
        let name = trimmed
            .strip_prefix("env:")
            .or_else(|| trimmed.strip_prefix('$'))
            .map(str::trim);
        if let Some(name) = name {
            if name.is_empty() {
                *blank = true;
            } else if !names.iter().any(|existing| existing == name) {
                names.push(name.to_owned());
            }
        }
    }
    if let Some(raw) = cand.provider.api_key_env.as_deref() {
        if raw.trim().is_empty() {
            blank_api_key_env = true;
        } else if !names.iter().any(|existing| existing == raw.trim()) {
            names.push(raw.trim().to_owned());
        }
    }
    if let Some(raw) = cand.provider.api_key.as_deref() {
        push_env(raw, &mut names, &mut blank_api_key_env);
    }
    for raw in &cand.provider.api_keys {
        push_env(raw, &mut names, &mut blank_api_key_env);
    }
    let detail = if !names.is_empty() {
        format!(
            "provider API key environment variable(s) {} are not set. Set them and restart the gateway.",
            names.join(", ")
        )
    } else if blank_api_key_env {
        "provider api_key_env is blank. Configure a non-empty environment variable name and restart the gateway.".to_owned()
    } else {
        "provider API key is missing. Configure the provider key and restart the gateway."
            .to_owned()
    };
    PrepError::MissingCredential(detail)
}

#[allow(clippy::too_many_arguments)]
fn prepare_candidates_for_target(
    route: &str,
    path: &str,
    original_body: &Bytes,
    parsed_json: Option<&mut Value>,
    raw_idx: Option<&RawObjectIndex>,
    client_headers: &HeaderMap,
    idem: Option<&HeaderValue>,
    cand: &registry::Candidate,
    sessions: &mut sessions::HistoryReader<'_>,
    oauth_mgr: &oauth::OAuthManager,
) -> Result<Vec<PreparedCandidate>, PrepError> {
    if cand.provider.auth == registry::AuthMode::Oauth {
        let raw_oauth = cand
            .provider
            .oauth
            .as_ref()
            .filter(|o| o.has_credentials())
            .ok_or(missing_credential(cand))?;
        let current_oauth = oauth_mgr.current_entry(&cand.provider.name, raw_oauth);
        let single = prepare_candidate_with_key(
            route,
            path,
            original_body,
            parsed_json,
            raw_idx,
            client_headers,
            idem,
            cand,
            sessions,
            None,
            None,
            Some(current_oauth),
        )?;
        return Ok(vec![single]);
    }
    let keys = cand.provider.resolve_api_keys();
    if keys.len() <= 1 {
        let single = prepare_candidate_with_key(
            route,
            path,
            original_body,
            parsed_json,
            raw_idx,
            client_headers,
            idem,
            cand,
            sessions,
            keys.into_iter().next(),
            None,
            None,
        )?;
        return Ok(vec![single]);
    }
    // Prepare body once and reuse via O(1) Bytes::clone across every API key slot.
    let total = keys.len();
    let mut keys_iter = keys.into_iter().enumerate();
    let (first_idx, first_key) = keys_iter.next().expect("keys.len() > 1");
    let first = prepare_candidate_with_key(
        route,
        path,
        original_body,
        parsed_json,
        raw_idx,
        client_headers,
        idem,
        cand,
        sessions,
        Some(first_key),
        Some((first_idx + 1, total)),
        None,
    )?;
    let mut out = Vec::with_capacity(total);
    let shared_body = first.body.clone();
    let shared_path = first.path.clone();
    let shared_mode = first.mode;
    let shared_streaming = first.streaming;
    let shared_include_usage = first.include_usage;
    let shared_codex_collect = first.codex_collect_sse;
    let shared_target = first.target.clone();
    out.push(first);
    for (idx, key) in keys_iter {
        let headers = build_api_key_headers(route, cand, client_headers, idem, &key)?;
        out.push(PreparedCandidate {
            route_leaf: None,
            demoted: false,
            provider_name: cand.provider.name.clone(),
            group_name: cand.group.clone(),
            model: cand.model.clone(),
            key_slot: Some((idx + 1, total)),
            credential: Some(observability::CredentialId::api(&key)),
            oauth_cfg: None,
            codex_collect_sse: shared_codex_collect,
            target: shared_target.clone(),
            path: shared_path.clone(),
            mode: shared_mode,
            body: shared_body.clone(),
            headers,
            streaming: shared_streaming,
            include_usage: shared_include_usage,
            apply_privacy: false,
            privacy_redacted: false,
            redacted_count: 0,
        });
    }
    Ok(out)
}

fn build_api_key_headers(
    route: &str,
    cand: &registry::Candidate,
    client_headers: &HeaderMap,
    idem: Option<&HeaderValue>,
    key: &str,
) -> Result<HeaderMap, PrepError> {
    if gemini::parse_route(route).is_some() {
        return match cand.provider.protocol {
            registry::Protocol::Anthropic => {
                anthropic_bridge_headers(key, idem).ok_or(PrepError::Translate)
            }
            registry::Protocol::Openai | registry::Protocol::OpenaiResponses => {
                openai_bridge_headers(key, idem).ok_or(PrepError::Translate)
            }
        };
    }
    match (route, cand.provider.protocol) {
        ("/v1/messages", registry::Protocol::Anthropic) => {
            let mut h = client_headers.clone();
            merge_anthropic_betas(&mut h, None);
            if cand.provider.auth != registry::AuthMode::Passthrough {
                h.remove(header::COOKIE);
            }
            let val: HeaderValue = key.parse().map_err(|_| PrepError::Translate)?;
            h.insert("x-api-key", val);
            h.remove(header::AUTHORIZATION);
            if !h.contains_key("anthropic-version") {
                h.insert("anthropic-version", "2023-06-01".parse().unwrap());
            }
            Ok(h)
        }
        ("/v1/responses", registry::Protocol::Openai) => {
            openai_bridge_headers(key, idem).ok_or(PrepError::Translate)
        }
        (
            "/v1/chat/completions" | RESPONSES_COMPACT,
            registry::Protocol::Openai | registry::Protocol::OpenaiResponses,
        )
        | ("/v1/responses", registry::Protocol::OpenaiResponses) => {
            let mut h = client_headers.clone();
            if cand.provider.auth != registry::AuthMode::Passthrough {
                h.remove(header::COOKIE);
            }
            let val: HeaderValue = format!("Bearer {key}")
                .parse()
                .map_err(|_| PrepError::Translate)?;
            h.insert(header::AUTHORIZATION, val);
            h.remove("x-api-key");
            Ok(h)
        }
        ("/v1/messages", registry::Protocol::Openai | registry::Protocol::OpenaiResponses) => {
            openai_bridge_headers(key, idem).ok_or(PrepError::Translate)
        }
        ("/v1/chat/completions" | "/v1/responses", registry::Protocol::Anthropic) => {
            anthropic_bridge_headers(key, idem).ok_or(PrepError::Translate)
        }
        _ => Err(PrepError::Translate),
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_candidate_with_key(
    route: &str,
    path: &str,
    original_body: &Bytes,
    parsed_json: Option<&mut Value>,
    raw_idx: Option<&RawObjectIndex>,
    client_headers: &HeaderMap,
    idem: Option<&HeaderValue>,
    cand: &registry::Candidate,
    sessions: &mut sessions::HistoryReader<'_>,
    provider_key: Option<String>,
    key_slot: Option<(usize, usize)>,
    oauth_cfg: Option<Arc<oauth::CachedOAuthEntry>>,
) -> Result<PreparedCandidate, PrepError> {
    let credential = provider_key
        .as_deref()
        .map(observability::CredentialId::api)
        .or_else(|| {
            cand.provider
                .oauth
                .as_ref()
                .and_then(observability::CredentialId::oauth)
        });
    let target = cand.provider.parsed_url().ok_or(PrepError::Translate)?;
    let is_codex_oauth = oauth_cfg
        .as_ref()
        .is_some_and(|o| o.config.provider == oauth::OAuthProviderKind::Codex);
    if let Some((_, gemini_streaming)) = gemini::parse_route(route) {
        return match cand.provider.protocol {
            registry::Protocol::Anthropic => {
                if cand.provider.auth == registry::AuthMode::Passthrough {
                    return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
                }
                let h = if oauth_cfg.is_some() {
                    clean_oauth_headers(idem)
                } else {
                    let key = provider_key.ok_or(missing_credential(cand))?;
                    anthropic_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
                };
                let translated = match parsed_json.as_deref() {
                    Some(v) => {
                        gemini::to_anthropic_request_from_value(v, &cand.model, gemini_streaming)
                    }
                    None => {
                        gemini::to_anthropic_request(original_body, &cand.model, gemini_streaming)
                    }
                }
                .map_err(|(r, d)| PrepError::BridgeReject(r, d))?;
                Ok(PreparedCandidate {
                    route_leaf: None,
                    demoted: false,
                    provider_name: cand.provider.name.clone(),
                    group_name: cand.group.clone(),
                    model: cand.model.clone(),
                    key_slot,
                    credential,
                    oauth_cfg,
                    codex_collect_sse: false,
                    target,
                    path: "/v1/messages".to_owned(),
                    mode: Some(bridge::Mode::GeminiToMessages),
                    body: translated,
                    headers: h,
                    streaming: gemini_streaming,
                    include_usage: false,
                    apply_privacy: false,
                    privacy_redacted: false,
                    redacted_count: 0,
                })
            }
            registry::Protocol::Openai | registry::Protocol::OpenaiResponses => {
                if cand.provider.auth == registry::AuthMode::Passthrough {
                    return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
                }
                if is_codex_oauth {
                    return Err(PrepError::BridgeReject(
                        "codex_oauth_requires_responses",
                        "Codex OAuth subscription endpoints support /v1/responses and /v1/messages",
                    ));
                }
                let h = if oauth_cfg.is_some() {
                    clean_oauth_headers(idem)
                } else if let Some(key) = provider_key {
                    openai_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
                } else if allows_keyless_loopback(cand) {
                    openai_noauth_headers(idem)
                } else {
                    return Err(missing_credential(cand));
                };
                let translated = match parsed_json.as_deref() {
                    Some(v) => {
                        gemini::to_openai_chat_request_from_value(v, &cand.model, gemini_streaming)
                    }
                    None => {
                        gemini::to_openai_chat_request(original_body, &cand.model, gemini_streaming)
                    }
                }
                .map_err(|(r, d)| PrepError::BridgeReject(r, d))?;
                Ok(PreparedCandidate {
                    route_leaf: None,
                    demoted: false,
                    provider_name: cand.provider.name.clone(),
                    group_name: cand.group.clone(),
                    model: cand.model.clone(),
                    key_slot,
                    credential,
                    oauth_cfg,
                    codex_collect_sse: false,
                    target,
                    path: "/v1/chat/completions".to_owned(),
                    mode: Some(bridge::Mode::GeminiToChat),
                    body: translated,
                    headers: h,
                    streaming: gemini_streaming,
                    include_usage: false,
                    apply_privacy: false,
                    privacy_redacted: false,
                    redacted_count: 0,
                })
            }
        };
    }
    let ensure_chat_stream_usage = route == "/v1/chat/completions"
        && matches!(
            cand.provider.protocol,
            registry::Protocol::Openai | registry::Protocol::OpenaiResponses
        );

    match (route, cand.provider.protocol) {
        ("/v1/messages", registry::Protocol::Anthropic) => {
            let rewritten = rewrite_model_from(
                original_body,
                parsed_json,
                raw_idx,
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let mut h = client_headers.clone();
            merge_anthropic_betas(&mut h, None);
            if cand.provider.auth != registry::AuthMode::Passthrough {
                h.remove(header::COOKIE);
            }
            if oauth_cfg.is_some() {
                // OAuth headers are applied lazily right before dispatch.
            } else if let Some(key) = provider_key {
                let val: HeaderValue = key.parse().map_err(|_| PrepError::Translate)?;
                h.insert("x-api-key", val);
                h.remove(header::AUTHORIZATION);
            } else if cand.provider.auth == registry::AuthMode::ApiKey {
                if allows_keyless_loopback(cand) {
                    h.remove("x-api-key");
                    h.remove(header::AUTHORIZATION);
                } else {
                    return Err(missing_credential(cand));
                }
            }
            if !h.contains_key("anthropic-version") {
                h.insert("anthropic-version", "2023-06-01".parse().unwrap());
            }
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: path.to_owned(),
                mode: None,
                body: rewritten,
                headers: h,
                streaming: false,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        (
            "/v1/chat/completions",
            registry::Protocol::Openai | registry::Protocol::OpenaiResponses,
        ) => {
            if is_codex_oauth {
                return Err(PrepError::BridgeReject(
                    "codex_oauth_requires_responses",
                    "Codex OAuth subscription endpoints support /v1/responses and /v1/messages",
                ));
            }
            let rewritten = rewrite_model_from(
                original_body,
                parsed_json,
                raw_idx,
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let mut h = client_headers.clone();
            if cand.provider.auth != registry::AuthMode::Passthrough {
                h.remove(header::COOKIE);
            }
            if oauth_cfg.is_some() {
                // OAuth headers are applied lazily right before dispatch.
            } else if let Some(key) = provider_key {
                let val: HeaderValue = format!("Bearer {key}")
                    .parse()
                    .map_err(|_| PrepError::Translate)?;
                h.insert(header::AUTHORIZATION, val);
                h.remove("x-api-key");
            } else if cand.provider.auth == registry::AuthMode::ApiKey {
                if allows_keyless_loopback(cand) {
                    h.remove("x-api-key");
                    h.remove(header::AUTHORIZATION);
                } else {
                    return Err(missing_credential(cand));
                }
            }
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: path.to_owned(),
                mode: None,
                body: rewritten,
                headers: h,
                streaming: false,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        ("/v1/responses" | RESPONSES_COMPACT, registry::Protocol::OpenaiResponses)
        | (RESPONSES_COMPACT, registry::Protocol::Openai) => {
            // Codex OAuth uses a streamed compaction trigger on /responses.
            if route == RESPONSES_COMPACT && is_codex_oauth {
                return Err(PrepError::Translate);
            }
            let rewritten = rewrite_model_from(
                original_body,
                parsed_json,
                raw_idx,
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            if is_codex_oauth {
                let (adapted, client_streaming) =
                    oauth::adapt_codex_responses_body(&rewritten).ok_or(PrepError::Translate)?;
                let h = clean_oauth_headers(idem);
                return Ok(PreparedCandidate {
                    route_leaf: None,
                    demoted: false,
                    provider_name: cand.provider.name.clone(),
                    group_name: cand.group.clone(),
                    model: cand.model.clone(),
                    key_slot,
                    credential,
                    oauth_cfg,
                    codex_collect_sse: !client_streaming,
                    target,
                    path: "/responses".to_owned(),
                    mode: None,
                    body: Bytes::from(adapted),
                    headers: h,
                    streaming: true,
                    include_usage: false,
                    apply_privacy: false,
                    privacy_redacted: false,
                    redacted_count: 0,
                });
            }
            let mut h = client_headers.clone();
            if cand.provider.auth != registry::AuthMode::Passthrough {
                h.remove(header::COOKIE);
            }
            if oauth_cfg.is_some() {
                // OAuth headers are applied lazily right before dispatch.
            } else if let Some(key) = provider_key {
                let val: HeaderValue = format!("Bearer {key}")
                    .parse()
                    .map_err(|_| PrepError::Translate)?;
                h.insert(header::AUTHORIZATION, val);
                h.remove("x-api-key");
            } else if cand.provider.auth == registry::AuthMode::ApiKey {
                if allows_keyless_loopback(cand) {
                    h.remove("x-api-key");
                    h.remove(header::AUTHORIZATION);
                } else {
                    return Err(missing_credential(cand));
                }
            }
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: path.to_owned(),
                mode: None,
                body: rewritten,
                headers: h,
                streaming: false,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        ("/v1/messages" | "/v1/responses", registry::Protocol::Openai) => {
            if cand.provider.auth == registry::AuthMode::Passthrough {
                return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
            }
            // Only forward explicitly selected bridge headers across protocols.
            let h = if oauth_cfg.is_some() {
                clean_oauth_headers(idem)
            } else if let Some(key) = provider_key {
                openai_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
            } else if allows_keyless_loopback(cand) {
                openai_noauth_headers(idem)
            } else {
                return Err(missing_credential(cand));
            };
            let val = prepare_value_with_model(
                original_body,
                parsed_json.as_deref(),
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let (mode, translated, streaming) = if route == "/v1/responses" {
                let chat = bridge::responses_chat::responses_to_chat_request_with_sessions(
                    &val,
                    Some(sessions),
                )
                .map_err(|(r, d)| PrepError::BridgeReject(r, d))?;
                (
                    bridge::Mode::ResponsesToChat,
                    Bytes::from(serde_json::to_vec(&chat).map_err(|_| PrepError::Translate)?),
                    chat["stream"] == true,
                )
            } else {
                let target_caps = cand.provider.model_caps.get(&cand.model);
                let (body, streaming) = bridge::request_from_value_with_caps(val, target_caps)
                    .map_err(|(r, d)| PrepError::BridgeReject(r, d))?;
                (bridge::Mode::MessagesToChat, body, streaming)
            };
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: "/v1/chat/completions".to_owned(),
                mode: Some(mode),
                body: translated,
                headers: h,
                streaming,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        ("/v1/messages", registry::Protocol::OpenaiResponses) => {
            if cand.provider.auth == registry::AuthMode::Passthrough {
                return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
            }
            // Cross-protocol: never forward Anthropic x-api-key to an OpenAI Responses provider.
            let val = prepare_value_with_model(
                original_body,
                parsed_json.as_deref(),
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let target_caps = cand.provider.model_caps.get(&cand.model);
            let (translated, client_streaming) =
                bridge::messages_to_responses_request_from_value(&val, target_caps)
                    .map_err(|(r, d)| PrepError::BridgeReject(r, d))?;
            if is_codex_oauth {
                let (adapted, _) =
                    oauth::adapt_codex_responses_body(&translated).ok_or(PrepError::Translate)?;
                let h = clean_oauth_headers(idem);
                return Ok(PreparedCandidate {
                    route_leaf: None,
                    demoted: false,
                    provider_name: cand.provider.name.clone(),
                    group_name: cand.group.clone(),
                    model: cand.model.clone(),
                    key_slot,
                    credential,
                    oauth_cfg,
                    codex_collect_sse: !client_streaming,
                    target,
                    path: "/responses".to_owned(),
                    mode: Some(bridge::Mode::MessagesToResponses),
                    body: Bytes::from(adapted),
                    headers: h,
                    streaming: client_streaming,
                    include_usage: false,
                    apply_privacy: false,
                    privacy_redacted: false,
                    redacted_count: 0,
                });
            }
            let h = if oauth_cfg.is_some() {
                clean_oauth_headers(idem)
            } else if let Some(key) = provider_key {
                openai_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
            } else if allows_keyless_loopback(cand) {
                openai_noauth_headers(idem)
            } else {
                return Err(missing_credential(cand));
            };
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: "/v1/responses".to_owned(),
                mode: Some(bridge::Mode::MessagesToResponses),
                body: translated,
                headers: h,
                streaming: client_streaming,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        ("/v1/chat/completions", registry::Protocol::Anthropic) => {
            if cand.provider.auth == registry::AuthMode::Passthrough {
                return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
            }
            // Cross-protocol: never forward OpenAI Authorization to Anthropic.
            let h = if oauth_cfg.is_some() {
                clean_oauth_headers(idem)
            } else {
                let key = provider_key.ok_or(missing_credential(cand))?;
                anthropic_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
            };
            let val = prepare_value_with_model(
                original_body,
                parsed_json.as_deref(),
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let target_caps = cand.provider.model_caps.get(&cand.model);
            let (translated, streaming, include_usage) =
                bridge::chat_request_from_value_with_caps(&val, target_caps)
                    .map_err(PrepError::bridge(&cand.model, false))?;
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: "/v1/messages".to_owned(),
                mode: Some(bridge::Mode::ChatToMessages),
                body: translated,
                headers: h,
                streaming,
                include_usage,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        ("/v1/responses", registry::Protocol::Anthropic) => {
            if cand.provider.auth == registry::AuthMode::Passthrough {
                return Err(PrepError::Auth("passthrough_cross_protocol_blocked"));
            }
            // Cross-protocol: never forward OpenAI Authorization to Anthropic; expand local sessions if present.
            let h = if oauth_cfg.is_some() {
                clean_oauth_headers(idem)
            } else {
                let key = provider_key.ok_or(missing_credential(cand))?;
                anthropic_bridge_headers(&key, idem).ok_or(PrepError::Translate)?
            };
            let val = prepare_value_with_model(
                original_body,
                parsed_json.as_deref(),
                &cand.model,
                ensure_chat_stream_usage,
            )
            .ok_or(PrepError::Translate)?;
            let target_caps = cand.provider.model_caps.get(&cand.model);
            let (translated, streaming) =
                bridge::responses_request_with_sessions_and_caps(&val, Some(sessions), target_caps)
                    .map_err(PrepError::bridge(&cand.model, true))?;
            Ok(PreparedCandidate {
                route_leaf: None,
                demoted: false,
                provider_name: cand.provider.name.clone(),
                group_name: cand.group.clone(),
                model: cand.model.clone(),
                key_slot,
                credential,
                oauth_cfg,
                codex_collect_sse: false,
                target,
                path: "/v1/messages".to_owned(),
                mode: Some(bridge::Mode::ResponsesToMessages),
                body: translated,
                headers: h,
                streaming,
                include_usage: false,
                apply_privacy: false,
                privacy_redacted: false,
                redacted_count: 0,
            })
        }
        _ => Err(PrepError::Translate),
    }
}

fn find_provider_for_bare_model<'a>(
    reg: &'a registry::Registry,
    route: &str,
    model: &str,
) -> Option<&'a registry::Provider> {
    let proto_rank = |p: registry::Protocol| -> u8 {
        match (route, p) {
            ("/v1/messages", registry::Protocol::Anthropic) => 0,
            ("/v1/responses" | RESPONSES_COMPACT, registry::Protocol::OpenaiResponses) => 0,
            ("/v1/responses" | RESPONSES_COMPACT, registry::Protocol::Openai) => 1,
            ("/v1/chat/completions", registry::Protocol::Openai) => 0,
            ("/v1/chat/completions", registry::Protocol::OpenaiResponses) => 1,
            _ => 2,
        }
    };
    reg.providers
        .values()
        .filter(|p| p.enabled && p.models.iter().any(|m| m == model))
        .min_by(|a, b| {
            proto_rank(a.protocol)
                .cmp(&proto_rank(b.protocol))
                .then_with(|| a.priority.cmp(&b.priority))
                .then_with(|| a.name.cmp(&b.name))
        })
}

// Eta requires a bare origin. Its local placeholder identifies the adapter
// without a path prefix. It never grants access or replaces caller auth.
const ETA_LOCAL: &str = "magpie-rust-local-eta";

const PI_DESKTOP_LOCAL: &str = "magpie-pi-desktop-app";

// The original MiniMax Design packages' public key name.
const MINIMAX_DESIGN_LOCAL: &str = "magpie-minimax-design";

// The original Lorca package's public key name.
const LORCA_LOCAL: &str = "magpie-lorca";

// The original Kilo and Wave packages' public key names.
const KILO_LOCAL: &str = "magpie-kilo";
const WAVE_LOCAL: &str = "magpie-wave";

fn local_marker(headers: &HeaderMap, marker: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .is_some_and(|(scheme, value)| scheme.eq_ignore_ascii_case("bearer") && value == marker)
}

fn infer_agent(route: &str, headers: &HeaderMap) -> &'static str {
    if matches!(route, "/v1/chat/completions" | "/v1/models") && local_marker(headers, ETA_LOCAL) {
        return "eta";
    }
    match route {
        "/v1/messages" | "/bridge/v1/messages" => "claude",
        "/v1/responses" | "/bridge/v1/responses" => "codex",
        r if r.starts_with("/v1/responses/") => "codex",
        "/v1/chat/completions" | "/bridge/v1/chat/completions" => "opencode",
        r if gemini::parse_route(r).is_some() => "gemini",
        _ => "unknown",
    }
}

/// The model list `/v1/models` serves, built only from the local registry:
/// OpenAI rows `{"object":"list","data":[…]}`, or the Anthropic page shape.
/// Agent adapters read the same rows without asking the gateway.
pub(crate) fn model_catalog(
    reg: &registry::Registry,
    agent: Option<&str>,
    anthropic: bool,
    limit: Option<usize>,
) -> Value {
    model_catalog_with_plugins(reg, agent, anthropic, limit, &[])
}

fn model_catalog_with_plugins(
    reg: &registry::Registry,
    agent: Option<&str>,
    anthropic: bool,
    limit: Option<usize>,
    direct: &[String],
) -> Value {
    struct ModelEntry {
        id: String,
        display_name: String,
        description: String,
        owned_by: String,
    }

    let mut entries: Vec<ModelEntry> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut providers: Vec<&registry::Provider> =
        reg.providers.values().filter(|p| p.enabled).collect();
    providers.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.name.cmp(&b.name))
    });

    for p in &providers {
        for m in &p.models {
            if !reg.permits_imported(&p.name, m) {
                continue;
            }
            let id = format!("{}/{}", p.name, m);
            if seen.insert(id.clone()) {
                entries.push(ModelEntry {
                    id,
                    display_name: format!("{m} ({})", p.name),
                    description: format!("Provider {} ({})", p.name, p.protocol.as_str()),
                    owned_by: p.name.clone(),
                });
            }
        }
    }

    for model in plugin::models(reg).chain(direct) {
        let id = format!("plugin/{model}");
        if seen.insert(id.clone()) {
            entries.push(ModelEntry {
                id,
                display_name: model.clone(),
                description: if reg.plugin_routes.contains_key(model) {
                    "Original Magpie gateway"
                } else {
                    "Local provider plugin"
                }
                .into(),
                owned_by: "plugin".into(),
            });
        }
    }

    // Also include provider/model targets referenced in groups or agent routes even if
    // the provider was registered without an explicit --models list.
    for g in reg.groups.values() {
        for t in &g.targets {
            if let Some(p) = reg
                .providers
                .get(&t.provider)
                .filter(|p| p.enabled && reg.permits_imported(&t.provider, &t.model))
            {
                let id = t.spec();
                if seen.insert(id.clone()) {
                    entries.push(ModelEntry {
                        id,
                        display_name: format!("{} ({})", t.model, p.name),
                        description: format!("Provider {} ({})", p.name, p.protocol.as_str()),
                        owned_by: p.name.clone(),
                    });
                }
            }
        }
    }
    for spec in reg.agent_routes.values() {
        if !spec.starts_with("group/")
            && let Some((prov, model)) = spec.split_once('/')
            && !model.is_empty()
            && model != "*"
            && model != "passthrough"
            && let Some(p) = reg
                .providers
                .get(prov)
                .filter(|p| p.enabled && reg.permits_imported(prov, model))
        {
            let id = format!("{prov}/{model}");
            if seen.insert(id.clone()) {
                entries.push(ModelEntry {
                    id,
                    display_name: format!("{model} ({})", p.name),
                    description: format!("Provider {} ({})", p.name, p.protocol.as_str()),
                    owned_by: p.name.clone(),
                });
            }
        }
    }

    for g in reg.groups.values() {
        let enabled_targets: Vec<String> = g
            .targets
            .iter()
            .filter(|t| {
                reg.providers
                    .get(&t.provider)
                    .is_some_and(|p| p.enabled && reg.permits_imported(&t.provider, &t.model))
            })
            .map(registry::GroupTarget::spec)
            .collect();
        if enabled_targets.is_empty() {
            continue;
        }
        let id = format!("group/{}", g.name);
        if seen.insert(id.clone()) {
            entries.push(ModelEntry {
                id: id.clone(),
                display_name: format!("{id} ({})", g.strategy.as_str()),
                description: format!(
                    "{} group: {}",
                    g.strategy.as_str(),
                    enabled_targets.join(" -> ")
                ),
                owned_by: "magpie-rust-group".to_owned(),
            });
        }
    }

    // The Codex picker can rediscover an explicitly configured legacy prefix.
    // Mirror only listed models, never a group override (including a stale one).
    if agent.is_some_and(|a| a.eq_ignore_ascii_case("codex"))
        && !anthropic
        && let Some(target) = reg.request_provider_name("codex")
        && target != "codex"
        && let Some(p) = reg.providers.get(target).filter(|p| p.enabled)
    {
        for model in &p.models {
            let id = format!("codex/{model}");
            let canonical = format!("{target}/{model}");
            if !reg.permits_imported(target, model)
                || reg.request_model_group(&id).is_some()
                || ["*", "codex"].iter().any(|key| {
                    reg.model_pickers
                        .get(*key)
                        .is_some_and(|picker| !picker.shows(&canonical))
                })
                || !seen.insert(id.clone())
            {
                continue;
            }
            entries.push(ModelEntry {
                id,
                display_name: format!("{model} (codex)"),
                description: format!("Provider {target} ({})", p.protocol.as_str()),
                owned_by: target.to_owned(),
            });
        }
    }

    if let Some(global) = reg.model_pickers.get("*") {
        entries.retain(|entry| global.shows(&entry.id));
    }
    if let Some(picker) = agent.and_then(|id| reg.model_pickers.get(&id.to_ascii_lowercase())) {
        entries.retain(|e| picker.shows(&e.id));
        picker.sort(&mut entries, |e| &e.id);
    }
    let total = entries.len();
    let has_more = if let Some(max) = limit {
        if max < total {
            entries.truncate(max);
            true
        } else {
            false
        }
    } else {
        false
    };

    // Only concrete provider entries have advertised capabilities. Never
    // inherit one member's settings for a whole fallback group.
    let publish = |entry: &ModelEntry, row: &mut Value| {
        let Some((prefix, model)) = entry.id.split_once('/') else {
            return;
        };
        let provider = match prefix {
            "plugin" | "group" => prefix,
            _ => &entry.owned_by,
        };
        let caps = match provider {
            "plugin" if reg.plugin_routes.contains_key(model) => reg.plugin_model_caps.get(model),
            "group" => None,
            _ => reg
                .providers
                .get(provider)
                .and_then(|p| p.model_caps.get(model)),
        };
        if let Some(caps) = caps {
            caps.publish(row);
        }
        // On Anthropic Messages, filter advertised levels to those the
        // gateway can actually map (adaptive table levels for Claude 4.6+,
        // budget levels for older/unknown models) while respecting explicit
        // catalog denials and narrower level lists.
        if reg
            .providers
            .get(provider)
            .is_some_and(|p| p.protocol == registry::Protocol::Anthropic)
        {
            model_caps::publish_anthropic_efforts(row, model, caps);
        }
    };
    if anthropic {
        let first_id = entries.first().map(|e| e.id.clone());
        let last_id = entries.last().map(|e| e.id.clone());
        let data: Vec<Value> = entries
            .into_iter()
            .map(|e| {
                let mut row = json!({
                    "id": e.id,
                    "type": "model",
                    "display_name": e.display_name,
                    "description": e.description,
                    "created_at": "2026-01-01T00:00:00Z",
                });
                publish(&e, &mut row);
                row
            })
            .collect();
        json!({
            "data": data,
            "has_more": has_more,
            "first_id": first_id,
            "last_id": last_id,
        })
    } else {
        let data: Vec<Value> = entries
            .into_iter()
            .map(|e| {
                let mut row = json!({
                    "id": e.id,
                    "object": "model",
                    "created": 1_767_225_600u64,
                    "owned_by": e.owned_by,
                    "display_name": e.display_name,
                    "description": e.description,
                });
                publish(&e, &mut row);
                row
            })
            .collect();
        json!({
            "object": "list",
            "data": data,
        })
    }
}

fn models_list_response(
    direct: &[String],
    reg: &registry::Registry,
    explicit_agent: Option<&str>,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Option<Response> {
    if direct.is_empty()
        && reg.providers.is_empty()
        && reg.groups.is_empty()
        && reg.plugin_routes.is_empty()
        && reg.model_pickers.is_empty()
    {
        return None;
    }

    let mut limit: Option<usize> = None;
    let mut format_override: Option<&str> = None;
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "limit"
                    && let Ok(n) = v.parse::<usize>()
                {
                    limit = Some(n);
                } else if k == "format" {
                    format_override = Some(v);
                }
            }
        }
    }

    let is_anthropic = match format_override {
        Some(f) if f.eq_ignore_ascii_case("anthropic") => true,
        Some(f) if f.eq_ignore_ascii_case("openai") => false,
        _ => {
            headers.contains_key("anthropic-version")
                || headers.contains_key("x-api-key")
                || headers
                    .get(header::USER_AGENT)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|ua| {
                        let lower = ua.to_ascii_lowercase();
                        lower.contains("claude") || lower.contains("anthropic")
                    })
        }
    };

    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let agent = explicit_agent.or_else(|| {
        if local_marker(headers, ETA_LOCAL) {
            Some("eta")
        } else if headers.contains_key("anthropic-version") || ua.contains("claude") {
            Some("claude")
        } else if ua.contains("codex") {
            Some("codex")
        } else if ua.contains("opencode") {
            Some("opencode")
        } else if ua.contains("gemini") {
            Some("gemini")
        } else if is_anthropic {
            Some("claude")
        } else {
            None
        }
    });
    let body = model_catalog_with_plugins(reg, agent, is_anthropic, limit, direct);
    Some(([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response())
}

fn caller_model_forbidden(route: &str, estimate: u64, caller: &share::CallerKey) -> Response {
    log(
        route,
        StatusCode::FORBIDDEN,
        estimate,
        0,
        Some("caller_model_forbidden"),
    );
    caller_auth_error(
        StatusCode::FORBIDDEN,
        "caller_model_forbidden",
        format!(
            "caller '{}' is not permitted to use this model (allowed: {}). Update with `magpie-rust key add {} --models ...`.",
            caller.name,
            caller.models.join(", "),
            caller.name
        ),
    )
}

fn caller_auth_error(status: StatusCode, code: &'static str, msg: String) -> Response {
    let error_type = if status == StatusCode::UNAUTHORIZED {
        "authentication_error"
    } else {
        "permission_error"
    };
    let mut response = (
        status,
        [("x-should-retry", "false")],
        Json(json!({
            "type": "error",
            "error": {
                "type": error_type,
                "code": code,
                "message": format!("Magpie-Rust: {msg}"),
            }
        })),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(code));
    response
}

#[derive(Default, Clone, Copy)]
struct ReservedUsage {
    tokens: u64,
    usd: f64,
}

#[derive(Default)]
struct CallerReservations(Mutex<HashMap<String, ReservedUsage>>);

struct CallerReservation {
    store: Arc<CallerReservations>,
    caller: String,
    amount: ReservedUsage,
}

impl Drop for CallerReservation {
    fn drop(&mut self) {
        let mut map = self.store.0.lock().expect("caller reservations poisoned");
        let pending = map.get_mut(&self.caller).expect("live caller reservation");
        pending.tokens -= self.amount.tokens;
        pending.usd = (pending.usd - self.amount.usd).max(0.0);
        if pending.tokens == 0 {
            map.remove(&self.caller);
        }
    }
}

impl CallerReservations {
    // Hold the same lock across both window reads and the optional debit.
    // No lock is held during upstream I/O. Report drops the debit after recording usage.
    fn check(
        self: &Arc<Self>,
        state: &Gateway,
        caller: &share::CallerKey,
        route: &str,
        amount: Option<ReservedUsage>,
    ) -> Result<Option<CallerReservation>, Response> {
        let mut map = self.0.lock().expect("caller reservations poisoned");
        let pending = map.get(&caller.name).copied().unwrap_or_default();
        let now_ms = share::now_unix_ms();
        if let Some(daily_limit) = caller.daily_tokens {
            let (day_start, day_end) = share::utc_day_window(now_ms);
            let (used_tokens, _) = state
                .usage_ledger
                .caller_window_usage(&caller.name, day_start);
            let used_tokens = used_tokens.saturating_add(pending.tokens);
            if used_tokens >= daily_limit {
                log(
                    route,
                    StatusCode::TOO_MANY_REQUESTS,
                    0,
                    0,
                    Some("caller_daily_tokens_exceeded"),
                );
                return Err(caller_quota_exceeded(
                    "caller_daily_tokens_exceeded",
                    "daily_tokens",
                    &caller.name,
                    json!(used_tokens),
                    json!(daily_limit),
                    day_end,
                    now_ms,
                ));
            }
        }
        if let Some(monthly_limit) = caller.monthly_usd {
            let (month_start, month_end) = share::utc_month_window(now_ms);
            let (_, used_usd) = state
                .usage_ledger
                .caller_window_usage(&caller.name, month_start);
            let used_usd = used_usd + pending.usd;
            if used_usd >= monthly_limit {
                log(
                    route,
                    StatusCode::TOO_MANY_REQUESTS,
                    0,
                    0,
                    Some("caller_monthly_usd_exceeded"),
                );
                return Err(caller_quota_exceeded(
                    "caller_monthly_usd_exceeded",
                    "monthly_usd",
                    &caller.name,
                    json!((used_usd * 10_000.0).round() / 10_000.0),
                    json!(monthly_limit),
                    month_end,
                    now_ms,
                ));
            }
        }

        Ok(amount.map(|amount| {
            let pending = map.entry(caller.name.clone()).or_default();
            pending.tokens += amount.tokens;
            pending.usd += amount.usd;
            CallerReservation {
                store: Arc::clone(self),
                caller: caller.name.clone(),
                amount,
            }
        }))
    }
}

fn caller_quota_exceeded(
    code: &'static str,
    limit_name: &'static str,
    caller: &str,
    used: Value,
    limit: Value,
    reset_ms: u128,
    now_ms: u128,
) -> Response {
    let reset_in_secs = (reset_ms.saturating_sub(now_ms) / 1_000).max(1);
    let reset_at = share::format_utc_iso8601(reset_ms);
    let msg = format!(
        "Magpie-Rust: caller '{caller}' exceeded {limit_name} limit ({used}/{limit}). Resets at {reset_at} (in {reset_in_secs}s)."
    );
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        [
            ("x-should-retry", "false"),
            ("retry-after", &reset_in_secs.to_string()),
        ],
        Json(json!({
            "type": "error",
            "error": {
                "type": "rate_limit_error",
                "code": code,
                "limit_name": limit_name,
                "caller": caller,
                "used": used,
                "limit": limit,
                "reset_at": reset_at,
                "reset_in_seconds": reset_in_secs,
                "message": msg,
            }
        })),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(code));
    response
}

// Both direct and bridged replies share the process-wide buffer budget.
const MAX_JSON_BODY_BYTES: usize = 32 * 1024 * 1024;

// Called only on send() failures, never after accepting response headers.
// Do not log reqwest's source text: it can contain the request URL.
fn send_failure(err: &reqwest::Error) -> &'static str {
    if err.is_connect() {
        return "connection_failed";
    }
    if err.is_timeout() {
        return "timeout";
    }
    let mut cause = std::error::Error::source(err);
    while let Some(e) = cause {
        use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
        if e.downcast_ref::<hyper::Error>()
            .is_some_and(hyper::Error::is_incomplete_message)
            || e.downcast_ref::<std::io::Error>().is_some_and(|io| {
                matches!(
                    io.kind(),
                    BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof
                )
            })
        {
            return "disconnect_before_headers";
        }
        cause = e.source();
    }
    "request_failed"
}

// A lost response does not prove the service never received the POST.
// Use exactly the same replay permission as for an ambiguous header timeout.
fn may_switch_after_send(err: &reqwest::Error, can_replay: bool) -> bool {
    err.is_connect()
        || (can_replay && (err.is_timeout() || send_failure(err) == "disconnect_before_headers"))
}

fn send_failure_response(
    reason: &'static str,
    mode: Option<bridge::Mode>,
    members: usize,
    attempts: u32,
    limit: u64,
    blocked: bool,
) -> Response {
    let disconnected = reason == "upstream_disconnected_before_headers";
    let mut response = if let Some(mode) = mode {
        if !disconnected {
            return bridge::diagnostic(
                mode,
                StatusCode::BAD_GATEWAY,
                "upstream_connection_failed",
                "could not reach the upstream. Check the provider address and network, then retry.",
                members,
            );
        }
        bridge::diagnostic(
            mode,
            StatusCode::BAD_GATEWAY,
            reason,
            &message(reason, attempts.into(), limit),
            members,
        )
    } else {
        failure(
            StatusCode::BAD_GATEWAY,
            reason,
            attempts.into(),
            limit,
            "attempts",
        )
    };
    response
        .headers_mut()
        .insert("x-should-retry", HeaderValue::from_static("false"));
    if disconnected && blocked {
        response.headers_mut().insert(
            "x-magpie-failover-skipped",
            HeaderValue::from_static("disconnect_before_headers:requires_replay_permission"),
        );
    }
    response
}

fn log_attempt(member: &str, attempt: u32, result: Result<&reqwest::Response, &str>) {
    let (status, media, failure) = match result {
        Ok(r) => {
            let media = response_media_type(r.headers());
            let kind = match media.as_str() {
                "text/event-stream" | "text/plain" | "text/html" | "application/octet-stream" => {
                    media.as_str()
                }
                "" => "missing",
                m if is_json_media_type(m) => "application/json",
                _ => "other",
            };
            (Some(r.status().as_u16()), kind.to_owned(), None)
        }
        Err(reason) => (None, "none".to_owned(), Some(reason)),
    };
    paths::write_stderr_line(
        json!({"event":"upstream_attempt","time_unix_ms":share::now_unix_ms(),"member":member,"attempt":attempt,"status":status,"content_type":media,"failure":failure}),
    );
}

fn response_media_type(headers: &HeaderMap) -> String {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

fn is_json_media_type(media_type: &str) -> bool {
    media_type == "application/json" || media_type.ends_with("+json")
}

// Keep the wrapped-refusal check on retryable 5xx JSON, but do not
// let a stalled error body consume the normal upstream timeout.
fn classification_timeout(status: u16, timeout_secs: u64) -> Duration {
    let timeout = Duration::from_secs(timeout_secs);
    if (500..600).contains(&status) {
        timeout.min(Duration::from_millis(150))
    } else {
        timeout
    }
}

/// Only poll ready data on a discarded retry. Routing replays its peek as
/// the first chunk. Trust JSON only at EOF, SSE only at event boundaries.
fn failed_attempt_usage(mut response: reqwest::Response, path: &str) -> usage::Tokens {
    use futures_util::FutureExt;
    let mut tokens = usage::Tokens::from_headers(response.headers());
    let media = response_media_type(response.headers());
    let sse = media == "text/event-stream";
    if !sse && !is_json_media_type(&media) {
        return tokens;
    }
    let mut bytes = Vec::new();
    // A replayed empty peek is a frame, not an error. Also cap empty
    // frames so a pathological always-ready stream cannot spin forever.
    let mut empty_frames = 0;
    let reason = loop {
        match response.chunk().now_or_never() {
            Some(Ok(None)) => break None,
            Some(Ok(Some(chunk))) if chunk.is_empty() => {
                empty_frames += 1;
                if empty_frames > 64 {
                    break Some("unreadable_error_body");
                }
                continue;
            }
            Some(Ok(Some(chunk))) => {
                let take = chunk.len().min(routes::MAX_ERROR_PEEK_BYTES - bytes.len());
                bytes.extend_from_slice(&chunk[..take]);
                if take != chunk.len() {
                    break Some("error_body_too_large");
                }
            }
            // The decoder's idle timer and the outer peek deadline race.
            // Both outcomes describe the same unfinished JSON probe.
            Some(Err(err)) if err.is_timeout() => break Some("error_body_probe_timeout"),
            Some(Err(_)) => break Some("unreadable_error_body"),
            None => break Some("error_body_probe_timeout"),
        }
    };
    if sse {
        if !tokens.observe_failed_sse(path, &bytes) && reason != Some("error_body_too_large") {
            return tokens.incomplete_because("truncated_stream");
        }
    } else if reason.is_none()
        && let Some(body) = usage::Tokens::from_failed_json(path, &bytes)
    {
        tokens.update(body);
    }
    match reason {
        Some(reason) => tokens.incomplete_because(reason),
        None => tokens,
    }
}

enum CheckedBody {
    Reply(Bytes, Value),
    PassthroughError(Bytes, usage::Tokens),
    Stream(reqwest::Response, decompress::Decoding),
    Failure(&'static str, usage::Tokens),
}

async fn read_validated_json_body(
    response: reqwest::Response,
    decoding: decompress::Decoding,
    max_bytes: usize,
    idle_timeout: Duration,
) -> Result<(Bytes, Value), &'static str> {
    let bytes = decoding.read(response, max_bytes, idle_timeout).await?;
    let parsed = serde_json::from_slice(&bytes).map_err(|_| "invalid_upstream_json")?;
    Ok((bytes, parsed))
}

async fn check_upstream_body(
    response: reqwest::Response,
    decoding: decompress::Decoding,
    idle_timeout: Duration,
    path: &str,
    sse: bool,
    has_backup: bool,
    mode: Option<bridge::Mode>,
) -> CheckedBody {
    let mut tokens = usage::Tokens::from_headers(response.headers());
    if sse {
        return check_first_sse(response, decoding, idle_timeout, path, tokens).await;
    }
    let inspect = response.status() == StatusCode::OK;
    let (mut bytes, mut parsed) =
        match read_validated_json_body(response, decoding, MAX_JSON_BODY_BYTES, idle_timeout).await
        {
            Ok(body) => body,
            Err(reason) => return CheckedBody::Failure(reason, tokens.incomplete()),
        };
    if inspect && let Some(status) = routes::wrapped_error_status(&parsed) {
        let body = usage::Tokens::from_failed_json(path, &bytes).unwrap_or_default();
        return if !has_backup || status == StatusCode::BAD_REQUEST {
            CheckedBody::PassthroughError(bytes, body)
        } else {
            tokens.update(body);
            CheckedBody::Failure("upstream_error_in_200", tokens)
        };
    }
    if matches!(
        mode,
        Some(bridge::Mode::GeminiToMessages | bridge::Mode::GeminiToChat)
    ) && sse::has_shadowed_error(&bytes, &parsed)
    {
        tokens.update(usage::Tokens::from_json(&parsed));
        return CheckedBody::Failure("invalid_bridge_json", tokens);
    }
    if path.split('?').next() == Some("/v1/messages")
        && usage::number_message_usage(&mut parsed, false)
    {
        bytes = serde_json::to_vec(&parsed).expect("JSON value").into();
    }
    CheckedBody::Reply(bytes, parsed)
}

// Only the first complete event can reject an attempt before downstream
// headers commit. Replay every byte on ordinary output, timeout or truncation.
async fn check_first_sse(
    response: reqwest::Response,
    decoding: decompress::Decoding,
    idle_timeout: Duration,
    path: &str,
    mut tokens: usage::Tokens,
) -> CheckedBody {
    let mut rebuilt = axum::http::Response::builder()
        .status(response.status())
        .version(response.version());
    *rebuilt.headers_mut().unwrap() = response.headers().clone();
    let mut stream = Box::pin(decoding.stream(
        response,
        idle_timeout,
        Some(decompress::MAX_SSE_DECOMPRESSED_BYTES),
    ));
    let deadline = tokio::time::Instant::now() + idle_timeout.min(Duration::from_secs(1));
    let mut prefix = Vec::new();
    let mut tail = None;
    let mut line_empty = true;
    let mut cr = false;
    let mut first_line_complete = false;
    let mut eof = false;
    'probe: while prefix.len() < routes::MAX_ERROR_PEEK_BYTES {
        let chunk = match tokio::time::timeout_at(deadline, stream.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(err))) => {
                tail = Some(Err(err));
                break;
            }
            Ok(None) => {
                eof = true;
                break;
            }
            Err(_) => break,
        };
        for (i, &byte) in chunk.iter().enumerate() {
            prefix.push(byte);
            let newline = matches!(byte, b'\r' | b'\n');
            if newline && !first_line_complete {
                first_line_complete = true;
                if matches!(prefix.trim_ascii_start().first(), Some(b'{' | b'[')) {
                    tail = Some(Ok(chunk.slice(i + 1..)));
                    break 'probe;
                }
            }
            if newline && line_empty && !(cr && byte == b'\n') {
                if let Some(data) = bridge::extract_sse_data(&prefix)
                    && let Ok(value) = serde_json::from_str::<Value>(&data)
                    && routes::wrapped_error_status(&value) == Some(StatusCode::BAD_GATEWAY)
                {
                    if let Some(body) = usage::Tokens::from_failed_json(path, data.as_bytes()) {
                        tokens.update(body);
                    }
                    return CheckedBody::Failure("upstream_error_in_200", tokens);
                }
                tail = Some(Ok(chunk.slice(i + 1..)));
                break 'probe;
            }
            cr = byte == b'\r';
            line_empty = newline;
            if prefix.len() == routes::MAX_ERROR_PEEK_BYTES {
                tail = Some(Ok(chunk.slice(i + 1..)));
                break 'probe;
            }
        }
    }
    // A bare error is complete at its line ending or a clean EOF. A timeout
    // or a full peek buffer alone never makes a partial line replayable.
    if (eof || first_line_complete)
        && let Some((value, StatusCode::BAD_GATEWAY)) = sse::bare_error(&prefix)
    {
        if let Some(body) =
            usage::Tokens::from_failed_json(path, &serde_json::to_vec(&value).expect("JSON value"))
        {
            tokens.update(body);
        }
        return CheckedBody::Failure("upstream_error_in_200", tokens);
    }
    let chunks = futures_util::stream::iter([Ok(Bytes::from(prefix))])
        .chain(futures_util::stream::iter(tail))
        .chain(stream);
    let mut response: reqwest::Response = rebuilt
        .body(reqwest::Body::wrap_stream(chunks))
        .unwrap()
        .into();
    // prepare already removed the content coding before the probe.
    let identity = decompress::prepare(response.headers_mut(), false, true).expect("decoded SSE");
    CheckedBody::Stream(response, identity)
}

fn observability_provider_key(
    provider_name: &str,
    model: &str,
    target: &Url,
    is_plugin_route: bool,
) -> String {
    if is_plugin_route {
        format!("plugin/{model}@{}", target.origin().ascii_serialization())
    } else {
        provider_name.to_owned()
    }
}

enum UpstreamOutcome {
    Streaming(reqwest::Response, decompress::Decoding),
    BufferedJson {
        wrapped_error: bool,
        status: StatusCode,
        headers: HeaderMap,
        bytes: Bytes,
        completed_response: Option<Value>,
        upstream_tokens: usage::Tokens,
    },
}

fn all_accounts_in_cooldown_response(
    group: Option<&str>,
    retry_after_secs: u64,
    skipped_targets: &[String],
    preparation_failure: Option<&'static str>,
) -> Response {
    let scope = group.map_or_else(|| "the target pool".to_owned(), |g| format!("group '{g}'"));
    let msg = match preparation_failure {
        Some(reason) => format!(
            "Magpie-Rust: eligible accounts in {scope} are cooling down. Another target could not handle this request ({reason}). Retry after {retry_after_secs}s."
        ),
        None => format!(
            "Magpie-Rust: all accounts in {scope} are cooling down; retry after {retry_after_secs}s."
        ),
    };
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        [("retry-after", retry_after_secs.to_string())],
        Json(json!({
            "type": "error",
            "error": {
                "type": "rate_limit_error",
                "code": "all_accounts_in_cooldown",
                "reason": "all_accounts_in_cooldown",
                "retry_after_seconds": retry_after_secs,
                "message": msg,
            }
        })),
    )
        .into_response();
    if !skipped_targets.is_empty()
        && let Ok(val) = skipped_targets.join(",").parse()
    {
        response
            .headers_mut()
            .insert("x-magpie-skipped-targets", val);
    }
    response
        .extensions_mut()
        .insert(status::Rejected("all_accounts_in_cooldown"));
    response
}

#[allow(clippy::too_many_arguments)]
fn record_upstream_body_failure(
    state: &Gateway,
    tokens: usage::Tokens,
    method: &Method,
    route: &str,
    estimate: u64,
    attempts: u32,
    req_started: Instant,
    task_id: Option<String>,
    ticket: Option<task::Ticket>,
    mut ledger_ctx: ledger::RecordContext,
    active_mode: Option<bridge::Mode>,
    group_members: usize,
    invalid_field: Option<&str>,
    reason: &'static str,
    did_failover: bool,
    failover_from: Option<String>,
    failover_reason: Option<String>,
    redacted_count: u64,
    did_oauth_refresh: bool,
    failover_diag_headers: &[(&'static str, String)],
) -> Response {
    let duration_ms = req_started.elapsed().as_secs_f64() * 1000.0;
    ledger_ctx.ttfb_ms = Some((duration_ms * 1000.0).round() / 1000.0);
    state.usage_ledger.record_reported_completion(
        &ledger_ctx,
        StatusCode::BAD_GATEWAY.as_u16(),
        true,
        0,
        tokens,
        duration_ms,
    );
    if let Some(t) = ticket {
        state.tasks.record_output(t, 0, tokens);
    }
    let mut flags = Vec::new();
    if did_failover {
        flags.push("failover".to_owned());
    }
    if redacted_count > 0 {
        flags.push("redacted".to_owned());
    }
    if did_oauth_refresh {
        flags.push("oauth_refresh".to_owned());
    }
    state.requests.push_trace(
        status::TraceStart {
            inflight_id: None,
            method: method.as_str().to_owned(),
            path: public_path(route).to_owned(),
            client: ledger_ctx.client.clone(),
            agent: ledger_ctx.agent.clone(),
            request_model: ledger_ctx.request_model.clone(),
            provider: Some(ledger_ctx.provider.clone()),
            routed_model: ledger_ctx.model.clone(),
            account: ledger_ctx.account.clone(),
            group: ledger_ctx.group.clone(),
            status: StatusCode::BAD_GATEWAY.as_u16(),
            ttfb_ms: duration_ms,
            reason: Some(reason),
            task: task_id,
            failover_from: failover_from.clone(),
            failover_reason: failover_reason.clone(),
            flags,
        },
        true,
    );
    log(
        route,
        StatusCode::BAD_GATEWAY,
        estimate,
        attempts,
        Some(reason),
    );
    let mut resp = if let Some(mode) = active_mode {
        if reason == "invalid_upstream_content_type" {
            bridge::mismatch(mode, true, group_members)
        } else {
            let (code, detail) = match reason {
                "invalid_responses_sse" => (
                    "upstream_stream_malformed",
                    "upstream event stream ended early or contained invalid events. Check the provider and retry.".to_owned(),
                ),
                "invalid_bridge_json" => (
                    "upstream_body_invalid",
                    format!("upstream JSON has a missing or invalid field: {}. Check the model and provider protocol.", invalid_field.unwrap_or("output")),
                ),
                "invalid_upstream_json" => (
                    "upstream_body_invalid",
                    "upstream returned invalid JSON. Check the provider endpoint and retry.".to_owned(),
                ),
                _ => (
                    "upstream_body_invalid",
                    format!("could not read the upstream response ({reason}). Check the provider settings and retry."),
                ),
            };
            bridge::diagnostic(mode, StatusCode::BAD_GATEWAY, code, &detail, group_members)
        }
    } else {
        failure(
            StatusCode::BAD_GATEWAY,
            reason,
            attempts.into(),
            attempts.into(),
            "attempts",
        )
    };
    if did_failover {
        if let Some(ref from) = failover_from
            && let Ok(val) = from.parse()
        {
            resp.headers_mut().insert("x-magpie-failover-from", val);
        }
        if let Some(ref reason) = failover_reason
            && let Ok(val) = reason.parse()
        {
            resp.headers_mut().insert("x-magpie-failover-reason", val);
        }
    }
    for (name, value) in failover_diag_headers {
        if let Ok(val) = value.parse() {
            resp.headers_mut().insert(*name, val);
        }
    }
    resp.extensions_mut().insert(status::TraceRecorded);
    resp
}

fn routing_token_estimate(value: Option<&Value>, raw: &[u8]) -> u64 {
    fn text_tokens(text: &str) -> u64 {
        let mut total = 0u64;
        let mut ascii_run = 0usize;
        for ch in text.chars() {
            if ch.is_ascii() {
                ascii_run += 1;
            } else {
                total += ascii_run.div_ceil(4) as u64;
                ascii_run = 0;
                total += 1;
            }
        }
        total + ascii_run.div_ceil(4) as u64
    }
    fn walk(v: &Value) -> u64 {
        match v {
            Value::String(s) => text_tokens(s),
            Value::Array(a) => a.iter().map(walk).sum(),
            Value::Object(o) => o.values().map(walk).sum(),
            _ => 0,
        }
    }
    value
        .map(walk)
        .unwrap_or_else(|| text_tokens(&String::from_utf8_lossy(raw)))
}

/// Why the intent classifier gave no label. Each reason is a fixed word:
/// the log and `/api/status` never carry the key, the prompt or the reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClassifierFailure {
    /// `group.classifier` names no usable provider (missing, disabled, a
    /// group, not imported) or the provider's base URL is invalid.
    Unavailable,
    Timeout,
    Connect,
    Request,
    /// The classifier answered with an HTTP error status.
    Status(u16),
    ReplyTooLarge,
    /// The reply was not JSON or carried no label text.
    ReplyUnreadable,
    /// The reply's text is none of the group's intents.
    UnknownLabel,
}

impl ClassifierFailure {
    fn reason(self) -> std::borrow::Cow<'static, str> {
        use std::borrow::Cow::{Borrowed, Owned};
        match self {
            Self::Unavailable => Borrowed("classifier_unavailable"),
            Self::Timeout => Borrowed("timeout"),
            Self::Connect => Borrowed("connect_failed"),
            Self::Request => Borrowed("request_failed"),
            Self::Status(code) => Owned(format!("http_{code}")),
            Self::ReplyTooLarge => Borrowed("reply_too_large"),
            Self::ReplyUnreadable => Borrowed("reply_unreadable"),
            Self::UnknownLabel => Borrowed("unknown_label"),
        }
    }

    fn of_send(err: &reqwest::Error) -> Self {
        if err.is_timeout() {
            Self::Timeout
        } else if err.is_connect() {
            Self::Connect
        } else {
            Self::Request
        }
    }
}

/// Classifier failures since start: a count and the latest one, shown in
/// `/api/status`, so a fallback to declaration order is not mistaken for
/// ordinary routing.
#[derive(Default)]
struct ClassifierFailures {
    inner: std::sync::Mutex<(u64, Option<Value>)>,
}

impl ClassifierFailures {
    /// Logs one failure as a warn event and keeps it as the latest. Names the
    /// group, the classifier spec and the first member the request falls back
    /// to; never the key, the prompt or the classifier's reply.
    fn record(
        &self,
        reg: &registry::Registry,
        group: &str,
        failure: ClassifierFailure,
        route: &str,
        fallback: Option<&str>,
    ) {
        let classifier = reg.groups.get(group).and_then(|g| g.classifier.clone());
        let event = json!({
            "event": "intent_classifier_failed",
            "level": "warn",
            "time_unix_ms": share::now_unix_ms(),
            "group": group,
            "classifier": classifier,
            "reason": failure.reason(),
            "route": route,
            "fallback": fallback,
            "detail": "no intent label; routing falls back to declaration order",
        });
        paths::write_stderr_json(&event);
        let mut inner = self.inner.lock().expect("classifier failures poisoned");
        inner.0 += 1;
        inner.1 = Some(event);
    }

    fn snapshot(&self) -> Value {
        let inner = self.inner.lock().expect("classifier failures poisoned");
        json!({"count": inner.0, "last": inner.1})
    }
}

/// Asks the group's classifier for the current turn's intent. `Ok(None)`:
/// the group has no intent rules or no classifier, so nothing was asked.
async fn classify_group_intent(
    client: &reqwest::Client,
    reg: &registry::Registry,
    group_name: &str,
    text: &str,
    privacy: Option<&privacy::PrivacyVault>,
) -> Result<Option<String>, ClassifierFailure> {
    use ClassifierFailure as F;
    let Some(group) = reg.groups.get(group_name) else {
        return Ok(None);
    };
    let labels: Vec<&str> = group
        .rules
        .iter()
        .filter_map(|r| r.intent.as_deref())
        .filter(|s| !s.trim().is_empty())
        .collect();
    if labels.is_empty() {
        return Ok(None);
    }
    let Some(classifier) = group.classifier.as_deref() else {
        return Ok(None);
    };
    let (provider_name, model) = classifier.split_once('/').ok_or(F::Unavailable)?;
    if provider_name == "group" || provider_name == group_name {
        return Err(F::Unavailable);
    }
    let provider = reg
        .providers
        .get(provider_name)
        .ok_or(F::Unavailable)?
        .clone();
    if !provider.enabled || !reg.permits_imported(provider_name, model) {
        return Err(F::Unavailable);
    }
    let path = match provider.protocol {
        registry::Protocol::Anthropic => "/v1/messages",
        registry::Protocol::Openai => "/v1/chat/completions",
        registry::Protocol::OpenaiResponses => "/v1/responses",
    };
    // Join as every other request does: `Url::join` would drop the base's
    // last path segment (`https://host/api` became `https://host/v1/...`)
    // and keep `/v1` under a versioned base such as `/api/paas/v4`.
    let base = upstream_url(&provider.base_url).map_err(|_| F::Unavailable)?;
    let url = registry::join_upstream_url(&base, path);
    let safe_text: std::borrow::Cow<'_, str> = match privacy {
        Some(vault) if !provider.privacy.skips_redaction() => {
            std::borrow::Cow::Owned(vault.redact_display(text))
        }
        _ => std::borrow::Cow::Borrowed(text),
    };
    let prompt = format!(
        "Choose exactly one label from [{}]. Reply with that label only.\n{}",
        labels.join(", "),
        safe_text
    );
    let payload = match provider.protocol {
        registry::Protocol::Anthropic | registry::Protocol::Openai => {
            json!({"model":model,"max_tokens":32,"messages":[{"role":"user","content":prompt}]})
        }
        registry::Protocol::OpenaiResponses => {
            json!({"model":model,"max_output_tokens":32,"input":prompt})
        }
    };
    // The gateway client applies the configured upstream proxy and never
    // follows redirects; the classifier gets its own short deadline.
    let mut req = client
        .post(url)
        .timeout(CLASSIFIER_TIMEOUT)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&payload).map_err(|_| F::Request)?);
    if provider.protocol == registry::Protocol::Anthropic {
        req = req.header("anthropic-version", "2023-06-01");
    }
    if let Some(key) = provider.resolve_api_key() {
        req = if provider.protocol == registry::Protocol::Anthropic {
            req.header("x-api-key", key)
        } else {
            req.bearer_auth(key)
        };
    }
    let response = req.send().await.map_err(|e| F::of_send(&e))?;
    let status = response.status();
    if !status.is_success() {
        return Err(F::Status(status.as_u16()));
    }
    let bytes = response.bytes().await.map_err(|e| F::of_send(&e))?;
    if bytes.len() > 32 * 1024 {
        return Err(F::ReplyTooLarge);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| F::ReplyUnreadable)?;
    let raw = classifier_reply_text(&value).ok_or(F::ReplyUnreadable)?;
    labels
        .into_iter()
        .find(|label| raw == *label)
        .map(|label| Some(label.to_owned()))
        .ok_or(F::UnknownLabel)
}

const CLASSIFIER_TIMEOUT: Duration = Duration::from_secs(2);

/// The label text of a classifier reply in the provider's own shape:
/// Messages `content[0].text`, Chat `choices[0].message.content`, Responses
/// `output_text` or the first `output_text` part of its `output` items.
fn classifier_reply_text(value: &Value) -> Option<&str> {
    value["content"][0]["text"]
        .as_str()
        .or_else(|| value["choices"][0]["message"]["content"].as_str())
        .or_else(|| value["output_text"].as_str())
        .or_else(|| {
            value["output"].as_array()?.iter().find_map(|item| {
                item["content"].as_array()?.iter().find_map(|part| {
                    (part["type"] == "output_text").then(|| part["text"].as_str())?
                })
            })
        })
        .or_else(|| value["text"].as_str())
        .map(str::trim)
}

/// Text of the current user turn, for the intent classifier only.
///
/// Messages: the last `user` message (a trailing assistant prefill is
/// skipped), as a string or its top-level `text` blocks. Responses: `input`
/// as a string, or the last item when it is a user message. When the current
/// turn carries only tool results (`tool_result` blocks, or a trailing
/// `function_call_output`), there is no user text and nothing is sent:
/// earlier history and tool content never reach the classifier.
fn latest_user_text(value: &Value) -> Option<String> {
    fn join_text(blocks: &[Value], kinds: &[&str]) -> String {
        blocks
            .iter()
            .filter(|b| {
                b.get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|t| kinds.contains(&t))
            })
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    }
    let text = if let Some(messages) = value.get("messages").and_then(Value::as_array) {
        let message = messages
            .iter()
            .rev()
            .find(|m| m.get("role").and_then(Value::as_str) != Some("assistant"))?;
        if message.get("role").and_then(Value::as_str) != Some("user") {
            return None;
        }
        match message.get("content")? {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => join_text(blocks, &["text"]),
            _ => return None,
        }
    } else {
        match value.get("input")? {
            Value::String(s) => s.clone(),
            Value::Array(items) => {
                let item = items.last()?;
                let is_message = item
                    .get("type")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == "message");
                if !is_message || item.get("role").and_then(Value::as_str) != Some("user") {
                    return None;
                }
                match item.get("content")? {
                    Value::String(s) => s.clone(),
                    Value::Array(blocks) => join_text(blocks, &["input_text", "text"]),
                    _ => return None,
                }
            }
            _ => return None,
        }
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(4096).collect())
}

/// Prepared candidates, whether they came from a group, skipped-target
/// diagnostics, and the cursor that enters route groups lazily.
type PoolDispatch = (
    Vec<PreparedCandidate>,
    bool,
    Vec<String>,
    Option<registry::RouteCursor>,
);

/// Enters the route groups of the candidate about to be attempted at
/// `idx`. A round-robin group allocates its turn here, once per request;
/// the untried tail `prepared[idx..]` is then reordered to the allocated
/// order, which can put a sibling at `idx`, so repeat until no new turn is
/// allocated. Already-tried candidates never move, slow-demoted members stay
/// behind healthy ones, and the stable sort keeps each target's key order.
fn enter_route_groups(
    cursor: &mut registry::RouteCursor,
    store: &registry::RegistryStore,
    prepared: &mut [PreparedCandidate],
    idx: usize,
) {
    while let Some(leaf) = prepared[idx].route_leaf
        && cursor.enter_leaf(leaf, store)
    {
        let order = cursor.order(store);
        let mut rank = vec![usize::MAX; cursor.leaves().len()];
        for (pos, leaf) in order.into_iter().enumerate() {
            rank[leaf] = pos;
        }
        prepared[idx..].sort_by_key(|c| (c.demoted, c.route_leaf.map_or(usize::MAX, |l| rank[l])));
    }
}

async fn proxy(State(state): State<Arc<Gateway>>, request: Request) -> Response {
    let req_started = Instant::now();
    // Register before body parsing, upstream I/O, or failover. The guard is
    // transferred to the response report for streaming lifetime ownership.
    let mut in_flight_guard = Some(state.in_flight.enter("routing", "Generic"));
    let (mut parts, body) = request.into_parts();
    let raw_route = parts.uri.path();
    let (path_agent, route) = strip_agent_prefix(raw_route);
    let reg_snap = state.registry.snapshot();
    let peer_is_loopback = parts
        .extensions
        .get::<axum::extract::ConnectInfo<SocketAddr>>()
        .is_none_or(|info| info.0.ip().is_loopback());
    let share_active = state.share_enabled(&reg_snap);
    let require_local = state.require_key_local(&reg_snap);
    let extracted_key = share::extract_caller_key(&parts.headers);
    let explicit_caller_key = extracted_key
        .as_ref()
        .is_some_and(|(k, src)| *src == share::KeySource::XMagpieKey || k.starts_with("mgp_"));
    let must_auth = (share_active && (!peer_is_loopback || require_local)) || explicit_caller_key;
    if !must_auth
        && let Err(message) =
            proxy_origin::check(&parts.headers, &parts.uri, &state.config.proxy_origins)
    {
        return caller_auth_error(
            StatusCode::FORBIDDEN,
            "untrusted_proxy_request",
            message.into(),
        );
    }
    let mut authenticated_caller: Option<share::CallerKey> = None;
    let mut strip_key_source: Option<share::KeySource> = None;
    if must_auth {
        let Some((raw_key, src)) = extracted_key else {
            log(
                route,
                StatusCode::UNAUTHORIZED,
                0,
                0,
                Some("invalid_caller_key"),
            );
            return caller_auth_error(
                StatusCode::UNAUTHORIZED,
                "invalid_caller_key",
                "missing caller key. Create one with `magpie-rust key add <name>` and pass it via `Authorization: Bearer <key>`, `x-api-key`, or `x-magpie-key`.".into(),
            );
        };
        let Some(caller) = share::verify_caller_key(&reg_snap.caller_keys, &raw_key) else {
            log(
                route,
                StatusCode::UNAUTHORIZED,
                0,
                0,
                Some("invalid_caller_key"),
            );
            return caller_auth_error(
                StatusCode::UNAUTHORIZED,
                "invalid_caller_key",
                "invalid caller key. Check active keys with `magpie-rust key list` or create one with `magpie-rust key add <name>`.".into(),
            );
        };
        // Reject exhausted callers before reading a potentially large body.
        if (caller.daily_tokens.is_some() || caller.monthly_usd.is_some())
            && let Err(response) = state.caller_reservations.check(&state, caller, route, None)
        {
            return response;
        }
        authenticated_caller = Some(caller.clone());
        strip_key_source = Some(src);
    }

    let restricted = authenticated_caller
        .as_ref()
        .filter(|c| !c.models.is_empty());
    let (path_agent, route, path_model) = if let Some(caller) = restricted {
        let (agent, route) = split_agent_path(raw_route);
        let Ok(model) = restricted_route_model(&parts.method, route) else {
            return caller_model_forbidden(route, 0, caller);
        };
        (agent, route, model)
    } else {
        (path_agent, route, None)
    };

    // Codex probes Responses over WebSocket before falling back to HTTP SSE.
    // Reject the unsupported upgrade before retries exhaust the duplicate budget.
    if parts.method == Method::GET
        && route == "/v1/responses"
        && parts
            .headers
            .get(header::UPGRADE)
            .is_some_and(|value| value.as_bytes().eq_ignore_ascii_case(b"websocket"))
    {
        return (
            StatusCode::UPGRADE_REQUIRED,
            [(header::UPGRADE, "HTTP/1.1")],
        )
            .into_response();
    }

    let header_agent = parts
        .headers
        .get("x-magpie-agent")
        .or_else(|| parts.headers.get(legacy::LEGACY_AGENT_HEADER))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let explicit_agent = header_agent.or_else(|| path_agent.map(str::to_owned));
    if parts.method == Method::GET && route == "/v1/models" {
        let direct = if !share_active
            && state.listen.ip().is_loopback()
            && !reg_snap.providers.contains_key("plugin")
        {
            state.plugins.models().await
        } else {
            Ok(Vec::new())
        };
        if let Some(resp) = models_list_response(
            direct.as_deref().unwrap_or_default(),
            &reg_snap,
            explicit_agent.as_deref(),
            &parts.headers,
            parts.uri.query(),
        ) {
            log(route, StatusCode::OK, 0, 0, None);
            return resp;
        }
        if let Err(response) = direct {
            return response;
        }
    }
    let raw_path = parts
        .uri
        .path_and_query()
        .map_or("/", |value| value.as_str());
    let path = if path_agent.is_some() {
        let prefix_len = raw_route.len() - route.len();
        &raw_path[prefix_len..]
    } else {
        raw_path
    };
    let resolved_agent = explicit_agent
        .clone()
        .unwrap_or_else(|| infer_agent(route, &parts.headers).to_owned());
    let user_agent = parts
        .headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let client_name =
        observability::normalize_client(&resolved_agent, user_agent.as_deref()).to_owned();
    if let Some(guard) = &in_flight_guard {
        guard.set_client_agent(&client_name, &resolved_agent);
    }

    let caller_scope = task::caller_scope(&parts.headers, authenticated_caller.as_ref());
    let privacy_on_entry = state.privacy_enabled(&reg_snap);
    let task_key = match task::label(&parts.headers) {
        Ok(label) => label.map(|id| {
            let display = if privacy_on_entry {
                state.privacy.redact_display(&id)
            } else {
                id.clone()
            };
            task::scoped_id_with_display(&caller_scope, &id, display)
        }),
        Err(()) => {
            let reason = "invalid_task_id";
            log(route, REJECTED, 0, 0, Some(reason));
            return failure(REJECTED, reason, 0, 64, "characters");
        }
    };
    let task_id_str = task_key.as_ref().map(|(_, id)| id.clone());
    let limit = state.config.max_request_bytes;
    let json_upload = parts.method == Method::POST
        && matches!(
            route,
            "/v1/messages" | "/v1/chat/completions" | "/v1/responses" | RESPONSES_COMPACT
        );
    let limit_status = if json_upload {
        StatusCode::PAYLOAD_TOO_LARGE
    } else {
        REJECTED
    };
    let declared = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if let Some(size) = declared.filter(|size| *size > limit) {
        return body_failure(route, limit_status, "request_bytes_exceeded", size, limit);
    }
    let decode_upload = json_upload || restricted.is_some();
    let encoding = if decode_upload {
        match request_encoding::encoding(&parts.headers) {
            Ok(value) => value,
            Err(_) => {
                if let Some(caller) = restricted {
                    return caller_model_forbidden(route, 0, caller);
                }
                return body_failure(
                    route,
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "unsupported_request_encoding",
                    0,
                    limit,
                );
            }
        }
    } else {
        None
    };
    // Reserve known identity lengths before polling the body. Only clients
    // waiting for 100 Continue can reliably avoid sending the upload. For
    // eager senders preserve validation errors before reporting contention.
    let task_refusal = |bytes: u64| {
        task_key
            .as_ref()
            .filter(|_| route != "/v1/messages/count_tokens")
            .and_then(|task| {
                state
                    .tasks
                    .preflight(
                        task,
                        bytes,
                        state.config.max_task_requests.into(),
                        state.config.max_task_input_bytes,
                    )
                    .err()
            })
    };
    let busy_response = |bytes: u64| {
        if let Some((reason, count, cap, unit)) = task_refusal(bytes) {
            return failure(REJECTED, reason, count, cap, unit);
        }
        request_busy(route, "request_body_busy", body_room_bytes(limit))
    };
    let expects_continue = parts
        .headers
        .get(header::EXPECT)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"100-continue"));
    let mut body_permit = None;
    if let Some(size) = declared.filter(|size| encoding.is_none() && *size >= BODY_ROOM_FREE) {
        let room = &state.body_room;
        body_permit = room.clone().try_acquire_many_owned(size as u32).ok();
        // Wait only before reading. Do not retain decoded or chunked
        // bodies in this queue or delay an already exhausted task. A
        // client waiting for 100 Continue sends nothing more until let in,
        // so its FIN or RST shows on the socket and ends its wait. Others
        // wait, blind to a disconnect, only when the operator chose it.
        let peer = parts
            .extensions
            .get::<http_server::PeerSocket>()
            .filter(|_| expects_continue);
        let blind_ok = state.config.body_room_wait_eager_uploads;
        if body_permit.is_none()
            && state.config.body_room_wait_ms > 0
            && (peer.is_some() || blind_ok)
            && task_refusal(size).is_none()
            && let Ok(_waiting) = state.body_room_waiters.try_acquire()
        {
            match wait_for_body_room(
                room,
                size as u32,
                Duration::from_millis(state.config.body_room_wait_ms),
                peer,
                blind_ok,
                &state.shutdown,
            )
            .await
            {
                RoomWait::Taken(permit) => body_permit = Some(permit),
                RoomWait::NoRoom => {}
                RoomWait::ClientGone => {
                    let mut response = body_failure(
                        route,
                        StatusCode::BAD_REQUEST,
                        "request_client_closed",
                        size,
                        limit,
                    );
                    response
                        .headers_mut()
                        .insert(header::CONNECTION, HeaderValue::from_static("close"));
                    return response;
                }
                RoomWait::ShuttingDown => {
                    let mut response = request_busy(route, "gateway_shutting_down", 0);
                    response
                        .headers_mut()
                        .insert(header::CONNECTION, HeaderValue::from_static("close"));
                    return response;
                }
            }
        }
        if body_permit.is_none() && (expects_continue || size > BODY_ROOM_FREE) {
            if !expects_continue {
                drain_rejected_upload(body.into_data_stream(), size as usize).await;
            }
            return busy_response(size);
        }
    }
    let mut room = BodyRoomGuard::new(state.body_room.clone(), body_permit);
    let mut stream = body.into_data_stream();
    let body = match read_request_body(&mut stream, limit as usize, &mut room).await {
        Err(RequestBodyError::Busy(size)) => {
            drop(room);
            drain_rejected_upload(stream, limit as usize - size).await;
            return busy_response(size as u64);
        }
        Ok(body) => body,
        Err(RequestBodyError::Limit) => {
            return body_failure(
                route,
                limit_status,
                "request_bytes_exceeded",
                limit + 1,
                limit,
            );
        }
        Err(RequestBodyError::Timeout) => {
            return body_failure(
                route,
                StatusCode::REQUEST_TIMEOUT,
                "request_body_timeout",
                0,
                http_server::client_read_timeout().as_secs(),
            );
        }
        Err(RequestBodyError::Read) => {
            return body_failure(
                route,
                StatusCode::BAD_REQUEST,
                "request_body_error",
                0,
                limit,
            );
        }
    };
    if decode_upload {
        parts.headers.remove(header::CONTENT_ENCODING);
    }
    let body = if let Some(encoding) = encoding {
        use request_encoding::DecodeError;
        if !room.reserve(body.len()) {
            return busy_response(body.len() as u64);
        }
        let decoded = match state.decoders.decode_reserved(encoding, body, room).await {
            Ok((bytes, decoded_room)) => {
                room = decoded_room;
                bytes
            }
            Err(DecodeError::Room(size)) => return busy_response(size as u64),
            Err(DecodeError::Limit) => {
                return body_failure(
                    route,
                    limit_status,
                    "request_bytes_exceeded",
                    limit + 1,
                    limit,
                );
            }
            Err(DecodeError::Busy) => return request_busy(route, "request_decoder_busy", limit),
            Err(_) => {
                if let Some(caller) = restricted {
                    return caller_model_forbidden(route, 0, caller);
                }
                let reason = match encoding {
                    request_encoding::Encoding::Gzip => "invalid_request_gzip",
                    request_encoding::Encoding::Zstd => "invalid_request_zstd",
                };
                return body_failure(route, REJECTED, reason, 0, limit);
            }
        };
        for name in [
            header::CONTENT_LENGTH,
            header::TRANSFER_ENCODING,
            header::TRAILER,
        ] {
            parts.headers.remove(name);
        }
        decoded
    } else {
        body
    };
    let estimate = body.len() as u64;
    // At exactly the free-prefix boundary preserve syntax errors for eager
    // uploads. Never build a JSON tree, count tokens or dispatch without room.
    if !room.reserve(body.len()) {
        if json_upload
            && restricted.is_none()
            && let Err(err) = serde_json::from_slice::<serde::de::IgnoredAny>(&body)
        {
            return invalid_json_failure(
                "invalid_request_json",
                invalid_json_detail(route, &body, &err),
                estimate,
            );
        }
        return busy_response(estimate);
    }
    let privacy_on = state.privacy_enabled(&reg_snap);
    let gemini_route = gemini::parse_route(route);
    let provider_route = json_upload || (parts.method == Method::POST && gemini_route.is_some());
    // Require an unambiguous model before validation, duplicate admission, or
    // agent rewrites. Only provider/plugin dispatch can authorize a resolved spec.
    if let Some(caller) = restricted {
        #[derive(serde::Deserialize)]
        struct RequestedModel {
            model: String,
        }
        let model = path_model.map(str::to_owned).or_else(|| {
            // Struct deserialization rejects duplicate model fields, but also
            // accepts positional arrays unless we require an object here.
            if body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
                return None;
            }
            serde_json::from_slice::<RequestedModel>(&body)
                .ok()
                .map(|v| v.model)
        });
        let Some(name) = model.as_deref().filter(|name| !name.trim().is_empty()) else {
            return caller_model_forbidden(route, estimate, caller);
        };
        if !provider_route && !caller.allows_model(None, Some(name)) {
            return caller_model_forbidden(route, estimate, caller);
        }
    }
    if route == "/v1/messages/count_tokens" {
        return count_tokens::respond(&parts.method, &body, authenticated_caller.as_ref());
    }
    let body = if let Some(agent @ ("kimi-primary" | "kimi-secondary")) = path_agent
        && route == "/v1/chat/completions"
        && parts.method == Method::POST
    {
        let Some(roles) = &state.kimi_roles else {
            return failure(
                StatusCode::BAD_REQUEST,
                "kimi_roles_not_configured",
                0,
                0,
                "request",
            );
        };
        if explicit_agent.as_deref() != Some(agent) {
            return failure(
                StatusCode::BAD_REQUEST,
                "kimi_agent_mismatch",
                0,
                0,
                "request",
            );
        }
        let role = if agent == "kimi-primary" {
            kimi_desktop::Role::Primary
        } else {
            kimi_desktop::Role::Secondary
        };
        match roles.prepare(role, agent, &body, &reg_snap) {
            Ok(out) if out.len() as u64 <= limit => Bytes::from(out),
            Ok(_) => {
                return body_failure(route, REJECTED, "request_bytes_exceeded", estimate, limit);
            }
            Err(code) => return failure(StatusCode::BAD_REQUEST, code, 0, 0, "request"),
        }
    } else {
        body
    };
    let mut parsed_json_body: Option<Value> = None;
    let mut raw_json_index: Option<RawObjectIndex> = None;
    let mut has_duplicate_keys = false;
    if parts.method == Method::POST
        && matches!(
            route,
            "/v1/messages" | "/v1/chat/completions" | "/v1/responses" | RESPONSES_COMPACT
        )
    {
        if body.iter().all(u8::is_ascii_whitespace) {
            let reason = "invalid_request_json";
            log(route, REJECTED, estimate, 0, Some(reason));
            return invalid_json_failure(
                reason,
                format!("request body for POST {route} is empty; expected a JSON object."),
                estimate,
            );
        }
        if state.guard.is_some()
            || (state.middleware.is_some() && raw_route == "/v1/chat/completions" && privacy_on)
        {
            match block_patterns::parse_json_checking_duplicates(&body) {
                Ok((val, dup)) if val.is_object() => {
                    parsed_json_body = Some(val);
                    has_duplicate_keys = dup;
                }
                Ok(_) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        format!("request body for POST {route} must be a JSON object."),
                        estimate,
                    );
                }
                Err(err) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        invalid_json_detail(route, &body, &err),
                        estimate,
                    );
                }
            }
        } else if privacy_on || route == "/v1/responses" {
            match serde_json::from_slice::<Value>(&body) {
                Ok(val) if val.is_object() => parsed_json_body = Some(val),
                Ok(_) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        format!("request body for POST {route} must be a JSON object."),
                        estimate,
                    );
                }
                Err(err) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        invalid_json_detail(route, &body, &err),
                        estimate,
                    );
                }
            }
        } else {
            match inspect_json_object(&body) {
                Ok(idx) => raw_json_index = Some(idx),
                Err(RawJsonError::NotObject) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        format!("request body for POST {route} must be a JSON object."),
                        estimate,
                    );
                }
                Err(RawJsonError::Invalid(err)) => {
                    let reason = "invalid_request_json";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return invalid_json_failure(
                        reason,
                        invalid_json_detail(route, &body, &err),
                        estimate,
                    );
                }
            }
        }
    }
    let body = if parts.method == Method::POST
        && route == "/v1/responses"
        && parsed_json_body.as_ref().is_none_or(|v| {
            v.as_object()
                .is_some_and(|o| o.contains_key("reasoning_effort"))
        }) {
        match normalize_responses_reasoning_effort(&body) {
            Some(normalized) => {
                let normalized = Bytes::from(normalized);
                if parsed_json_body.is_some() {
                    parsed_json_body = serde_json::from_slice(&normalized).ok();
                }
                if raw_json_index.is_some() {
                    raw_json_index = inspect_json_object(&normalized).ok();
                }
                normalized
            }
            None => body,
        }
    } else {
        body
    };
    if let Some(guard) = &state.guard
        && parts.method == Method::POST
        && let Some(rejection) = guard.reject(
            route,
            &parts.headers,
            &body,
            &mut parsed_json_body,
            has_duplicate_keys,
            &state.sessions,
        )
    {
        return rejection;
    }
    if state.middleware.is_some()
        && parts.method == Method::POST
        && raw_route == "/v1/chat/completions"
        && (has_duplicate_keys || raw_json_index.as_ref().is_some_and(|idx| idx.has_dup))
    {
        return failure(
            StatusCode::BAD_REQUEST,
            "middleware_unsupported_request",
            0,
            0,
            "request",
        );
    }
    let middleware = state.middleware.as_ref().filter(|binding| {
        parts.method == Method::POST
            && raw_route == "/v1/chat/completions"
            && binding.matches(
                raw_json_index
                    .as_ref()
                    .and_then(|idx| idx.model.as_deref())
                    .or_else(|| parsed_json_body.as_ref().and_then(|v| v["model"].as_str())),
            )
    });
    let body = if let Some(binding) = middleware {
        if parts.uri.query().is_some()
            || privacy_on
            || !reg_snap.providers.is_empty()
            || !reg_snap.agent_routes.is_empty()
            || !reg_snap.plugin_routes.is_empty()
            || !reg_snap.groups.is_empty()
            || authenticated_caller.is_some()
        {
            return failure(
                StatusCode::BAD_REQUEST,
                "middleware_unsupported_route",
                0,
                0,
                "request",
            );
        }
        let edited = match binding.request(&state, &parts.headers, &body).await {
            Ok(edited) => edited,
            Err(error) => return error,
        };
        if edited != body {
            parsed_json_body = None;
            raw_json_index = None;
            if let Some(guard) = &state.guard
                && let Some(rejection) = guard.reject(
                    route,
                    &parts.headers,
                    &edited,
                    &mut parsed_json_body,
                    false,
                    &state.sessions,
                )
            {
                return rejection;
            }
        }
        edited
    } else {
        body
    };
    let estimate = estimate.max(body.len() as u64);
    if let Some(caller) = authenticated_caller
        .as_ref()
        .filter(|c| c.daily_tokens.is_some() || c.monthly_usd.is_some())
    {
        let input = routing_token_estimate(parsed_json_body.as_ref(), &body).max(1);
        // Allow the last request to start, but reserve at least one short reply.
        let output = ["max_tokens", "max_completion_tokens", "max_output_tokens"]
            .iter()
            .filter_map(|name| {
                if let Some(value) = &parsed_json_body {
                    return value.get(*name)?.as_u64();
                }
                let (_, range) = raw_json_index
                    .as_ref()?
                    .entries
                    .iter()
                    .find(|(k, _)| k == name)?;
                serde_json::from_slice::<u64>(body.get(range.clone())?).ok()
            })
            .max()
            .unwrap_or_default()
            .clamp(32, u32::MAX as u64);
        let mut amount = ReservedUsage {
            tokens: input.saturating_add(output),
            usd: 0.0,
        };
        if caller.monthly_usd.is_some() {
            let model = raw_json_index
                .as_ref()
                .and_then(|idx| idx.model.as_deref())
                .or_else(|| parsed_json_body.as_ref().and_then(|v| v["model"].as_str()))
                .unwrap_or_default();
            let (provider, model) = model.split_once('/').unwrap_or(("", model));
            amount.usd = pricing::resolve_price(&reg_snap.pricing_overrides, provider, Some(model))
                .map_or(0.001, |price| price.cost_usd(input, output))
                .max(0.000001);
        }
        match state
            .caller_reservations
            .check(&state, caller, route, Some(amount))
        {
            Ok(guard) => in_flight_guard.as_mut().unwrap().reservation = guard.map(Box::new),
            Err(response) => return response,
        }
    }

    let duplicate_key = state.duplicate_key(
        &parts.method,
        path,
        &caller_scope,
        &body,
        task_key.as_ref().map(|(key, _)| key),
    );
    let ticket = match state.tasks.admit(
        task_key.as_ref(),
        estimate,
        state.config.max_task_requests.into(),
        state.config.max_task_input_bytes,
        || state.check_duplicate(duplicate_key),
    ) {
        Ok(ticket) => ticket,
        Err((reason, count, cap, unit)) => {
            log(route, REJECTED, estimate, 0, Some(reason));
            return failure(REJECTED, reason, count, cap, unit);
        }
    };

    let event_worker = if let Some(binding) = middleware.filter(|b| b.event_enabled()) {
        match binding.open_events().await {
            Ok(worker) => Some(worker),
            Err(reason) => return plugin::gateway::error(reason),
        }
    } else {
        None
    };
    let mut headers = end_to_end_owned(parts.headers);
    headers.remove("x-magpie-user-agent");
    if local_marker(&headers, ETA_LOCAL)
        || (path_agent == Some("pi-desktop-app") && local_marker(&headers, PI_DESKTOP_LOCAL))
        || (path_agent == Some("minimax-design") && local_marker(&headers, MINIMAX_DESIGN_LOCAL))
        || (path_agent == Some("lorca") && local_marker(&headers, LORCA_LOCAL))
        || (path_agent == Some("kilo") && local_marker(&headers, KILO_LOCAL))
        || (path_agent == Some("best-agent") && local_marker(&headers, "magpie-best-agent"))
        || (path_agent == Some("meowcode") && local_marker(&headers, "magpie-meowcode"))
        || (path_agent == Some("uos-ai") && local_marker(&headers, "magpie-uos-ai"))
        || (path_agent == Some("zycode") && local_marker(&headers, "magpie-zycode"))
        || (path_agent == Some("nanobot") && local_marker(&headers, "magpie-nanobot"))
        || (path_agent == Some("uebox") && local_marker(&headers, "magpie-uebox"))
        || (path_agent == Some("cowork") && local_marker(&headers, "magpie-cowork"))
        || (path_agent == Some("junie") && local_marker(&headers, "magpie-junie"))
        || (path_agent == Some("freehand") && local_marker(&headers, "magpie-freehand"))
        || (path_agent == Some("chatcut") && local_marker(&headers, "magpie-chatcut"))
        || (path_agent == Some("openfish") && local_marker(&headers, "magpie-openfish"))
        || (path_agent == Some("pig") && local_marker(&headers, "magpie-pig"))
        || (path_agent == Some("pine") && local_marker(&headers, "magpie-pine"))
        || (path_agent == Some("finch") && local_marker(&headers, "magpie-finch"))
        || (path_agent == Some("aemeath") && local_marker(&headers, "magpie-aemeath"))
        || (path_agent == Some("reeve") && local_marker(&headers, "magpie-reeve"))
        || (path_agent == Some("wave") && local_marker(&headers, WAVE_LOCAL))
    {
        headers.remove(header::AUTHORIZATION);
    }
    if path_agent == Some("agy")
        && headers
            .get("x-goog-api-key")
            .is_some_and(|v| v == "magpie-agy")
    {
        headers.remove("x-goog-api-key");
    }
    if path_agent == Some("freehand")
        && headers
            .get("x-api-key")
            .is_some_and(|v| v == "magpie-freehand")
    {
        headers.remove("x-api-key");
    }
    let caller_ua = caller_user_agent(&headers);
    let requested_intent = headers
        .get("x-magpie-intent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    headers.remove(header::USER_AGENT);
    headers.remove(task::HEADER);
    headers.remove(legacy::LEGACY_TASK_HEADER);
    headers.remove("x-magpie-agent");
    // Intent is a local routing hint and must never reach an upstream.
    headers.remove("x-magpie-intent");
    // Privacy policy is controlled strictly by local trusted config, never by request headers.
    headers.remove("x-magpie-privacy");
    headers.remove("x-magpie-skip-privacy");
    headers.remove("x-magpie-privacy-mode");
    headers.remove("x-privacy-bypass");
    headers.remove(legacy::LEGACY_AGENT_HEADER);
    headers.remove("x-magpie-key");
    if let Some(src) = strip_key_source {
        match src {
            share::KeySource::Authorization => {
                headers.remove(header::AUTHORIZATION);
            }
            share::KeySource::XApiKey => {
                headers.remove("x-api-key");
            }
            share::KeySource::XMagpieKey => {}
        }
    }
    headers.remove(header::HOST);
    headers.remove(header::CONTENT_LENGTH);
    // Inspect SSE as plain text even if the downstream accepts compression.
    headers.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
    let idem = headers.get("idempotency-key").cloned();
    if route.starts_with("/bridge/v1/responses/") {
        let reason = "unsupported_stateful_responses";
        log(route, REJECTED, estimate, 0, Some(reason));
        return bridge::responses_reject(
            reason,
            "stateful response sub-resources (retrieve, delete, cancel, input_items) are not supported by the stateless Responses bridge",
        );
    }
    let explicit_mode = match route {
        "/bridge/v1/messages" => Some(bridge::Mode::MessagesToChat),
        "/bridge/v1/chat/completions" => Some(bridge::Mode::ChatToMessages),
        "/bridge/v1/responses" => Some(bridge::Mode::ResponsesToMessages),
        _ => None,
    };

    let request_model = gemini_route
        .as_ref()
        .map(|(m, _)| m.clone())
        .or_else(|| path_model.map(str::to_owned))
        .or_else(|| raw_json_index.as_ref().and_then(|idx| idx.model.clone()))
        .or_else(|| {
            if let Some(v) = &parsed_json_body {
                v["model"].as_str().map(str::to_owned)
            } else {
                inspect_json_object(&body).ok().and_then(|idx| idx.model)
            }
        });
    let mut history = state.sessions.reader();
    let pending_responses_turn = if parts.method == Method::POST
        && matches!(route, "/v1/responses" | "/bridge/v1/responses")
    {
        if let Some(v) = &parsed_json_body {
            sessions::capture_request_turn_from_value(v)
        } else {
            sessions::capture_request_turn(&body)
        }
    } else {
        None
    };

    let previous_response_id = pending_responses_turn
        .as_ref()
        .and_then(|turn| turn.previous_response_id.clone());
    let replay = matches!(parts.method, Method::GET | Method::HEAD)
        || state.config.shared_idempotency
            && idem
                .as_ref()
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| !v.trim().is_empty());
    let attempt_limit = state.config.max_attempts.min(state.config.retries + 1);
    let mut attempts = 0;
    let mut group_members = 0;

    // Check multi-provider / routing-group / agent-route dispatch first.
    // Match on path only so query parameters such as Claude Code's `?beta=true` are preserved.
    let mut pool_dispatch: Option<PoolDispatch> = None;
    let mut preparation_failure = None;
    let bound_agent_route = explicit_agent
        .as_deref()
        .and_then(|agent| reg_snap.agent_routes.get(agent))
        .or_else(|| reg_snap.agent_routes.get(&resolved_agent))
        .or_else(|| {
            (route == "/v1/chat/completions"
                && explicit_agent.is_none()
                && resolved_agent == "opencode"
                && !reg_snap.agent_routes.contains_key("opencode"))
            .then(|| reg_snap.agent_routes.get("gemini"))
            .flatten()
        });
    // A named plugin model always wins. A client default applies to bare
    // model names only, never to explicit provider/group or bridge routes.
    let selected_plugin = plugin::selection(&reg_snap, request_model.as_deref()).or_else(|| {
        if explicit_mode.is_none()
            && gemini_route.is_none()
            && request_model
                .as_deref()
                .is_some_and(|m| !m.is_empty() && !m.contains('/'))
            && let Some(id) = bound_agent_route.and_then(|s| s.strip_prefix("plugin/"))
            && !reg_snap.providers.contains_key("plugin")
        {
            Some(id)
        } else {
            None
        }
    });
    if let Some(model) = selected_plugin {
        let plugin_spec = format!("plugin/{model}");
        if let Some(caller) = &authenticated_caller
            && !caller.allows_model(Some(&plugin_spec), None)
        {
            return caller_model_forbidden(route, estimate, caller);
        }
        let mut candidate = match plugin::prepare(
            &state,
            &mut history,
            &reg_snap,
            model,
            &parts.method,
            route,
            &body,
            parsed_json_body.as_mut(),
            raw_json_index.as_ref(),
            authenticated_caller.as_ref(),
        ) {
            Ok(candidate) => candidate,
            Err(plugin::PrepareError::BridgeReject((reason, detail)))
                if route == "/v1/responses" =>
            {
                log(route, REJECTED, estimate, 0, Some(reason));
                return bridge::responses_reject(reason, detail);
            }
            Err(_) => {
                log(route, REJECTED, estimate, 0, Some("plugin_route_rejected"));
                return failure(REJECTED, "plugin_route_rejected", 0, 0, "routes");
            }
        };
        candidate.apply_privacy = privacy_on;
        pool_dispatch = Some((vec![candidate], false, Vec::new(), None));
    } else if provider_route {
        let reg = &reg_snap;
        let explicit_gateway_prefix = request_model.as_deref().is_some_and(|m| {
            m.starts_with("magpie-rust/")
                || m.starts_with("magpie/")
                || legacy::strip_model_prefix(m).is_some()
        });
        let normalized_model = request_model.as_deref().map(|m| {
            m.strip_prefix("magpie-rust/")
                .or_else(|| m.strip_prefix("magpie/"))
                .or_else(|| legacy::strip_model_prefix(m))
                .unwrap_or(m)
        });
        let target_spec: Option<String> = if let Some(m) = normalized_model
            && m.starts_with("group/")
        {
            Some(m.to_owned())
        } else if let Some(mapped) =
            normalized_model.and_then(|model| reg.request_model_group(model))
        {
            match mapped {
                Ok(group) => Some(group.to_owned()),
                Err(reason) => {
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return failure(REJECTED, reason, 0, 0, "routes");
                }
            }
        } else if let Some(m) = normalized_model
            && let Some((prov, rest)) = m.split_once('/')
            && !prov.is_empty()
            && !rest.is_empty()
            && let Some(provider) = reg.request_provider_name(prov)
        {
            Some(if provider == prov {
                m.to_owned()
            } else {
                format!("{provider}/{rest}")
            })
        } else if let Some(m) = normalized_model
            && let Some((prov, rest)) = m.split_once('/')
            && !prov.is_empty()
            && !rest.is_empty()
            && !reg.providers.is_empty()
            && (explicit_gateway_prefix
                || (!bound_agent_route.is_some_and(|b| b == "passthrough" || b.ends_with("/*"))
                    && !reg
                        .providers
                        .values()
                        .any(|p| p.enabled && p.models.iter().any(|pm| pm == m))))
        {
            Some(m.to_owned())
        } else if let Some(bound) = bound_agent_route {
            Some(bound.clone())
        } else if normalized_model.is_some_and(|m| reg.ambiguous_import(m)) {
            return failure(
                StatusCode::BAD_REQUEST,
                "ambiguous_import_use_provider_prefix",
                0,
                0,
                "routes",
            );
        } else if let Some(m) = normalized_model
            && let Some(prov) = find_provider_for_bare_model(reg, route, m)
        {
            Some(format!("{}/{m}", prov.name))
        } else {
            None
        };

        if let Some(caller) = &authenticated_caller
            && !caller.allows_model(target_spec.as_deref(), request_model.as_deref())
        {
            return caller_model_forbidden(route, estimate, caller);
        }

        if target_spec.is_none() && !reg.imported_scopes.is_empty() {
            return failure(
                StatusCode::BAD_REQUEST,
                "unresolved_import_model",
                0,
                0,
                "routes",
            );
        }
        if let Some(spec) = target_spec {
            let automatic_intent = if requested_intent.is_none() {
                spec.strip_prefix("group/").and_then(|name| {
                    let group = reg_snap.groups.get(name)?;
                    if group.classifier.is_none() || !group.rules.iter().any(|r| r.intent.is_some())
                    {
                        return None;
                    }
                    // `/v1/messages` keeps only a raw index unless privacy is
                    // on, so parse a throwaway DOM here. With privacy on the
                    // DOM is already redacted and is used as is.
                    let text = match parsed_json_body.as_ref() {
                        Some(value) => latest_user_text(value),
                        None => serde_json::from_slice::<Value>(&body)
                            .ok()
                            .and_then(|value| latest_user_text(&value)),
                    }?;
                    Some((name.to_owned(), text))
                })
            } else {
                None
            };
            let mut classifier_failed: Option<(String, ClassifierFailure)> = None;
            let automatic_intent = match automatic_intent {
                Some((name, text)) => match classify_group_intent(
                    &state.client,
                    &reg_snap,
                    &name,
                    &text,
                    privacy_on.then_some(state.privacy.as_ref()),
                )
                .await
                {
                    Ok(intent) => intent,
                    Err(failure) => {
                        classifier_failed = Some((name, failure));
                        None
                    }
                },
                None => None,
            };
            let effort_hint = headers
                .get("x-magpie-effort")
                .and_then(|v| v.to_str().ok())
                .or_else(|| {
                    parsed_json_body
                        .as_ref()
                        .and_then(|v| v.get("reasoning_effort").and_then(|v| v.as_str()))
                });
            let rule_context = registry::RuleContext {
                intent: requested_intent.as_deref().or(automatic_intent.as_deref()),
                tokens: routing_token_estimate(parsed_json_body.as_ref(), &body),
                images: body.windows(5).any(|w| w.eq_ignore_ascii_case(b"image")),
                effort: effort_hint,
                agent: Some(resolved_agent.as_str()),
            };
            match state.registry.resolve_plan(
                &reg_snap,
                &spec,
                Some(&state.usage_ledger),
                &rule_context,
            ) {
                Err(reason) => {
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return failure(REJECTED, reason, 0, 0, "routes");
                }
                Ok(Some(mut plan)) => {
                    if let Some((group, failure)) = classifier_failed.take() {
                        let preview = registry::RouteCursor::new(plan.clone());
                        let fallback = preview.order(&state.registry).first().map(|&leaf| {
                            let c = &preview.leaves()[leaf];
                            format!("{}/{}", c.provider.name, c.model)
                        });
                        state.classifier_failures.record(
                            &reg_snap,
                            &group,
                            failure,
                            public_path(route),
                            fallback.as_deref(),
                        );
                    }
                    if route == "/v1/messages"
                        && bound_agent_route.is_some_and(|bound| bound == &spec)
                        && let Some(model) = request_model.as_deref()
                        && !model.is_empty()
                        && !model.contains('/')
                        && let Err(reason) = state
                            .registry
                            .select_agent_messages_model(&reg_snap, &spec, model, &mut plan)
                    {
                        log(route, REJECTED, estimate, 0, Some(reason));
                        return failure(REJECTED, reason, 0, 0, "routes");
                    }
                    let is_group = plan.is_group;
                    // Resolving doesn't touch round-robin turns: candidates are
                    // prepared in preview order and a group allocates its turn
                    // only when the attempt loop actually enters it.
                    let cursor = registry::RouteCursor::new(plan);
                    let mut prepared = Vec::new();
                    let mut skipped_targets = Vec::new();
                    let mut first_err: Option<PrepError> = None;
                    for leaf in cursor.order(&state.registry) {
                        let cand = &cursor.leaves()[leaf];
                        if cand.provider.name == "plugin"
                            && !reg_snap.providers.contains_key("plugin")
                        {
                            match plugin::prepare(
                                &state,
                                &mut history,
                                &reg_snap,
                                &cand.model,
                                &parts.method,
                                route,
                                &body,
                                parsed_json_body.as_mut(),
                                raw_json_index.as_ref(),
                                authenticated_caller.as_ref(),
                            ) {
                                Ok(mut candidate) => {
                                    candidate.route_leaf = Some(leaf);
                                    candidate.group_name = cand.group.clone();
                                    candidate.apply_privacy = privacy_on;
                                    prepared.push(candidate);
                                }
                                Err(plugin::PrepareError::BridgeReject((reason, detail))) => {
                                    preparation_failure.get_or_insert(reason);
                                    skipped_targets.push(format!("plugin:{reason}"));
                                    if first_err.is_none() {
                                        first_err = Some(if route == "/v1/responses" {
                                            PrepError::ResponsesReject(reason, detail)
                                        } else {
                                            PrepError::BridgeReject(reason, detail)
                                        });
                                    }
                                }
                                Err(plugin::PrepareError::Rejected) => {
                                    skipped_targets.push("plugin:plugin_route_rejected".to_owned());
                                }
                            }
                            continue;
                        }
                        let result = prepare_candidates_for_target(
                            route,
                            path,
                            &body,
                            parsed_json_body.as_mut(),
                            raw_json_index.as_ref(),
                            &headers,
                            idem.as_ref(),
                            cand,
                            &mut history,
                            &state.oauth,
                        )
                        .and_then(|mut list| {
                            let ua = provider_user_agent(&cand.provider, caller_ua.as_ref())?;
                            let apply_privacy =
                                privacy_on && !cand.provider.privacy.skips_redaction();
                            for candidate in &mut list {
                                candidate.route_leaf = Some(leaf);
                                candidate.apply_privacy = apply_privacy;
                                candidate.headers.remove(header::USER_AGENT);
                                if let Some(value) = &ua {
                                    candidate.headers.insert(header::USER_AGENT, value.clone());
                                }
                            }
                            Ok(list)
                        });
                        match result {
                            Ok(mut list) => prepared.append(&mut list),
                            Err(e) => {
                                let (code, detail) = e.describe();
                                preparation_failure.get_or_insert(code);
                                paths::write_stderr_line(json!({
                                    "event": "candidate_skipped",
                                    "group": cand.group,
                                    "provider": cand.provider.name,
                                    "model": cand.model,
                                    "protocol": cand.provider.protocol.as_str(),
                                    "route": public_path(route),
                                    "reason": code,
                                    "detail": detail,
                                }));
                                skipped_targets.push(format!("{}:{code}", cand.provider.name));
                                if first_err.is_none() {
                                    first_err = Some(e);
                                }
                            }
                        }
                    }
                    if prepared.is_empty() {
                        let skipped_hdr = skipped_targets.join(",");
                        let mut resp = match first_err {
                            Some(PrepError::ResponsesReject(reason, detail)) => {
                                log(route, REJECTED, estimate, 0, Some(reason));
                                bridge::responses_reject(reason, detail)
                            }
                            Some(PrepError::Effort {
                                model,
                                detail,
                                responses,
                            }) => {
                                let reason = bridge::UNSUPPORTED_EFFORT;
                                log(route, REJECTED, estimate, 0, Some(reason));
                                let message = effort_message(&model, detail);
                                if responses {
                                    bridge::responses_reject_message(reason, &message)
                                } else {
                                    bridge_reject_response(reason, &message)
                                }
                            }
                            Some(PrepError::BridgeReject(reason, detail)) => {
                                log(route, REJECTED, estimate, 0, Some(reason));
                                (
                                    REJECTED,
                                    [("x-should-retry", "false")],
                                    Json(json!({
                                        "type": "error",
                                        "error": {
                                            "type": "invalid_request_error",
                                            "code": reason,
                                            "message": format!("Magpie-Rust: cross-protocol bridge rejected request: {detail}"),
                                        }
                                    })),
                                )
                                    .into_response()
                            }
                            Some(PrepError::MissingCredential(detail)) => {
                                log(
                                    route,
                                    StatusCode::UNAUTHORIZED,
                                    estimate,
                                    0,
                                    Some("missing_provider_credential"),
                                );
                                credential_failure(&detail, estimate)
                            }
                            Some(PrepError::Auth(reason)) => {
                                log(route, StatusCode::UNAUTHORIZED, estimate, 0, Some(reason));
                                failure(StatusCode::UNAUTHORIZED, reason, 0, 0, "credentials")
                            }
                            _ => {
                                let reason = "bridge_translation_failed";
                                log(route, REJECTED, estimate, 0, Some(reason));
                                failure(REJECTED, reason, 0, 0, "request")
                            }
                        };
                        if !skipped_hdr.is_empty()
                            && let Ok(val) = skipped_hdr.parse()
                        {
                            resp.headers_mut().insert("x-magpie-skipped-targets", val);
                        }
                        return resp;
                    }
                    pool_dispatch = Some((prepared, is_group, skipped_targets, Some(cursor)));
                }
                Ok(None) => {}
            }
        }
    }

    let allow_5xx_replay = replay || state.config.failover_on_5xx;
    let mut failover_diag_headers: Vec<(&'static str, String)> = Vec::new();
    let mut did_failover = false;
    let mut last_failover_from: Option<String> = None;
    let mut last_failover_reason: Option<String> = None;
    let mut did_oauth_refresh = false;
    let mut retry_after_override: Option<u64> = None;
    let requested_stream = parsed_json_body
        .as_ref()
        .and_then(|v| v.get("stream"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Filled by the provider/group path: where a cut passthrough reply may be
    // resumed (chosen member first, then the next same-protocol members), and
    // the member key a streaming reply's speed is sampled under.
    let mut resume_targets: Vec<resume::Target> = Vec::new();
    let mut slow_key: Option<String> = None;
    let reflected_key;
    let mut upstream_contacted = false;
    let (
        upstream_outcome,
        active_mode,
        active_streaming,
        active_include_usage,
        active_is_codex_oauth,
        active_codex_collect_sse,
        mut ledger_ctx,
        routed_meta,
        active_privacy,
        redacted_count,
    ) = if let Some((mut prepared, is_group, mut skipped_targets, mut route_cursor)) = pool_dispatch
    {
        // Release request JSON DOM, raw index, and raw body buffer before awaiting upstream I/O
        // so large concurrent request bodies do not stay resident across network waits.
        drop(parsed_json_body);
        drop(raw_json_index);
        drop(body);
        // Each candidate cools down either as a whole account or, after a
        // model-scoped 429, only for its model; both keys are checked.
        struct CooldownKeys {
            account: String,
            model: String,
            provider: String,
            slot: Option<(usize, usize)>,
            model_name: String,
        }
        let cooldown_keys = |c: &PreparedCandidate| {
            let is_plugin =
                c.provider_name == "plugin" && !reg_snap.providers.contains_key("plugin");
            let provider =
                observability_provider_key(&c.provider_name, &c.model, &c.target, is_plugin);
            CooldownKeys {
                account: observability::cooldown_key(&provider, c.credential),
                model: observability::model_cooldown_key(&provider, &c.model, c.credential),
                provider,
                slot: c.key_slot,
                model_name: c.model.clone(),
            }
        };
        let original_cooldown_keys: Vec<_> = prepared.iter().map(cooldown_keys).collect();
        let cooldown_remaining_ms = |keys: &CooldownKeys| -> Option<(String, u64)> {
            let label = |model| {
                let slot = keys.slot.map(|(i, n)| format!("key{i}/{n}"));
                observability::cooldown_label(&keys.provider, model, slot.as_deref())
            };
            let account = state
                .cooldowns
                .remaining_ms(&keys.account)
                .map(|ms| (label(None), ms));
            let model = state
                .cooldowns
                .remaining_ms(&keys.model)
                .map(|ms| (label(Some(&keys.model_name)), ms));
            match (account, model) {
                (Some(a), Some(m)) => Some(if a.1 >= m.1 { a } else { m }),
                (a, m) => a.or(m),
            }
        };
        if is_group || prepared.len() > 1 {
            let mut ready = Vec::with_capacity(prepared.len());
            let mut cooling: Vec<(String, u64)> = Vec::new();
            let first_group = prepared[0].group_name.clone();
            for (cand, keys) in prepared.into_iter().zip(&original_cooldown_keys) {
                if let Some((ck, rem_ms)) = cooldown_remaining_ms(keys) {
                    let rem_secs = rem_ms.div_ceil(1_000).max(1);
                    skipped_targets.push(format!("{ck}:cooldown_{rem_secs}s"));
                    cooling.push((ck, rem_ms));
                } else {
                    ready.push(cand);
                }
            }
            if ready.is_empty() {
                let min_rem_ms = cooling.iter().map(|(_, ms)| *ms).min().unwrap_or(1_000);
                let retry_after_secs = min_rem_ms
                    .div_ceil(1_000)
                    .clamp(1, state.cooldowns.retry_after_cap_secs);
                // No upstream was contacted. Keep the local rejection in request
                // history without attributing a completion or a 429 to a provider.
                // A client that waits out Retry-After and resends the same body
                // must see the cooldown again, not `duplicate_request`.
                state.release_duplicate(duplicate_key);
                if let Some(t) = ticket {
                    state.tasks.release(t);
                }
                log(
                    route,
                    StatusCode::TOO_MANY_REQUESTS,
                    estimate,
                    0,
                    Some("all_accounts_in_cooldown"),
                );
                return all_accounts_in_cooldown_response(
                    first_group.as_deref(),
                    retry_after_secs,
                    &skipped_targets,
                    preparation_failure,
                );
            }
            prepared = ready;
        }
        // Slow-member protection (opt-in): members whose output speed stayed
        // below the threshold go to the back of the group. When every member
        // is slow the order is unchanged. A member whose cooldown ended is
        // probed in the background and stays at the back until it passes.
        if is_group && state.slow.enabled() && prepared.len() > 1 {
            let mut fast = Vec::with_capacity(prepared.len());
            let mut slow_back = Vec::new();
            for cand in prepared {
                let key = format!("{}/{}", cand.provider_name, cand.model);
                match state.slow.standing(&key) {
                    slow::Standing::Ready => fast.push(cand),
                    standing => {
                        if matches!(standing, slow::Standing::NeedsProbe) {
                            state.slow.spawn_probe(
                                state.client.clone(),
                                slow::Probe {
                                    key: key.clone(),
                                    url: cand.target.clone(),
                                    path: cand.path.clone(),
                                    headers: cand.headers.clone(),
                                    model: cand.model.clone(),
                                },
                                Duration::from_secs(state.config.upstream_timeout_secs),
                            );
                        }
                        skipped_targets.push(format!("{key}:slow_output"));
                        let mut cand = cand;
                        cand.demoted = true;
                        slow_back.push(cand);
                    }
                }
            }
            if fast.is_empty() {
                skipped_targets.retain(|t| !t.ends_with(":slow_output"));
                // Every member is slow: keep plain group order.
                for cand in &mut slow_back {
                    cand.demoted = false;
                }
            }
            fast.extend(slow_back);
            prepared = fast;
        }
        let mut idx = 0usize;
        let mut local_attempts = 0u32;
        let mut oauth_ready_for_idx = false;
        let mut oauth_refreshed_for_idx = false;
        let mut unreachable_proxies: Vec<String> = Vec::new();
        let total_targets = prepared.len();
        let mut tried_members = std::collections::HashSet::new();
        let chosen_response = loop {
            // Body validation can switch members after the slot header was staged.
            // Only the member serving the final response owns that label.
            failover_diag_headers.retain(|(name, _)| *name != "x-magpie-key-slot");
            if let Some(cursor) = route_cursor.as_mut() {
                enter_route_groups(cursor, &state.registry, &mut prepared, idx);
            }
            let cand_provider_name = prepared[idx].provider_name.clone();
            let cand_group_name = prepared[idx].group_name.clone();
            let cand_model = prepared[idx].model.clone();
            let cand_key_slot = prepared[idx].key_slot;
            let credential = prepared[idx].credential;
            let cand_account = if let Some(ref ocfg) = prepared[idx].oauth_cfg {
                Some(format!("oauth:{}", ocfg.config.provider.as_str()))
            } else {
                cand_key_slot.map(|(slot, total)| format!("key{slot}/{total}"))
            };
            let cand_target = prepared[idx].target.clone();
            let next_ready = |prepared: &[PreparedCandidate]| {
                let next_usable_idx = prepared[(idx + 1)..]
                    .iter()
                    .position(|c| {
                        !is_target_using_unreachable_proxy(
                            &state.upstream_proxy,
                            &c.target,
                            &unreachable_proxies,
                        )
                    })
                    .map(|off| idx + 1 + off);
                let next_meta = next_usable_idx.map(|i| {
                    let n = &prepared[i];
                    (n.provider_name.clone(), n.key_slot, n.target.clone())
                });
                (next_usable_idx, next_meta)
            };
            let (mut next_usable_idx, mut next_meta) = next_ready(&prepared);
            let ledger_model = ledger_model_for_attempt(&cand_model, &prepared[idx].body);
            let cand_ctx = ledger::RecordContext {
                provider: cand_provider_name.clone(),
                group: cand_group_name.clone(),
                agent: resolved_agent.clone(),
                client: client_name.clone(),
                caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                request_model: request_model.clone(),
                account: cand_account,
                route: public_path(route).to_owned(),
                input_bytes: estimate,
                price: pricing::resolve_price_for_auth(
                    &reg_snap.pricing_overrides,
                    &cand_provider_name,
                    Some(&ledger_model),
                    prepared[idx].oauth_cfg.is_some(),
                ),
                model: Some(ledger_model),
                ttfb_ms: None,
            };
            let refresh_timeout =
                Duration::from_secs(state.config.upstream_timeout_secs).min(oauth::REFRESH_TIMEOUT);
            if !oauth_ready_for_idx && let Some(raw_ocfg) = prepared[idx].oauth_cfg.clone() {
                match state
                    .oauth
                    .ensure_fresh_entry_with_status(
                        &state.client,
                        &cand_provider_name,
                        &raw_ocfg,
                        refresh_timeout,
                    )
                    .await
                {
                    Ok((fresh_cfg, refreshed_now)) => {
                        if refreshed_now {
                            paths::write_stderr_line(json!({
                                "event": "oauth_token_refreshed",
                                "provider": cand_provider_name,
                                "proactive": true,
                            }));
                            failover_diag_headers
                                .push(("x-magpie-oauth-refreshed", "1".to_owned()));
                            did_oauth_refresh = true;
                            // At most one OAuth refresh per candidate per request: if upstream
                            // still rejects a freshly minted token with 401, fail over directly.
                            oauth_refreshed_for_idx = true;
                        }
                        if let Err(err) =
                            apply_oauth_headers(&mut prepared[idx].headers, &fresh_cfg)
                        {
                            let (code, detail) = err.describe();
                            paths::write_stderr_line(json!({
                                "event": "candidate_skipped",
                                "group": cand_group_name,
                                "provider": cand_provider_name,
                                "model": cand_model,
                                "route": public_path(route),
                                "reason": code,
                                "detail": detail,
                            }));
                            skipped_targets.push(format!("{cand_provider_name}:{code}"));
                            if let Some((ref next_provider, _, ref next_target)) = next_meta {
                                did_failover = true;
                                last_failover_from = Some(cand_provider_name.clone());
                                last_failover_reason = Some(code.to_owned());
                                state.usage_ledger.record_failover(&cand_ctx, 401);
                                routes::History::change_named(
                                    &state.history,
                                    &cand_target,
                                    next_target,
                                    code,
                                    cand_group_name.as_deref(),
                                    &cand_provider_name,
                                    next_provider,
                                );
                                idx = next_usable_idx.unwrap();
                                local_attempts = 0;
                                oauth_ready_for_idx = false;
                                oauth_refreshed_for_idx = false;
                                continue;
                            }
                            state.usage_ledger.record_completion(
                                &cand_ctx,
                                StatusCode::UNAUTHORIZED.as_u16(),
                                true,
                                0,
                                None,
                                None,
                            );
                            log(
                                route,
                                StatusCode::UNAUTHORIZED,
                                estimate,
                                attempts,
                                Some(code),
                            );
                            return failure(StatusCode::UNAUTHORIZED, code, 0, 0, "credentials");
                        }
                        prepared[idx].oauth_cfg = Some(fresh_cfg);
                        oauth_ready_for_idx = true;
                    }
                    Err(refresh_err) => {
                        paths::write_stderr_line(json!({
                            "event": "oauth_refresh_failed",
                            "provider": cand_provider_name,
                            "detail": refresh_err,
                        }));
                        skipped_targets.push(format!("{cand_provider_name}:oauth_refresh_failed"));
                        if let Some((ref next_provider, _, ref next_target)) = next_meta {
                            if is_group {
                                cool_subscription_member(
                                    &state,
                                    &cand_provider_name,
                                    credential,
                                    cand_ctx.account.as_deref(),
                                    cand_group_name.as_deref(),
                                    "oauth_refresh_failed",
                                );
                            }
                            did_failover = true;
                            last_failover_from = Some(cand_provider_name.clone());
                            last_failover_reason = Some("oauth_refresh_failed".to_owned());
                            state.usage_ledger.record_failover(&cand_ctx, 401);
                            routes::History::change_named(
                                &state.history,
                                &cand_target,
                                next_target,
                                "oauth_refresh_failed",
                                cand_group_name.as_deref(),
                                &cand_provider_name,
                                next_provider,
                            );
                            idx = next_usable_idx.unwrap();
                            local_attempts = 0;
                            oauth_ready_for_idx = false;
                            oauth_refreshed_for_idx = false;
                            continue;
                        }
                        state.usage_ledger.record_completion(
                            &cand_ctx,
                            StatusCode::UNAUTHORIZED.as_u16(),
                            true,
                            0,
                            None,
                            None,
                        );
                        log(
                            route,
                            StatusCode::UNAUTHORIZED,
                            estimate,
                            attempts,
                            Some("oauth_refresh_failed"),
                        );
                        let mut resp = caller_auth_error(
                            StatusCode::UNAUTHORIZED,
                            "oauth_refresh_failed",
                            refresh_err,
                        );
                        if !skipped_targets.is_empty()
                            && let Ok(val) = skipped_targets.join(",").parse()
                        {
                            resp.headers_mut().insert("x-magpie-skipped-targets", val);
                        }
                        return resp;
                    }
                }
            }
            let cand_oauth = prepared[idx].oauth_cfg.clone();
            // A group's subscription member fails over on anything that went
            // wrong before output: replaying it can only spend the
            // subscription's own allowance, never bill an API key twice.
            let subscription_failover = is_group && cand_oauth.is_some() && next_meta.is_some();
            let cand_headers = prepared[idx].headers.clone();
            // Enforce each candidate's own trusted privacy policy lazily right before dispatch
            // so failover between exempt and redacted providers never leaks plaintext or placeholders.
            if parts.method == Method::POST
                && prepared[idx].apply_privacy
                && !prepared[idx].privacy_redacted
            {
                let (masked, count) = state.privacy.redact_request_json(&prepared[idx].body);
                prepared[idx].body = masked;
                prepared[idx].redacted_count = count;
                prepared[idx].privacy_redacted = true;
            }
            let cand_redacted_count = prepared[idx].redacted_count;
            let cand_body = prepared[idx].body.clone();
            attempts += 1;
            local_attempts += 1;
            if is_group {
                tried_members.insert((cand_provider_name.clone(), cand_model.clone()));
                group_members = tried_members.len();
            }
            if let Some(guard) = &in_flight_guard {
                guard.set_provider(&cand_provider_name);
                guard.set_route(
                    request_model.as_deref(),
                    Some(&cand_model),
                    cand_group_name.as_deref(),
                    None,
                );
            }
            let timeout_secs = state.config.upstream_timeout_secs;
            let direct = cand_target.scheme() == "magpie-plugin";
            if !direct {
                state.health.demand(&state, &reg_snap, false);
            }
            let req = async {
                if direct {
                    Ok(state
                        .plugins
                        .send(
                            &mut prepared[idx],
                            authenticated_caller.is_none().then_some(&mut history),
                            &headers,
                            timeout_secs,
                        )
                        .await)
                } else {
                    state
                        .client
                        .request(
                            parts.method.clone(),
                            registry::join_upstream_url(&cand_target, &prepared[idx].path),
                        )
                        .headers(cand_headers)
                        .body(cand_body)
                        .send()
                        .await
                }
            };
            let result = tokio::time::timeout(Duration::from_secs(timeout_secs), req).await;
            if !direct && status::needs_recheck(&result) {
                state.health.demand(&state, &reg_snap, true);
            }
            let cand_mode = prepared[idx].mode;
            let cand_path = prepared[idx].path.clone();
            upstream_contacted |= !matches!(&result, Ok(Err(err)) if err.is_connect());
            let sent = match result {
                Ok(result) => {
                    log_attempt(
                        &cand_provider_name,
                        attempts,
                        result.as_ref().map_err(send_failure),
                    );
                    result
                }
                Err(_) => {
                    log_attempt(&cand_provider_name, attempts, Err("header_timeout"));
                    if let Some((next_provider, _, next_target)) = next_meta
                        .as_ref()
                        .filter(|_| allow_5xx_replay || subscription_failover)
                    {
                        if subscription_failover {
                            cool_subscription_member(
                                &state,
                                &cand_provider_name,
                                credential,
                                cand_ctx.account.as_deref(),
                                cand_group_name.as_deref(),
                                "header_timeout",
                            );
                        }
                        did_failover = true;
                        last_failover_from = Some(cand_provider_name.clone());
                        last_failover_reason = Some("header_timeout".to_owned());
                        state.usage_ledger.record_failover(&cand_ctx, 504);
                        routes::History::change_named(
                            &state.history,
                            &cand_target,
                            next_target,
                            "header_timeout",
                            cand_group_name.as_deref(),
                            &cand_provider_name,
                            next_provider,
                        );
                        idx = next_usable_idx.unwrap();
                        local_attempts = 0;
                        oauth_ready_for_idx = false;
                        oauth_refreshed_for_idx = false;
                        continue;
                    }
                    if let Some((ref next_provider, _, _)) = next_meta {
                        paths::write_stderr_line(json!({
                            "event": "failover_blocked",
                            "group": cand_group_name,
                            "provider": cand_provider_name,
                            "next_provider": next_provider,
                            "reason": "header_timeout",
                            "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                        }));
                        failover_diag_headers.push((
                            "x-magpie-failover-skipped",
                            "header_timeout:requires_idempotency_or_failover_on_5xx".to_owned(),
                        ));
                    } else if !skipped_targets.is_empty() {
                        failover_diag_headers.push((
                            "x-magpie-failover-skipped",
                            format!("backup_skipped:{}", skipped_targets.join(",")),
                        ));
                    }
                    if let Some((slot, total)) = cand_key_slot {
                        failover_diag_headers
                            .push(("x-magpie-key-slot", format!("{slot}/{total}")));
                    }
                    if !skipped_targets.is_empty() {
                        failover_diag_headers
                            .push(("x-magpie-skipped-targets", skipped_targets.join(",")));
                    }
                    state.usage_ledger.record_completion(
                        &cand_ctx,
                        StatusCode::GATEWAY_TIMEOUT.as_u16(),
                        true,
                        0,
                        None,
                        None,
                    );
                    log(
                        route,
                        StatusCode::GATEWAY_TIMEOUT,
                        estimate,
                        attempts,
                        Some("header_timeout"),
                    );
                    let mut resp = if let Some(mode) = cand_mode {
                        bridge::request_failure(mode, StatusCode::GATEWAY_TIMEOUT, group_members)
                    } else {
                        failure(
                            StatusCode::GATEWAY_TIMEOUT,
                            "header_timeout",
                            timeout_secs,
                            timeout_secs,
                            "seconds",
                        )
                    };
                    resp.headers_mut()
                        .insert("x-should-retry", HeaderValue::from_static("false"));
                    if let Ok(val) = cand_provider_name.parse() {
                        resp.headers_mut().insert("x-magpie-provider", val);
                    }
                    if let Some(ref group_name) = cand_group_name
                        && let Ok(val) = group_name.parse()
                    {
                        resp.headers_mut().insert("x-magpie-group", val);
                    }
                    if did_failover {
                        if let Some(ref from) = last_failover_from
                            && let Ok(val) = from.parse()
                        {
                            resp.headers_mut().insert("x-magpie-failover-from", val);
                        }
                        if let Some(ref reason) = last_failover_reason
                            && let Ok(val) = reason.parse()
                        {
                            resp.headers_mut().insert("x-magpie-failover-reason", val);
                        }
                    }
                    for (name, value) in &failover_diag_headers {
                        if let Ok(val) = value.parse() {
                            resp.headers_mut().insert(*name, val);
                        }
                    }
                    return resp;
                }
            };
            match sent {
                Ok(mut response) => {
                    let is_plugin_route = cand_provider_name == "plugin"
                        && !reg_snap.providers.contains_key("plugin");
                    if is_plugin_route {
                        if response.status().is_redirection() {
                            return record_upstream_body_failure(
                                &state,
                                usage::Tokens::from_headers(response.headers()).incomplete(),
                                &parts.method,
                                route,
                                estimate,
                                attempts,
                                req_started,
                                task_id_str,
                                ticket,
                                cand_ctx,
                                cand_mode,
                                group_members,
                                None,
                                "plugin_redirect",
                                did_failover,
                                last_failover_from,
                                last_failover_reason,
                                cand_redacted_count,
                                did_oauth_refresh,
                                &failover_diag_headers,
                            );
                        }
                        plugin::filter_response(response.headers_mut());
                    }
                    // Reactive pure-Rust OAuth token refresh on HTTP 401 (singleflight per provider).
                    if response.status() == StatusCode::UNAUTHORIZED
                        && !oauth_refreshed_for_idx
                        && let Some(ref ocfg) = cand_oauth
                    {
                        oauth_refreshed_for_idx = true;
                        let failed_tok = ocfg.config.access_token.clone();
                        match state
                            .oauth
                            .refresh_entry_with_timeout(
                                &state.client,
                                &cand_provider_name,
                                &ocfg.config,
                                failed_tok.as_deref(),
                                false,
                                refresh_timeout,
                            )
                            .await
                        {
                            Ok(fresh_cfg) => {
                                if apply_oauth_headers(&mut prepared[idx].headers, &fresh_cfg)
                                    .is_ok()
                                {
                                    prepared[idx].oauth_cfg = Some(fresh_cfg);
                                    paths::write_stderr_line(json!({
                                        "event": "oauth_token_refreshed",
                                        "provider": cand_provider_name,
                                    }));
                                    failover_diag_headers
                                        .push(("x-magpie-oauth-refreshed", "1".to_owned()));
                                    did_oauth_refresh = true;
                                    continue;
                                }
                            }
                            Err(refresh_err) => {
                                paths::write_stderr_line(json!({
                                    "event": "oauth_refresh_failed",
                                    "provider": cand_provider_name,
                                    "detail": refresh_err,
                                }));
                                skipped_targets
                                    .push(format!("{cand_provider_name}:oauth_refresh_failed"));
                                if let Some((ref next_provider, _, ref next_target)) = next_meta {
                                    if is_group {
                                        cool_subscription_member(
                                            &state,
                                            &cand_provider_name,
                                            credential,
                                            cand_ctx.account.as_deref(),
                                            cand_group_name.as_deref(),
                                            "oauth_refresh_failed",
                                        );
                                    }
                                    did_failover = true;
                                    last_failover_from = Some(cand_provider_name.clone());
                                    last_failover_reason = Some("oauth_refresh_failed".to_owned());
                                    state.usage_ledger.record_failover_usage(
                                        &cand_ctx,
                                        401,
                                        failed_attempt_usage(response, &cand_path),
                                    );
                                    routes::History::change_named(
                                        &state.history,
                                        &cand_target,
                                        next_target,
                                        "oauth_refresh_failed",
                                        cand_group_name.as_deref(),
                                        &cand_provider_name,
                                        next_provider,
                                    );
                                    idx = next_usable_idx.unwrap();
                                    local_attempts = 0;
                                    oauth_ready_for_idx = false;
                                    oauth_refreshed_for_idx = false;
                                    continue;
                                }
                                state.usage_ledger.record_reported_completion(
                                    &cand_ctx,
                                    StatusCode::UNAUTHORIZED.as_u16(),
                                    true,
                                    0,
                                    failed_attempt_usage(response, &cand_path),
                                    req_started.elapsed().as_secs_f64() * 1000.0,
                                );
                                log(
                                    route,
                                    StatusCode::UNAUTHORIZED,
                                    estimate,
                                    attempts,
                                    Some("oauth_refresh_failed"),
                                );
                                let mut resp = caller_auth_error(
                                    StatusCode::UNAUTHORIZED,
                                    "oauth_refresh_failed",
                                    refresh_err,
                                );
                                if !skipped_targets.is_empty()
                                    && let Ok(val) = skipped_targets.join(",").parse()
                                {
                                    resp.headers_mut().insert("x-magpie-skipped-targets", val);
                                }
                                return resp;
                            }
                        }
                    }

                    // Passively capture upstream rate-limit and subscription window headers
                    // on every response (including 429s before failover).
                    let obs_provider = observability_provider_key(
                        &cand_provider_name,
                        &cand_model,
                        &cand_target,
                        is_plugin_route,
                    );
                    state
                        .rate_limits
                        .observe_headers(&obs_provider, response.headers());
                    let mut refused_429 = false;
                    if response.status() == StatusCode::TOO_MANY_REQUESTS {
                        // The gateway reads a 429's bounded body once, here,
                        // and decides from that one reading: an explicit
                        // content refusal stays with the member (no cooldown,
                        // no failover); anything else cools it down before
                        // the classifier below fails over without reading the
                        // body again. A 429 that refuses only this model's
                        // quota pool cools provider+model, so the account's
                        // other models keep serving (yetone/magpie#11935).
                        // The body is replayed.
                        let mut model_scoped = false;
                        // A JSON refusal may name just one model or the
                        // content it refused without giving a retry time.
                        // Don't stall failover on a stream to find out; the
                        // probe itself is bounded in size and time.
                        let timed = response.headers().contains_key("retry-after");
                        let media = response_media_type(response.headers());
                        let json = is_json_media_type(&media);
                        if (timed || json) && !media.starts_with("text/event-stream") {
                            let (replayed, peeked) = routes::peek_error_body(
                                response,
                                Duration::from_secs(timeout_secs),
                            )
                            .await;
                            response = replayed;
                            // One walk of the body decides both: whether it
                            // refused the content, and what the cooldown covers.
                            if let Some(reading) = peeked.as_deref().map(routes::read_error_body) {
                                if reading.signals.is_content_refusal() {
                                    refused_429 = true;
                                } else if !cand_model.is_empty() {
                                    let claude = cand_oauth.as_ref().is_some_and(|o| {
                                        o.config.provider == oauth::OAuthProviderKind::Claude
                                    });
                                    model_scoped = reading.rate_limit_scoped_to_model(
                                        &cand_model,
                                        claude,
                                        response.headers(),
                                    );
                                }
                            }
                        }
                        if !refused_429 {
                            let ck = if model_scoped {
                                observability::model_cooldown_key(
                                    &obs_provider,
                                    &cand_model,
                                    credential,
                                )
                            } else {
                                observability::cooldown_key(&obs_provider, credential)
                            };
                            let recorded = state.cooldowns.record_429(
                                &ck,
                                &obs_provider,
                                cand_ctx.account.as_deref(),
                                cand_group_name.as_deref(),
                                model_scoped.then_some(cand_model.as_str()),
                                response.headers(),
                            );
                            if let Some(cd) = recorded {
                                paths::write_stderr_line(json!({
                                    "event": "account_cooldown",
                                    "key": cd.key,
                                    "provider": cd.provider,
                                    "account": cd.account,
                                    "group": cd.group,
                                    "model": cd.model,
                                    "retry_after_seconds": cd.retry_after_seconds,
                                }));
                            } else if subscription_failover {
                                // Rest the subscription before filtering the current
                                // plan. Otherwise the next sibling is tried once on
                                // an account-wide refusal with no Retry-After.
                                cool_subscription_member(
                                    &state,
                                    &cand_provider_name,
                                    credential,
                                    cand_ctx.account.as_deref(),
                                    cand_group_name.as_deref(),
                                    "http_429",
                                );
                            }
                        }
                    }

                    let status_code = response.status().as_u16();
                    let next_is_same_provider_key =
                        next_meta.as_ref().is_some_and(|(np, nks, _)| {
                            *np == cand_provider_name && *nks != cand_key_slot
                        });
                    let (response, reason, model_scoped_422) = if status_code == 429 {
                        // Decided above from the one reading of its body.
                        let reason = (!refused_429
                            && (is_group || allow_5xx_replay || next_is_same_provider_key)
                            && next_meta.is_some())
                        .then_some("http_429");
                        (response, reason, false)
                    } else if (is_group || allow_5xx_replay || next_is_same_provider_key)
                        && next_meta.is_some()
                    {
                        if status_code == 422 {
                            routes::classify_for_failover_with_model(
                                response,
                                next_is_same_provider_key || subscription_failover || direct,
                                Duration::from_secs(timeout_secs),
                                Some(&cand_model),
                            )
                            .await
                        } else {
                            let (response, reason) = routes::classify_for_failover(
                                response,
                                next_is_same_provider_key || subscription_failover || direct,
                                if allow_5xx_replay || subscription_failover || status_code == 529 {
                                    classification_timeout(status_code, timeout_secs)
                                } else {
                                    Duration::from_secs(timeout_secs)
                                },
                            )
                            .await;
                            (response, reason, false)
                        }
                    } else {
                        (response, None, false)
                    };
                    // Some subscription APIs report an exhausted allowance as HTTP 422
                    // instead of 429.  The classifier only marks that response when its
                    // bounded body contains quota wording, so ordinary parameter 422s
                    // remain untouched.  Persist the same account cooldown used by the
                    // subscription failover path before trying the next member.
                    if status_code == 422 && reason == Some("quota_exhausted") {
                        let key = if model_scoped_422 {
                            observability::model_cooldown_key(
                                &cand_provider_name,
                                &cand_model,
                                credential,
                            )
                        } else {
                            observability::cooldown_key(&cand_provider_name, credential)
                        };
                        let cd = state.cooldowns.record_failure(
                            &key,
                            &cand_provider_name,
                            cand_ctx.account.as_deref(),
                            cand_group_name.as_deref(),
                            model_scoped_422.then_some(cand_model.as_str()),
                            "quota_exhausted",
                            subscription_cooldown_ms("quota_exhausted"),
                        );
                        paths::write_stderr_line(json!({
                            "event": "account_cooldown",
                            "key": cd.key,
                            "provider": cd.provider,
                            "account": cd.account,
                            "group": cd.group,
                            "model": model_scoped_422.then_some(cand_model.clone()),
                            "reason": cd.reason,
                            "retry_after_seconds": cd.retry_after_seconds,
                        }));
                    }
                    // A group can list multiple models backed by the same key. Its
                    // initial plan predates the refusal we just received. Remove
                    // cooled leaves from the remaining plan, including nonadjacent
                    // ones, before the cursor can reorder the next nested group.
                    if next_meta.is_some()
                        && ((status_code == 429 && !refused_429)
                            || (status_code == 422 && reason == Some("quota_exhausted")))
                    {
                        let before = prepared.len();
                        let mut pos = 0;
                        prepared.retain(|candidate| {
                            let pending = pos > idx;
                            pos += 1;
                            if pending
                                && let Some((key, ms)) =
                                    cooldown_remaining_ms(&cooldown_keys(candidate))
                            {
                                skipped_targets
                                    .push(format!("{key}:cooldown_{}s", ms.div_ceil(1_000).max(1)));
                                return false;
                            }
                            true
                        });
                        if prepared.len() != before {
                            (next_usable_idx, next_meta) = next_ready(&prepared);
                        }
                    }
                    let next_is_same_provider_key =
                        next_meta.as_ref().is_some_and(|(np, nks, _)| {
                            *np == cand_provider_name && *nks != cand_key_slot
                        });
                    if let (Some((next_provider, next_key_slot, next_target)), Some(reason)) =
                        (&next_meta, reason)
                    {
                        let can_failover = if (direct && matches!(reason, "http_401" | "http_404"))
                            || subscription_failover
                            || (next_is_same_provider_key
                                && matches!(
                                    reason,
                                    "http_429"
                                        | "http_529"
                                        | "quota_exhausted"
                                        | "http_401"
                                        | "http_403"
                                        | "account_disabled"
                                )) {
                            true
                        } else if is_group {
                            is_safe_unprocessed_failover(reason) || allow_5xx_replay
                        } else {
                            allow_5xx_replay
                        };
                        if can_failover {
                            // A second subscription write would widen a model
                            // cooldown to the whole account.
                            if subscription_failover
                                && status_code != 429
                                && !(status_code == 422 && reason == "quota_exhausted")
                            {
                                cool_subscription_member(
                                    &state,
                                    &cand_provider_name,
                                    credential,
                                    cand_ctx.account.as_deref(),
                                    cand_group_name.as_deref(),
                                    reason,
                                );
                            }
                            did_failover = true;
                            state.usage_ledger.record_failover_usage(
                                &cand_ctx,
                                status_code,
                                failed_attempt_usage(response, &cand_path),
                            );
                            let from_label = match cand_key_slot {
                                Some((slot, total)) if next_is_same_provider_key => {
                                    format!("{cand_provider_name}#key{slot}/{total}")
                                }
                                _ => cand_provider_name.clone(),
                            };
                            last_failover_from = Some(from_label.clone());
                            last_failover_reason = Some(reason.to_owned());
                            let to_label = match next_key_slot {
                                Some((slot, total)) if next_is_same_provider_key => {
                                    format!("{next_provider}#key{slot}/{total}")
                                }
                                _ => next_provider.clone(),
                            };
                            routes::History::change_named(
                                &state.history,
                                &cand_target,
                                next_target,
                                reason,
                                cand_group_name.as_deref(),
                                &from_label,
                                &to_label,
                            );
                            idx = next_usable_idx.unwrap();
                            local_attempts = 0;
                            oauth_ready_for_idx = false;
                            oauth_refreshed_for_idx = false;
                            continue;
                        }
                        paths::write_stderr_line(json!({
                            "event": "failover_blocked",
                            "group": cand_group_name,
                            "provider": cand_provider_name,
                            "next_provider": next_provider,
                            "reason": reason,
                            "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                        }));
                        failover_diag_headers.push((
                            "x-magpie-failover-skipped",
                            format!("{reason}:requires_idempotency_or_failover_on_5xx"),
                        ));
                    } else if next_meta.is_none()
                        && !skipped_targets.is_empty()
                        && (status_code == 429 || status_code >= 500)
                    {
                        failover_diag_headers.push((
                            "x-magpie-failover-skipped",
                            format!("backup_skipped:{}", skipped_targets.join(",")),
                        ));
                    }
                    if let Some((slot, total)) = cand_key_slot {
                        failover_diag_headers
                            .push(("x-magpie-key-slot", format!("{slot}/{total}")));
                    }
                    if !skipped_targets.is_empty() {
                        failover_diag_headers
                            .push(("x-magpie-skipped-targets", skipped_targets.join(",")));
                    }
                    if response.status() == StatusCode::TOO_MANY_REQUESTS
                        && (is_group || original_cooldown_keys.len() > 1)
                    {
                        let all_rem: Option<Vec<u64>> = original_cooldown_keys
                            .iter()
                            .map(|k| cooldown_remaining_ms(k).map(|(_, ms)| ms))
                            .collect();
                        if let Some(rems) = all_rem
                            && let Some(min_ms) = rems.into_iter().min()
                        {
                            let min_secs = min_ms
                                .div_ceil(1_000)
                                .clamp(1, state.cooldowns.retry_after_cap_secs);
                            retry_after_override = Some(min_secs);
                        }
                    }
                    let resp_status = response.status();
                    let resp_media = response_media_type(response.headers());

                    let cand_is_codex_oauth = prepared[idx]
                        .oauth_cfg
                        .as_ref()
                        .is_some_and(|o| o.config.provider == oauth::OAuthProviderKind::Codex);
                    let resp_is_sse = resp_media == "text/event-stream"
                        || (cand_is_codex_oauth
                            && resp_status == StatusCode::OK
                            && resp_media.is_empty());
                    let resp_no_body = parts.method == Method::HEAD
                        || matches!(
                            resp_status,
                            StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED
                        );
                    let resp_codex_collect = prepared[idx].codex_collect_sse
                        && resp_status == StatusCode::OK
                        && resp_is_sse;
                    let mut response = response;
                    let decoding =
                        decompress::prepare(response.headers_mut(), resp_no_body, resp_is_sse);
                    if let Err(reason) = decoding {
                        if let Some((ref next_provider, next_key_slot, ref next_target)) = next_meta
                            && allow_5xx_replay
                        {
                            did_failover = true;
                            state.usage_ledger.record_failover_usage(
                                &cand_ctx,
                                502,
                                usage::Tokens::from_headers(response.headers()).incomplete(),
                            );
                            let from_label = match cand_key_slot {
                                Some((slot, total)) if next_is_same_provider_key => {
                                    format!("{cand_provider_name}#key{slot}/{total}")
                                }
                                _ => cand_provider_name.clone(),
                            };
                            last_failover_from = Some(from_label.clone());
                            last_failover_reason = Some(reason.to_owned());
                            let to_label = match next_key_slot {
                                Some((slot, total)) if next_is_same_provider_key => {
                                    format!("{next_provider}#key{slot}/{total}")
                                }
                                _ => next_provider.clone(),
                            };
                            routes::History::change_named(
                                &state.history,
                                &cand_target,
                                next_target,
                                reason,
                                cand_group_name.as_deref(),
                                &from_label,
                                &to_label,
                            );
                            idx = next_usable_idx.unwrap();
                            local_attempts = 0;
                            oauth_ready_for_idx = false;
                            oauth_refreshed_for_idx = false;
                            continue;
                        }
                        if let Some((ref next_provider, _, _)) = next_meta {
                            paths::write_stderr_line(json!({
                                "event": "failover_blocked",
                                "group": cand_group_name,
                                "provider": cand_provider_name,
                                "next_provider": next_provider,
                                "reason": reason,
                                "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                            }));
                            failover_diag_headers.push((
                                "x-magpie-failover-skipped",
                                format!("{reason}:requires_idempotency_or_failover_on_5xx"),
                            ));
                        }
                        return record_upstream_body_failure(
                            &state,
                            usage::Tokens::from_headers(response.headers()).incomplete(),
                            &parts.method,
                            route,
                            estimate,
                            attempts,
                            req_started,
                            task_id_str,
                            ticket,
                            cand_ctx,
                            cand_mode,
                            group_members,
                            None,
                            reason,
                            did_failover,
                            last_failover_from,
                            last_failover_reason,
                            cand_redacted_count,
                            did_oauth_refresh,
                            &failover_diag_headers,
                        );
                    }
                    let mut decoding = decoding.expect("failed decoding handled above");
                    let should_validate_json = !resp_no_body
                        && !resp_is_sse
                        && !resp_codex_collect
                        && resp_status.is_success()
                        && (is_json_media_type(&resp_media)
                            || (cand_mode.is_some()
                                && resp_status == StatusCode::OK
                                && !prepared[idx].streaming));
                    if should_validate_json
                        || (resp_is_sse
                            && !resp_no_body
                            && resp_status == StatusCode::OK
                            && next_meta.is_some())
                    {
                        let resp_headers = response.headers().clone();
                        match check_upstream_body(
                            response,
                            decoding,
                            Duration::from_secs(timeout_secs),
                            &cand_path,
                            resp_is_sse,
                            next_meta.is_some(),
                            cand_mode,
                        )
                        .await
                        {
                            CheckedBody::Stream(upstream, decoder) => {
                                response = upstream;
                                decoding = decoder;
                            }
                            CheckedBody::PassthroughError(bytes, upstream_tokens) => {
                                break (
                                    UpstreamOutcome::BufferedJson {
                                        wrapped_error: true,
                                        status: resp_status,
                                        headers: resp_headers,
                                        bytes,
                                        completed_response: None,
                                        upstream_tokens,
                                    },
                                    idx,
                                    cand_ctx,
                                );
                            }
                            CheckedBody::Reply(raw_bytes, parsed_val) => {
                                let upstream_tokens = usage::Tokens::from_json(&parsed_val);
                                if let Some(mode) = cand_mode {
                                    let invalid_field =
                                        Some(bridge::invalid_field(mode, &parsed_val));
                                    if let Some(translated) = bridge::translate_json_value(
                                        mode,
                                        parsed_val,
                                        previous_response_id.as_deref(),
                                    ) {
                                        let completed_response = if pending_responses_turn.is_some()
                                        {
                                            serde_json::from_slice::<Value>(&translated)
                                                .ok()
                                                .filter(|v| {
                                                    v.get("object").and_then(Value::as_str)
                                                        == Some("response")
                                                })
                                        } else {
                                            None
                                        };
                                        {
                                            let mut hist = state.history.lock().unwrap();
                                            hist.current =
                                                Some(cand_target.origin().ascii_serialization());
                                            hist.current_provider =
                                                Some(cand_provider_name.clone());
                                        }
                                        break (
                                            UpstreamOutcome::BufferedJson {
                                                wrapped_error: false,
                                                status: resp_status,
                                                headers: resp_headers,
                                                bytes: translated,
                                                completed_response,
                                                upstream_tokens,
                                            },
                                            idx,
                                            cand_ctx,
                                        );
                                    }
                                    let reason = "invalid_bridge_json";
                                    if let Some((ref next_provider, next_key_slot, ref next_target)) =
                                        next_meta
                                        && allow_5xx_replay
                                    {
                                        did_failover = true;
                                        state.usage_ledger.record_failover_usage(
                                            &cand_ctx,
                                            502,
                                            usage::Tokens::from_headers(&resp_headers)
                                                .merged(upstream_tokens),
                                        );
                                        let from_label = match cand_key_slot {
                                            Some((slot, total)) if next_is_same_provider_key => {
                                                format!("{cand_provider_name}#key{slot}/{total}")
                                            }
                                            _ => cand_provider_name.clone(),
                                        };
                                        last_failover_from = Some(from_label.clone());
                                        last_failover_reason = Some(reason.to_owned());
                                        let to_label = match next_key_slot {
                                            Some((slot, total)) if next_is_same_provider_key => {
                                                format!("{next_provider}#key{slot}/{total}")
                                            }
                                            _ => next_provider.clone(),
                                        };
                                        routes::History::change_named(
                                            &state.history,
                                            &cand_target,
                                            next_target,
                                            reason,
                                            cand_group_name.as_deref(),
                                            &from_label,
                                            &to_label,
                                        );
                                        idx = next_usable_idx.unwrap();
                                        local_attempts = 0;
                                        oauth_ready_for_idx = false;
                                        oauth_refreshed_for_idx = false;
                                        continue;
                                    }
                                    if let Some((ref next_provider, _, _)) = next_meta {
                                        paths::write_stderr_line(json!({
                                            "event": "failover_blocked",
                                            "group": cand_group_name,
                                            "provider": cand_provider_name,
                                            "next_provider": next_provider,
                                            "reason": reason,
                                            "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                                        }));
                                        failover_diag_headers.push((
                                            "x-magpie-failover-skipped",
                                            format!(
                                                "{reason}:requires_idempotency_or_failover_on_5xx"
                                            ),
                                        ));
                                    }
                                    return record_upstream_body_failure(
                                        &state,
                                        usage::Tokens::from_headers(&resp_headers)
                                            .merged(upstream_tokens),
                                        &parts.method,
                                        route,
                                        estimate,
                                        attempts,
                                        req_started,
                                        task_id_str,
                                        ticket,
                                        cand_ctx,
                                        cand_mode,
                                        group_members,
                                        invalid_field,
                                        if prepared[idx].streaming {
                                            "invalid_upstream_content_type"
                                        } else {
                                            reason
                                        },
                                        did_failover,
                                        last_failover_from,
                                        last_failover_reason,
                                        cand_redacted_count,
                                        did_oauth_refresh,
                                        &failover_diag_headers,
                                    );
                                }
                                let completed_response = if pending_responses_turn.is_some()
                                    && parsed_val.get("object").and_then(Value::as_str)
                                        == Some("response")
                                {
                                    Some(parsed_val)
                                } else {
                                    None
                                };
                                {
                                    let mut hist = state.history.lock().unwrap();
                                    hist.current = Some(cand_target.origin().ascii_serialization());
                                    hist.current_provider = Some(cand_provider_name.clone());
                                }
                                break (
                                    UpstreamOutcome::BufferedJson {
                                        wrapped_error: false,
                                        status: resp_status,
                                        headers: resp_headers,
                                        bytes: raw_bytes,
                                        completed_response,
                                        upstream_tokens,
                                    },
                                    idx,
                                    cand_ctx,
                                );
                            }
                            CheckedBody::Failure(reason, tokens) => {
                                if let Some((ref next_provider, next_key_slot, ref next_target)) =
                                    next_meta
                                    && (allow_5xx_replay || is_safe_unprocessed_failover(reason))
                                {
                                    if subscription_failover && reason == "upstream_error_in_200" {
                                        cool_subscription_member(
                                            &state,
                                            &cand_provider_name,
                                            credential,
                                            cand_ctx.account.as_deref(),
                                            cand_group_name.as_deref(),
                                            reason,
                                        );
                                    }
                                    did_failover = true;
                                    state
                                        .usage_ledger
                                        .record_failover_usage(&cand_ctx, 502, tokens);
                                    let from_label = match cand_key_slot {
                                        Some((slot, total)) if next_is_same_provider_key => {
                                            format!("{cand_provider_name}#key{slot}/{total}")
                                        }
                                        _ => cand_provider_name.clone(),
                                    };
                                    last_failover_from = Some(from_label.clone());
                                    last_failover_reason = Some(reason.to_owned());
                                    let to_label = match next_key_slot {
                                        Some((slot, total)) if next_is_same_provider_key => {
                                            format!("{next_provider}#key{slot}/{total}")
                                        }
                                        _ => next_provider.clone(),
                                    };
                                    routes::History::change_named(
                                        &state.history,
                                        &cand_target,
                                        next_target,
                                        reason,
                                        cand_group_name.as_deref(),
                                        &from_label,
                                        &to_label,
                                    );
                                    idx = next_usable_idx.unwrap();
                                    local_attempts = 0;
                                    oauth_ready_for_idx = false;
                                    oauth_refreshed_for_idx = false;
                                    continue;
                                }
                                if let Some((ref next_provider, _, _)) = next_meta {
                                    paths::write_stderr_line(json!({
                                        "event": "failover_blocked",
                                        "group": cand_group_name,
                                        "provider": cand_provider_name,
                                        "next_provider": next_provider,
                                        "reason": reason,
                                        "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                                    }));
                                    failover_diag_headers.push((
                                        "x-magpie-failover-skipped",
                                        format!("{reason}:requires_idempotency_or_failover_on_5xx"),
                                    ));
                                }
                                return record_upstream_body_failure(
                                    &state,
                                    tokens,
                                    &parts.method,
                                    route,
                                    estimate,
                                    attempts,
                                    req_started,
                                    task_id_str,
                                    ticket,
                                    cand_ctx,
                                    cand_mode,
                                    group_members,
                                    None,
                                    reason,
                                    did_failover,
                                    last_failover_from,
                                    last_failover_reason,
                                    cand_redacted_count,
                                    did_oauth_refresh,
                                    &failover_diag_headers,
                                );
                            }
                        }
                    }
                    {
                        let mut hist = state.history.lock().unwrap();
                        hist.current = Some(cand_target.origin().ascii_serialization());
                        hist.current_provider = Some(cand_provider_name.clone());
                    }
                    break (
                        UpstreamOutcome::Streaming(response, decoding),
                        idx,
                        cand_ctx,
                    );
                }
                Err(err) if err.is_connect() && local_attempts < attempt_limit => continue,
                Err(err) => {
                    let proxy_unreachable = upstream_proxy::is_proxy_connect_error(&err)
                        .then(|| state.upstream_proxy.proxy_for_url(&cand_target))
                        .flatten()
                        .map(|u| upstream_proxy::redact_proxy_url(&u));
                    if let Some(ref dead_proxy) = proxy_unreachable
                        && !unreachable_proxies.iter().any(|p| p == dead_proxy)
                    {
                        unreachable_proxies.push(dead_proxy.clone());
                    }
                    let next_distinct_idx = if err.is_connect() {
                        prepared[(idx + 1)..]
                            .iter()
                            .position(|c| {
                                c.target != cand_target
                                    && !is_target_using_unreachable_proxy(
                                        &state.upstream_proxy,
                                        &c.target,
                                        &unreachable_proxies,
                                    )
                            })
                            .map(|off| idx + 1 + off)
                    } else {
                        prepared[(idx + 1)..]
                            .iter()
                            .position(|c| {
                                !is_target_using_unreachable_proxy(
                                    &state.upstream_proxy,
                                    &c.target,
                                    &unreachable_proxies,
                                )
                            })
                            .map(|off| idx + 1 + off)
                    };
                    if let Some(next_i) = next_distinct_idx
                        && may_switch_after_send(&err, allow_5xx_replay || subscription_failover)
                    {
                        let next_cand = &prepared[next_i];
                        let reason = if proxy_unreachable.is_some() {
                            "upstream_proxy_unreachable"
                        } else if err.is_timeout() {
                            "timeout"
                        } else if err.is_connect() {
                            "connect_failed"
                        } else {
                            "disconnect_before_headers"
                        };
                        // A dead proxy is the way out, not the account.
                        if subscription_failover && proxy_unreachable.is_none() {
                            cool_subscription_member(
                                &state,
                                &cand_provider_name,
                                credential,
                                cand_ctx.account.as_deref(),
                                cand_group_name.as_deref(),
                                reason,
                            );
                        }
                        state.usage_ledger.record_failover(&cand_ctx, 502);
                        did_failover = true;
                        last_failover_from = Some(cand_provider_name.clone());
                        last_failover_reason = Some(reason.to_owned());
                        routes::History::change_named(
                            &state.history,
                            &cand_target,
                            &next_cand.target,
                            reason,
                            cand_group_name.as_deref(),
                            &cand_provider_name,
                            &next_cand.provider_name,
                        );
                        idx = next_i;
                        local_attempts = 0;
                        oauth_ready_for_idx = false;
                        oauth_refreshed_for_idx = false;
                        continue;
                    }
                    if !upstream_contacted && err.is_connect() {
                        state.release_duplicate(duplicate_key);
                        if let Some(t) = ticket {
                            state.tasks.release(t);
                        }
                    }
                    let reason = if proxy_unreachable.is_some() {
                        "upstream_proxy_unreachable"
                    } else if err.is_connect() {
                        "upstream_connect_failed"
                    } else if send_failure(&err) == "disconnect_before_headers" {
                        "upstream_disconnected_before_headers"
                    } else {
                        "upstream_request_failed"
                    };
                    state.usage_ledger.record_completion(
                        &cand_ctx,
                        StatusCode::BAD_GATEWAY.as_u16(),
                        true,
                        0,
                        None,
                        None,
                    );
                    log(
                        route,
                        StatusCode::BAD_GATEWAY,
                        estimate,
                        attempts,
                        Some(reason),
                    );
                    if let Some(redacted_proxy) = proxy_unreachable {
                        return proxy_unreachable_failure(
                            &redacted_proxy,
                            attempts.into(),
                            u64::from(attempt_limit) * total_targets as u64,
                        );
                    }
                    return send_failure_response(
                        reason,
                        cand_mode,
                        group_members,
                        attempts,
                        u64::from(attempt_limit) * total_targets as u64,
                        next_distinct_idx.is_some() && !allow_5xx_replay && !subscription_failover,
                    );
                }
            }
        };
        let (resp, chosen_idx, ctx) = chosen_response;
        let chosen = &prepared[chosen_idx];
        let succeeded = match &resp {
            UpstreamOutcome::BufferedJson {
                status,
                wrapped_error,
                ..
            } => status.is_success() && !wrapped_error,
            UpstreamOutcome::Streaming(response, _) => response.status().is_success(),
        };
        reflected_key = upstream_key(&chosen.headers);
        if succeeded && !chosen.model.is_empty() {
            let model_key = cooldown_keys(chosen).model;
            state.cooldowns.model_ready(
                &model_key,
                share::now_unix_ms().saturating_sub(req_started.elapsed().as_millis()),
            );
        }
        if is_group && state.slow.enabled() {
            slow_key = Some(format!("{}/{}", chosen.provider_name, chosen.model));
        }
        if state.config.stream_resume && chosen.mode.is_none() && !chosen.codex_collect_sse {
            let chosen_apply_privacy = chosen.apply_privacy;
            let resume_target = |c: &PreparedCandidate| {
                if c.target.scheme() == "magpie-plugin" {
                    return None;
                }
                let mut headers = c.headers.clone();
                headers.remove(header::CONTENT_LENGTH);
                let body = if parts.method == Method::POST && c.apply_privacy && !c.privacy_redacted
                {
                    state.privacy.redact_request_json(&c.body).0
                } else {
                    c.body.clone()
                };
                Url::parse(&registry::join_upstream_url(&c.target, &c.path))
                    .ok()
                    .map(|url| resume::Target {
                        label: c.provider_name.clone(),
                        url,
                        headers,
                        body,
                    })
            };
            resume_targets.extend(resume_target(chosen));
            if let Some(next) = prepared[chosen_idx + 1..].iter().find(|c| {
                c.mode.is_none()
                    && c.path == chosen.path
                    && c.oauth_cfg.is_none()
                    && !c.codex_collect_sse
                    && c.apply_privacy == chosen_apply_privacy
                    && !is_target_using_unreachable_proxy(
                        &state.upstream_proxy,
                        &c.target,
                        &unreachable_proxies,
                    )
            }) {
                resume_targets.extend(resume_target(next));
            }
        }
        let is_codex_oauth = chosen
            .oauth_cfg
            .as_ref()
            .is_some_and(|o| o.config.provider == oauth::OAuthProviderKind::Codex);
        (
            resp,
            chosen.mode,
            chosen.streaming,
            chosen.include_usage,
            is_codex_oauth,
            chosen.codex_collect_sse,
            ctx,
            Some((
                chosen.provider_name.clone(),
                chosen.model.clone(),
                chosen.group_name.clone(),
            )),
            chosen.apply_privacy,
            chosen.redacted_count,
        )
    } else {
        // A provider route can fall through here (e.g. a legacy passthrough
        // binding). Its resolved spec cannot authorize the raw forwarded model.
        if provider_route
            && let Some(caller) = restricted
            && !caller.allows_model(None, request_model.as_deref())
        {
            return caller_model_forbidden(route, estimate, caller);
        }
        // Only explicitly configured URLs can receive unrouted requests.
        let legacy_route = match explicit_mode {
            Some(bridge::Mode::MessagesToChat) => "/v1/chat/completions",
            Some(bridge::Mode::ChatToMessages | bridge::Mode::ResponsesToMessages) => {
                "/v1/messages"
            }
            _ => route,
        };
        let targets = state.config.targets(Some(legacy_route));
        if targets.is_empty() {
            let reason = "unroutable_model";
            log(route, REJECTED, estimate, 0, Some(reason));
            return failure(REJECTED, reason, 0, 0, "routes");
        }
        let (body, redacted_count) = if privacy_on && parts.method == Method::POST {
            if let Some(val) = parsed_json_body.as_mut() {
                let count = state.privacy.redact_request_value(val);
                if count > 0 {
                    match serde_json::to_vec(val) {
                        Ok(bytes) => (Bytes::from(bytes), count),
                        Err(_) => (body, 0),
                    }
                } else {
                    (body, 0)
                }
            } else {
                state.privacy.redact_request_json(&body)
            }
        } else {
            (body, 0)
        };
        let (
            mut active_mode,
            mut req_path,
            mut req_body,
            mut req_headers,
            mut active_streaming,
            mut active_include_usage,
        ) = match explicit_mode {
            Some(bridge::Mode::MessagesToChat) => {
                if parts.method != Method::POST || parts.uri.query().is_some() {
                    return bridge::error(REJECTED);
                }
                let Ok((converted, streaming)) = (match parsed_json_body.take() {
                    Some(v) => bridge::request_from_value(v),
                    None => bridge::request(&body),
                }) else {
                    return bridge::error(REJECTED);
                };
                let bridge_headers = if let Some(key) = configured_key(&state.config.openai_api_key)
                {
                    let Some(h) = openai_bridge_headers(key, idem.as_ref()) else {
                        return bridge::error(REJECTED);
                    };
                    h
                } else {
                    let auth = headers.get(header::AUTHORIZATION).cloned();
                    let key = headers.get("x-api-key").cloned();
                    let mut h = HeaderMap::new();
                    h.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                    h.insert(header::ACCEPT_ENCODING, "identity".parse().unwrap());
                    if let Some(a) = auth {
                        h.insert(header::AUTHORIZATION, a);
                    } else if let Some(k) = key {
                        let Some(a) = k
                            .to_str()
                            .ok()
                            .and_then(|v| format!("Bearer {v}").parse().ok())
                        else {
                            return bridge::error(REJECTED);
                        };
                        h.insert(header::AUTHORIZATION, a);
                    }
                    if let Some(i) = idem.as_ref() {
                        h.insert("idempotency-key", i.clone());
                    }
                    h
                };
                (
                    Some(bridge::Mode::MessagesToChat),
                    "/v1/chat/completions",
                    converted,
                    bridge_headers,
                    streaming,
                    false,
                )
            }
            Some(bridge::Mode::ChatToMessages) => {
                if parts.method != Method::POST || parts.uri.query().is_some() {
                    return bridge::chat_error(REJECTED);
                }
                let Ok((converted, streaming, include_usage)) = (match parsed_json_body.as_ref() {
                    Some(v) => bridge::chat_request_from_value(v),
                    None => bridge::chat_request(&body),
                }) else {
                    return bridge::chat_error(REJECTED);
                };
                let bridge_headers =
                    if let Some(key) = configured_key(&state.config.anthropic_api_key) {
                        let Some(h) = anthropic_bridge_headers(key, idem.as_ref()) else {
                            return bridge::chat_error(REJECTED);
                        };
                        h
                    } else if let Some(key) = headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        let Some(h) = anthropic_bridge_headers(key, idem.as_ref()) else {
                            return bridge::chat_error(REJECTED);
                        };
                        h
                    } else {
                        // Never forward OpenAI Authorization credentials to Anthropic.
                        log(
                            route,
                            StatusCode::UNAUTHORIZED,
                            estimate,
                            0,
                            Some("missing_anthropic_credential"),
                        );
                        return bridge::chat_error(StatusCode::UNAUTHORIZED);
                    };
                (
                    Some(bridge::Mode::ChatToMessages),
                    "/v1/messages",
                    converted,
                    bridge_headers,
                    streaming,
                    include_usage,
                )
            }
            Some(bridge::Mode::ResponsesToMessages) => {
                if parts.method != Method::POST || parts.uri.query().is_some() {
                    let reason = "unsupported_stateful_responses";
                    log(route, REJECTED, estimate, 0, Some(reason));
                    return bridge::responses_reject(
                        reason,
                        "only POST /bridge/v1/responses without query parameters is supported",
                    );
                }
                let (converted, streaming) = match parsed_json_body.as_ref() {
                    Some(v) => {
                        match bridge::responses_request_with_sessions_from_value(
                            v,
                            Some(&mut history),
                        ) {
                            Ok(parsed) => parsed,
                            Err((reason, detail)) => {
                                log(route, REJECTED, estimate, 0, Some(reason));
                                return bridge::responses_reject(reason, detail);
                            }
                        }
                    }
                    None => {
                        match bridge::responses_request_with_sessions(&body, Some(&mut history)) {
                            Ok(parsed) => parsed,
                            Err((reason, detail)) => {
                                log(route, REJECTED, estimate, 0, Some(reason));
                                return bridge::responses_reject(reason, detail);
                            }
                        }
                    }
                };
                let bridge_headers =
                    if let Some(key) = configured_key(&state.config.anthropic_api_key) {
                        let Some(h) = anthropic_bridge_headers(key, idem.as_ref()) else {
                            return bridge::responses_error(REJECTED);
                        };
                        h
                    } else if let Some(key) = headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                    {
                        let Some(h) = anthropic_bridge_headers(key, idem.as_ref()) else {
                            return bridge::responses_error(REJECTED);
                        };
                        h
                    } else {
                        // Never forward OpenAI Authorization credentials to Anthropic.
                        log(
                            route,
                            StatusCode::UNAUTHORIZED,
                            estimate,
                            0,
                            Some("missing_anthropic_credential"),
                        );
                        return bridge::responses_error(StatusCode::UNAUTHORIZED);
                    };
                (
                    Some(bridge::Mode::ResponsesToMessages),
                    "/v1/messages",
                    converted,
                    bridge_headers,
                    streaming,
                    false,
                )
            }
            Some(
                bridge::Mode::MessagesToResponses
                | bridge::Mode::ResponsesToChat
                | bridge::Mode::GeminiToMessages
                | bridge::Mode::GeminiToChat,
            ) => unreachable!(),
            None => (None, path, body, headers, false, false),
        };
        let cross_plan: Option<CrossPlan<'_>> =
            if explicit_mode.is_none() && parts.method == Method::POST {
                match route {
                    "/v1/chat/completions" if parts.uri.query().is_none() => state
                        .config
                        .routes
                        .anthropic_upstream
                        .as_ref()
                        .filter(|url| !targets.contains(url))
                        .and_then(|url| {
                            let key = configured_key(&state.config.anthropic_api_key)?;
                            let ant_headers = anthropic_bridge_headers(key, idem.as_ref())?;
                            let (translated, streaming, include_usage) =
                                match parsed_json_body.as_ref() {
                                    Some(v) => bridge::chat_request_from_value(v).ok()?,
                                    None => bridge::chat_request(&req_body).ok()?,
                                };
                            Some(CrossPlan {
                                target: url,
                                path: "/v1/messages",
                                mode: bridge::Mode::ChatToMessages,
                                body: translated,
                                headers: ant_headers,
                                streaming,
                                include_usage,
                            })
                        }),
                    "/v1/messages" => state
                        .config
                        .routes
                        .openai_upstream
                        .as_ref()
                        .filter(|url| !targets.contains(url))
                        .and_then(|url| {
                            let key = configured_key(&state.config.openai_api_key)?;
                            let oa_headers = openai_bridge_headers(key, idem.as_ref())?;
                            let (translated, streaming) = match parsed_json_body.clone() {
                                Some(v) => bridge::request_from_value(v).ok()?,
                                None => bridge::request(&req_body).ok()?,
                            };
                            Some(CrossPlan {
                                target: url,
                                path: "/v1/chat/completions",
                                mode: bridge::Mode::MessagesToChat,
                                body: translated,
                                headers: oa_headers,
                                streaming,
                                include_usage: false,
                            })
                        }),
                    "/v1/responses" if parts.uri.query().is_none() => state
                        .config
                        .routes
                        .anthropic_upstream
                        .as_ref()
                        .filter(|url| !targets.contains(url))
                        .and_then(|url| {
                            let key = configured_key(&state.config.anthropic_api_key)?;
                            let ant_headers = anthropic_bridge_headers(key, idem.as_ref())?;
                            let (translated, streaming) = match parsed_json_body.as_ref() {
                                Some(v) => bridge::responses_request_with_sessions_from_value(
                                    v,
                                    Some(&mut history),
                                )
                                .ok()?,
                                None => bridge::responses_request_with_sessions(
                                    &req_body,
                                    Some(&mut history),
                                )
                                .ok()?,
                            };
                            Some(CrossPlan {
                                target: url,
                                path: "/v1/messages",
                                mode: bridge::Mode::ResponsesToMessages,
                                body: translated,
                                headers: ant_headers,
                                streaming,
                                include_usage: false,
                            })
                        }),
                    _ => None,
                }
            } else {
                None
            };
        // Free parsed JSON DOM and raw index before entering upstream I/O loop.
        drop(parsed_json_body);
        drop(raw_json_index);
        let mut index = 0;
        let mut used_cross = false;
        let mut local_attempts = 0;
        let mut unreachable_proxies: Vec<String> = Vec::new();
        let total_targets = targets.len() + usize::from(cross_plan.is_some());
        let (resp, final_target) = loop {
            let target = if used_cross {
                cross_plan.as_ref().unwrap().target
            } else {
                targets[index]
            };
            let next_usable = find_next_legacy(
                used_cross,
                index,
                &targets,
                cross_plan.as_ref(),
                None,
                &state.upstream_proxy,
                &unreachable_proxies,
            );
            let next = next_usable.map(|(_, url)| url);
            attempts += 1;
            local_attempts += 1;
            if let Some(guard) = &in_flight_guard {
                guard.set_provider(&target.origin().ascii_serialization());
            }
            // Re-evaluate every attempt, including bridge and fallback targets.
            let ua = direct_user_agent(&reg_snap, target, caller_ua.as_ref());
            req_headers.remove(header::USER_AGENT);
            if let Some(ua) = ua {
                req_headers.insert(header::USER_AGENT, ua);
            }
            let request = state
                .client
                .request(
                    parts.method.clone(),
                    registry::join_upstream_url(target, req_path),
                )
                .headers(req_headers.clone())
                .body(req_body.clone())
                .send();
            let timeout_secs = state.config.upstream_timeout_secs;
            state.health.demand(&state, &reg_snap, false);
            let result = tokio::time::timeout(Duration::from_secs(timeout_secs), request).await;
            if status::needs_recheck(&result) {
                state.health.demand(&state, &reg_snap, true);
            }
            upstream_contacted |= !matches!(&result, Ok(Err(err)) if err.is_connect());
            let sent = match result {
                Ok(result) => {
                    log_attempt(
                        &target.origin().ascii_serialization(),
                        attempts,
                        result.as_ref().map_err(send_failure),
                    );
                    result
                }
                Err(_) => {
                    log_attempt(
                        &target.origin().ascii_serialization(),
                        attempts,
                        Err("header_timeout"),
                    );
                    if let Some(next) = next.filter(|_| replay) {
                        did_failover = true;
                        let origin = target.origin().ascii_serialization();
                        last_failover_from = Some(origin.clone());
                        last_failover_reason = Some("header_timeout".to_owned());
                        let ctx = ledger::RecordContext {
                            provider: origin,
                            group: None,
                            agent: resolved_agent.clone(),
                            client: client_name.clone(),
                            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                            model: request_model.clone(),
                            request_model: request_model.clone(),
                            account: None,
                            route: public_path(route).to_owned(),
                            input_bytes: estimate,
                            price: None,
                            ttfb_ms: None,
                        };
                        state.usage_ledger.record_failover(&ctx, 504);
                        routes::History::change(&state.history, target, next, "header_timeout");
                        match next_usable.unwrap().0 {
                            LegacyNext::Target(next_i) => {
                                index = next_i;
                            }
                            LegacyNext::Cross => {
                                let plan = cross_plan.as_ref().unwrap();
                                used_cross = true;
                                active_mode = Some(plan.mode);
                                active_streaming = plan.streaming;
                                active_include_usage = plan.include_usage;
                                req_path = plan.path;
                                req_body = plan.body.clone();
                                req_headers = plan.headers.clone();
                            }
                        }
                        local_attempts = 0;
                        continue;
                    }
                    if let Some(next_url) = next {
                        paths::write_stderr_line(json!({
                            "event": "failover_blocked",
                            "provider": target.origin().ascii_serialization(),
                            "next_provider": next_url.origin().ascii_serialization(),
                            "reason": "header_timeout",
                            "detail": "5xx_requires_idempotency_or_failover_on_5xx",
                        }));
                        failover_diag_headers.push((
                            "x-magpie-failover-skipped",
                            "header_timeout:requires_idempotency_or_failover_on_5xx".to_owned(),
                        ));
                    }
                    log(
                        route,
                        StatusCode::GATEWAY_TIMEOUT,
                        estimate,
                        attempts,
                        Some("header_timeout"),
                    );
                    let mut resp = if let Some(mode) = active_mode {
                        bridge::request_failure(mode, StatusCode::GATEWAY_TIMEOUT, group_members)
                    } else {
                        failure(
                            StatusCode::GATEWAY_TIMEOUT,
                            "header_timeout",
                            timeout_secs,
                            timeout_secs,
                            "seconds",
                        )
                    };
                    resp.headers_mut()
                        .insert("x-should-retry", HeaderValue::from_static("false"));
                    if did_failover {
                        if let Some(ref from) = last_failover_from
                            && let Ok(val) = from.parse()
                        {
                            resp.headers_mut().insert("x-magpie-failover-from", val);
                        }
                        if let Some(ref reason) = last_failover_reason
                            && let Ok(val) = reason.parse()
                        {
                            resp.headers_mut().insert("x-magpie-failover-reason", val);
                        }
                    }
                    for (name, value) in &failover_diag_headers {
                        if let Ok(val) = value.parse() {
                            resp.headers_mut().insert(*name, val);
                        }
                    }
                    return resp;
                }
            };
            match sent {
                Ok(response) => {
                    state.rate_limits.observe_headers(
                        &target.origin().ascii_serialization(),
                        response.headers(),
                    );
                    let status_code = response.status().as_u16();
                    let (response, reason) = if (replay || status_code == 529) && next.is_some() {
                        routes::classify(
                            response,
                            classification_timeout(status_code, timeout_secs),
                        )
                        .await
                    } else {
                        (response, None)
                    };
                    if let (Some(next), Some(reason)) = (next, reason) {
                        did_failover = true;
                        let origin = target.origin().ascii_serialization();
                        last_failover_from = Some(origin.clone());
                        last_failover_reason = Some(reason.to_owned());
                        let ctx = ledger::RecordContext {
                            provider: origin,
                            group: None,
                            agent: resolved_agent.clone(),
                            client: client_name.clone(),
                            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                            model: request_model.clone(),
                            request_model: request_model.clone(),
                            account: None,
                            route: public_path(route).to_owned(),
                            input_bytes: estimate,
                            price: None,
                            ttfb_ms: None,
                        };
                        state.usage_ledger.record_failover_usage(
                            &ctx,
                            status_code,
                            failed_attempt_usage(response, req_path),
                        );
                        routes::History::change(&state.history, target, next, reason);
                        match next_usable.unwrap().0 {
                            LegacyNext::Target(next_i) => {
                                index = next_i;
                            }
                            LegacyNext::Cross => {
                                let plan = cross_plan.as_ref().unwrap();
                                used_cross = true;
                                active_mode = Some(plan.mode);
                                active_streaming = plan.streaming;
                                active_include_usage = plan.include_usage;
                                req_path = plan.path;
                                req_body = plan.body.clone();
                                req_headers = plan.headers.clone();
                            }
                        }
                        local_attempts = 0;
                        continue;
                    }
                    let resp_status = response.status();
                    let resp_media = response_media_type(response.headers());

                    let resp_is_sse = resp_media == "text/event-stream";
                    let resp_no_body = parts.method == Method::HEAD
                        || matches!(
                            resp_status,
                            StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED
                        );
                    let mut response = response;
                    let decoding =
                        decompress::prepare(response.headers_mut(), resp_no_body, resp_is_sse);
                    if let Err(reason) = decoding {
                        let origin = target.origin().ascii_serialization();
                        let legacy_ctx = ledger::RecordContext {
                            provider: origin.clone(),
                            group: None,
                            agent: resolved_agent.clone(),
                            client: client_name.clone(),
                            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                            model: request_model.clone(),
                            request_model: request_model.clone(),
                            account: None,
                            route: public_path(route).to_owned(),
                            input_bytes: estimate,
                            price: pricing::resolve_price(
                                &reg_snap.pricing_overrides,
                                &origin,
                                request_model.as_deref(),
                            ),
                            ttfb_ms: None,
                        };
                        if let Some(next) = next.filter(|_| replay) {
                            did_failover = true;
                            last_failover_from = Some(origin.clone());
                            last_failover_reason = Some(reason.to_owned());
                            state.usage_ledger.record_failover_usage(
                                &legacy_ctx,
                                502,
                                usage::Tokens::from_headers(response.headers()).incomplete(),
                            );
                            routes::History::change(&state.history, target, next, reason);
                            match next_usable.unwrap().0 {
                                LegacyNext::Target(next_i) => {
                                    index = next_i;
                                }
                                LegacyNext::Cross => {
                                    let plan = cross_plan.as_ref().unwrap();
                                    used_cross = true;
                                    active_mode = Some(plan.mode);
                                    active_streaming = plan.streaming;
                                    active_include_usage = plan.include_usage;
                                    req_path = plan.path;
                                    req_body = plan.body.clone();
                                    req_headers = plan.headers.clone();
                                }
                            }
                            local_attempts = 0;
                            continue;
                        }
                        return record_upstream_body_failure(
                            &state,
                            usage::Tokens::from_headers(response.headers()).incomplete(),
                            &parts.method,
                            route,
                            estimate,
                            attempts,
                            req_started,
                            task_id_str,
                            ticket,
                            legacy_ctx,
                            active_mode,
                            group_members,
                            None,
                            reason,
                            did_failover,
                            last_failover_from,
                            last_failover_reason,
                            redacted_count,
                            did_oauth_refresh,
                            &failover_diag_headers,
                        );
                    }
                    let mut decoding = decoding.expect("failed decoding handled above");
                    let should_validate_json = !resp_no_body
                        && !resp_is_sse
                        && resp_status.is_success()
                        && (is_json_media_type(&resp_media)
                            || (active_mode.is_some()
                                && resp_status == StatusCode::OK
                                && !active_streaming));
                    if should_validate_json
                        || (resp_is_sse
                            && !resp_no_body
                            && resp_status == StatusCode::OK
                            && next.is_some())
                    {
                        let resp_headers = response.headers().clone();
                        let origin = target.origin().ascii_serialization();
                        let legacy_ctx = || ledger::RecordContext {
                            provider: origin.clone(),
                            group: None,
                            agent: resolved_agent.clone(),
                            client: client_name.clone(),
                            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                            model: request_model.clone(),
                            request_model: request_model.clone(),
                            account: None,
                            route: public_path(route).to_owned(),
                            input_bytes: estimate,
                            price: pricing::resolve_price(
                                &reg_snap.pricing_overrides,
                                &origin,
                                request_model.as_deref(),
                            ),
                            ttfb_ms: None,
                        };
                        match check_upstream_body(
                            response,
                            decoding,
                            Duration::from_secs(timeout_secs),
                            req_path,
                            resp_is_sse,
                            next.is_some(),
                            active_mode,
                        )
                        .await
                        {
                            CheckedBody::Stream(upstream, decoder) => {
                                response = upstream;
                                decoding = decoder;
                            }
                            CheckedBody::PassthroughError(bytes, upstream_tokens) => {
                                break (
                                    UpstreamOutcome::BufferedJson {
                                        wrapped_error: true,
                                        status: resp_status,
                                        headers: resp_headers,
                                        bytes,
                                        completed_response: None,
                                        upstream_tokens,
                                    },
                                    origin,
                                );
                            }
                            CheckedBody::Reply(raw_bytes, parsed_val) => {
                                let upstream_tokens = usage::Tokens::from_json(&parsed_val);
                                if let Some(mode) = active_mode {
                                    let invalid_field =
                                        Some(bridge::invalid_field(mode, &parsed_val));
                                    if let Some(translated) = bridge::translate_json_value(
                                        mode,
                                        parsed_val,
                                        previous_response_id.as_deref(),
                                    ) {
                                        let completed_response = if pending_responses_turn.is_some()
                                        {
                                            serde_json::from_slice::<Value>(&translated)
                                                .ok()
                                                .filter(|v| {
                                                    v.get("object").and_then(Value::as_str)
                                                        == Some("response")
                                                })
                                        } else {
                                            None
                                        };
                                        state.history.lock().unwrap().current =
                                            Some(target.origin().ascii_serialization());
                                        break (
                                            UpstreamOutcome::BufferedJson {
                                                wrapped_error: false,
                                                status: resp_status,
                                                headers: resp_headers,
                                                bytes: translated,
                                                completed_response,
                                                upstream_tokens,
                                            },
                                            origin,
                                        );
                                    }
                                    let reason = "invalid_bridge_json";
                                    if let Some(next) = next.filter(|_| replay) {
                                        did_failover = true;
                                        last_failover_from = Some(origin.clone());
                                        last_failover_reason = Some(reason.to_owned());
                                        state.usage_ledger.record_failover_usage(
                                            &legacy_ctx(),
                                            502,
                                            usage::Tokens::from_headers(&resp_headers)
                                                .merged(upstream_tokens),
                                        );
                                        routes::History::change(
                                            &state.history,
                                            target,
                                            next,
                                            reason,
                                        );
                                        match next_usable.unwrap().0 {
                                            LegacyNext::Target(next_i) => {
                                                index = next_i;
                                            }
                                            LegacyNext::Cross => {
                                                let plan = cross_plan.as_ref().unwrap();
                                                used_cross = true;
                                                active_mode = Some(plan.mode);
                                                active_streaming = plan.streaming;
                                                active_include_usage = plan.include_usage;
                                                req_path = plan.path;
                                                req_body = plan.body.clone();
                                                req_headers = plan.headers.clone();
                                            }
                                        }
                                        local_attempts = 0;
                                        continue;
                                    }
                                    return record_upstream_body_failure(
                                        &state,
                                        usage::Tokens::from_headers(&resp_headers)
                                            .merged(upstream_tokens),
                                        &parts.method,
                                        route,
                                        estimate,
                                        attempts,
                                        req_started,
                                        task_id_str,
                                        ticket,
                                        legacy_ctx(),
                                        active_mode,
                                        group_members,
                                        invalid_field,
                                        if active_streaming {
                                            "invalid_upstream_content_type"
                                        } else {
                                            reason
                                        },
                                        did_failover,
                                        last_failover_from,
                                        last_failover_reason,
                                        redacted_count,
                                        did_oauth_refresh,
                                        &failover_diag_headers,
                                    );
                                }
                                let completed_response = if pending_responses_turn.is_some()
                                    && parsed_val.get("object").and_then(Value::as_str)
                                        == Some("response")
                                {
                                    Some(parsed_val)
                                } else {
                                    None
                                };
                                state.history.lock().unwrap().current =
                                    Some(target.origin().ascii_serialization());
                                break (
                                    UpstreamOutcome::BufferedJson {
                                        wrapped_error: false,
                                        status: resp_status,
                                        headers: resp_headers,
                                        bytes: raw_bytes,
                                        completed_response,
                                        upstream_tokens,
                                    },
                                    origin,
                                );
                            }
                            CheckedBody::Failure(reason, tokens) => {
                                if let Some(next) =
                                    next.filter(|_| replay || is_safe_unprocessed_failover(reason))
                                {
                                    did_failover = true;
                                    last_failover_from = Some(origin.clone());
                                    last_failover_reason = Some(reason.to_owned());
                                    state.usage_ledger.record_failover_usage(
                                        &legacy_ctx(),
                                        502,
                                        tokens,
                                    );
                                    routes::History::change(&state.history, target, next, reason);
                                    match next_usable.unwrap().0 {
                                        LegacyNext::Target(next_i) => {
                                            index = next_i;
                                        }
                                        LegacyNext::Cross => {
                                            let plan = cross_plan.as_ref().unwrap();
                                            used_cross = true;
                                            active_mode = Some(plan.mode);
                                            active_streaming = plan.streaming;
                                            active_include_usage = plan.include_usage;
                                            req_path = plan.path;
                                            req_body = plan.body.clone();
                                            req_headers = plan.headers.clone();
                                        }
                                    }
                                    local_attempts = 0;
                                    continue;
                                }
                                return record_upstream_body_failure(
                                    &state,
                                    tokens,
                                    &parts.method,
                                    route,
                                    estimate,
                                    attempts,
                                    req_started,
                                    task_id_str,
                                    ticket,
                                    legacy_ctx(),
                                    active_mode,
                                    group_members,
                                    None,
                                    reason,
                                    did_failover,
                                    last_failover_from,
                                    last_failover_reason,
                                    redacted_count,
                                    did_oauth_refresh,
                                    &failover_diag_headers,
                                );
                            }
                        }
                    }
                    state.history.lock().unwrap().current =
                        Some(target.origin().ascii_serialization());
                    // Same-protocol passthrough: a cut reply may be resumed on
                    // this upstream with the same headers and body.
                    if state.config.stream_resume
                        && active_mode.is_none()
                        && parts.method == Method::POST
                        && let Ok(url) = Url::parse(&registry::join_upstream_url(target, req_path))
                    {
                        let mut headers = req_headers.clone();
                        headers.remove(header::CONTENT_LENGTH);
                        resume_targets.push(resume::Target {
                            label: target.origin().ascii_serialization(),
                            url,
                            headers,
                            body: req_body.clone(),
                        });
                    }
                    break (
                        UpstreamOutcome::Streaming(response, decoding),
                        target.origin().ascii_serialization(),
                    );
                }
                Err(err) if err.is_connect() && local_attempts < attempt_limit => continue,
                Err(err) => {
                    let proxy_unreachable = upstream_proxy::is_proxy_connect_error(&err)
                        .then(|| state.upstream_proxy.proxy_for_url(target))
                        .flatten()
                        .map(|u| upstream_proxy::redact_proxy_url(&u));
                    if let Some(ref dead_proxy) = proxy_unreachable
                        && !unreachable_proxies.iter().any(|p| p == dead_proxy)
                    {
                        unreachable_proxies.push(dead_proxy.clone());
                    }
                    let next_candidate = find_next_legacy(
                        used_cross,
                        index,
                        &targets,
                        cross_plan.as_ref(),
                        err.is_connect().then_some(target),
                        &state.upstream_proxy,
                        &unreachable_proxies,
                    );
                    if let Some((next_slot, next_url)) = next_candidate
                        && may_switch_after_send(&err, replay)
                    {
                        did_failover = true;
                        let reason = if proxy_unreachable.is_some() {
                            "upstream_proxy_unreachable"
                        } else if err.is_timeout() {
                            "timeout"
                        } else if err.is_connect() {
                            "connect_failed"
                        } else {
                            "disconnect_before_headers"
                        };
                        let origin = target.origin().ascii_serialization();
                        last_failover_from = Some(origin.clone());
                        last_failover_reason = Some(reason.to_owned());
                        let ctx = ledger::RecordContext {
                            provider: origin,
                            group: None,
                            agent: resolved_agent.clone(),
                            client: client_name.clone(),
                            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                            model: request_model.clone(),
                            request_model: request_model.clone(),
                            account: None,
                            route: public_path(route).to_owned(),
                            input_bytes: estimate,
                            price: None,
                            ttfb_ms: None,
                        };
                        state.usage_ledger.record_failover(&ctx, 502);
                        routes::History::change(&state.history, target, next_url, reason);
                        match next_slot {
                            LegacyNext::Target(next_i) => {
                                index = next_i;
                            }
                            LegacyNext::Cross => {
                                let plan = cross_plan.as_ref().unwrap();
                                used_cross = true;
                                active_mode = Some(plan.mode);
                                active_streaming = plan.streaming;
                                active_include_usage = plan.include_usage;
                                req_path = plan.path;
                                req_body = plan.body.clone();
                                req_headers = plan.headers.clone();
                            }
                        }
                        local_attempts = 0;
                        continue;
                    }
                    if !upstream_contacted && err.is_connect() {
                        state.release_duplicate(duplicate_key);
                        if let Some(t) = ticket {
                            state.tasks.release(t);
                        }
                    }
                    let reason = if proxy_unreachable.is_some() {
                        "upstream_proxy_unreachable"
                    } else if err.is_connect() {
                        "upstream_connect_failed"
                    } else if send_failure(&err) == "disconnect_before_headers" {
                        "upstream_disconnected_before_headers"
                    } else {
                        "upstream_request_failed"
                    };
                    let origin = target.origin().ascii_serialization();
                    let ctx = ledger::RecordContext {
                        provider: origin,
                        group: None,
                        agent: resolved_agent.clone(),
                        client: client_name.clone(),
                        caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
                        model: request_model.clone(),
                        request_model: request_model.clone(),
                        account: None,
                        route: public_path(route).to_owned(),
                        input_bytes: estimate,
                        price: None,
                        ttfb_ms: None,
                    };
                    state.usage_ledger.record_completion(
                        &ctx,
                        StatusCode::BAD_GATEWAY.as_u16(),
                        true,
                        0,
                        None,
                        None,
                    );
                    log(
                        route,
                        StatusCode::BAD_GATEWAY,
                        estimate,
                        attempts,
                        Some(reason),
                    );
                    if let Some(redacted_proxy) = proxy_unreachable {
                        return proxy_unreachable_failure(
                            &redacted_proxy,
                            attempts.into(),
                            u64::from(attempt_limit) * total_targets as u64,
                        );
                    }
                    return send_failure_response(
                        reason,
                        active_mode,
                        group_members,
                        attempts,
                        u64::from(attempt_limit) * total_targets as u64,
                        next_candidate.is_some() && !replay,
                    );
                }
            }
        };
        // A cross-protocol retry may have replaced both the target and its credential.
        // Direct passthrough can carry no Authorization header after caller-key
        // stripping. Protect the protocol's configured key in that case too.
        reflected_key = match req_path.split('?').next().unwrap_or_default() {
            "/v1/messages" => configured_key(&state.config.anthropic_api_key),
            "/v1/chat/completions" | "/v1/responses" | "/v1/embeddings" | RESPONSES_COMPACT => {
                configured_key(&state.config.openai_api_key)
            }
            _ => None,
        }
        .filter(|key| key.len() >= 8)
        .map(str::to_owned)
        .or_else(|| upstream_key(&req_headers));
        let price = pricing::resolve_price(
            &reg_snap.pricing_overrides,
            &final_target,
            request_model.as_deref(),
        );
        let ctx = ledger::RecordContext {
            provider: final_target,
            group: None,
            agent: resolved_agent.clone(),
            client: client_name.clone(),
            caller: authenticated_caller.as_ref().map(|c| c.name.clone()),
            model: request_model.clone(),
            request_model: request_model.clone(),
            account: None,
            route: public_path(route).to_owned(),
            input_bytes: estimate,
            price,
            ttfb_ms: None,
        };
        (
            resp,
            active_mode,
            active_streaming,
            active_include_usage,
            false,
            false,
            ctx,
            None,
            privacy_on,
            redacted_count,
        )
    };

    let restore_privacy = active_privacy && state.privacy.has_entries();
    let original_route = route;
    let route_owned = public_path(route).to_owned();

    // Native Responses can succeed without ever using the local history.
    let pending_responses_turn = pending_responses_turn.and_then(|mut turn| {
        if matches!(
            active_mode,
            Some(bridge::Mode::ResponsesToMessages | bridge::Mode::ResponsesToChat)
        ) {
            history.attach(&mut turn);
        } else if !turn.store_enabled {
            return None;
        }
        if active_privacy {
            turn.redact_with(&state.privacy);
        }
        Some(turn)
    });
    let (status, mut headers, body) = match upstream_outcome {
        UpstreamOutcome::BufferedJson {
            wrapped_error,
            status,
            headers: resp_headers,
            bytes,
            mut completed_response,
            upstream_tokens,
        } => {
            if !wrapped_error
                && status.is_success()
                && (requested_stream || active_streaming)
                && (route == "/v1/responses"
                    || matches!(
                        active_mode,
                        Some(bridge::Mode::MessagesToResponses | bridge::Mode::ResponsesToMessages)
                    ))
            {
                let media_type = response_media_type(&resp_headers);
                if media_type != "text/event-stream" {
                    let recorded = record_upstream_body_failure(
                        &state,
                        usage::Tokens::from_headers(&resp_headers).merged(upstream_tokens),
                        &parts.method,
                        route,
                        estimate,
                        attempts,
                        req_started,
                        task_id_str,
                        ticket,
                        ledger_ctx,
                        active_mode,
                        group_members,
                        None,
                        "invalid_upstream_content_type",
                        did_failover,
                        last_failover_from,
                        last_failover_reason,
                        redacted_count,
                        did_oauth_refresh,
                        &failover_diag_headers,
                    );
                    let mut diagnostic = if let Some(mode) = active_mode {
                        bridge::mismatch(mode, true, group_members)
                    } else {
                        bridge::responses_stream_content_type_error(&media_type)
                    };
                    diagnostic.headers_mut().extend(recorded.headers().clone());
                    diagnostic.extensions_mut().insert(status::TraceRecorded);
                    return diagnostic;
                }
            }
            if active_privacy && let Some(response) = &mut completed_response {
                state.privacy.redact_request_value(response);
            }
            let header_tokens = usage::Tokens::from_headers(&resp_headers);
            let translating = active_mode.is_some();
            let bytes = if restore_privacy {
                state.privacy.restore_json_bytes(&bytes)
            } else {
                bytes
            };
            let mut headers = if translating {
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                h
            } else {
                end_to_end(&resp_headers)
            };
            let mut bytes = bytes;
            if wrapped_error || status.is_client_error() || status.is_server_error() {
                state
                    .cooldowns
                    .cap_retry_headers(&mut headers, share::now_unix_ms());
                if let Some(key) = reflected_key.as_deref() {
                    redact_error_headers(&mut headers, key);
                    bytes = redact_upstream_key(bytes, key);
                }
            }
            headers.remove(header::CONTENT_LENGTH);
            headers.insert(header::CONTENT_LENGTH, bytes.len().into());

            let ttfb_ms = req_started.elapsed().as_secs_f64() * 1000.0;
            ledger_ctx.ttfb_ms = Some((ttfb_ms * 1000.0).round() / 1000.0);
            let mut trace_flags = Vec::new();
            if did_failover {
                trace_flags.push("failover".to_owned());
            }
            if redacted_count > 0 {
                trace_flags.push("redacted".to_owned());
            }
            if did_oauth_refresh {
                trace_flags.push("oauth_refresh".to_owned());
            }
            let trace_seq = state.requests.push_trace(
                status::TraceStart {
                    inflight_id: in_flight_guard.as_ref().map(|g| g.id()),
                    method: parts.method.as_str().to_owned(),
                    path: public_path(route).to_owned(),
                    client: ledger_ctx.client.clone(),
                    agent: ledger_ctx.agent.clone(),
                    request_model: ledger_ctx.request_model.clone(),
                    provider: Some(ledger_ctx.provider.clone()),
                    routed_model: ledger_ctx.model.clone(),
                    account: ledger_ctx.account.clone(),
                    group: ledger_ctx.group.clone(),
                    status: status.as_u16(),
                    ttfb_ms,
                    reason: None,
                    task: task_id_str.clone(),
                    failover_from: last_failover_from.clone(),
                    failover_reason: last_failover_reason.clone(),
                    flags: trace_flags,
                },
                false,
            );
            if let Some(guard) = &in_flight_guard {
                guard.set_provider(&ledger_ctx.provider);
                guard.set_route(
                    ledger_ctx.request_model.as_deref(),
                    ledger_ctx.model.as_deref(),
                    ledger_ctx.group.as_deref(),
                    Some(false),
                );
            }
            let mut report = usage::Report::new(
                route,
                status,
                ticket.map(|ticket| (Arc::clone(&state.tasks), ticket)),
                Some(bytes.len() as u64),
                false,
            )
            .with_started(req_started)
            .with_inflight_guard(in_flight_guard.take())
            .with_trace(Arc::clone(&state.requests), trace_seq)
            .with_usage_ledger(
                Arc::clone(&state.usage_ledger),
                ledger_ctx,
                header_tokens,
            );
            if let Some(turn) = pending_responses_turn {
                report = report.with_session_capture(Arc::clone(&state.sessions), turn);
            }
            if wrapped_error {
                report.mark_wrapped_error();
            }
            // Account for the complete upstream body before awaiting a hook or handing
            // the response to a client that can disconnect at any time.
            report.observe(&usage::Chunk {
                bytes: bytes.clone(),
                tokens: upstream_tokens,
                completed_response,
                parsed: None,
            });
            report.eof();
            drop(report);
            if event_worker.is_some() {
                return plugin::gateway::error("expected middleware SSE");
            }
            let bytes = if let Some(binding) = middleware.filter(|b| b.response_enabled()) {
                match binding.response(&bytes).await {
                    Ok(edited) => {
                        if edited != bytes {
                            headers.remove(header::ETAG);
                            headers.remove(header::CONTENT_ENCODING);
                            headers.remove("digest");
                            headers.remove("content-digest");
                            headers.remove("content-md5");
                            headers.remove("repr-digest");
                            headers.insert(header::CONTENT_LENGTH, edited.len().into());
                        }
                        edited
                    }
                    Err(reason) => return plugin::gateway::error(reason),
                }
            } else {
                bytes
            };
            let body = Body::from(bytes);
            (status, headers, body)
        }
        UpstreamOutcome::Streaming(mut upstream, decoding) => {
            let status = upstream.status();
            if status.is_client_error() || status.is_server_error() {
                state
                    .cooldowns
                    .cap_retry_headers(upstream.headers_mut(), share::now_unix_ms());
            }
            let header_tokens = usage::Tokens::from_headers(upstream.headers());
            let media_type = response_media_type(upstream.headers());
            // ChatGPT's `/backend-api/codex/responses` always streams SSE on HTTP 200 and
            // sometimes omits the `Content-Type` response header.
            let is_sse = media_type == "text/event-stream"
                || (active_is_codex_oauth && status == StatusCode::OK && media_type.is_empty());
            if (is_sse || status.is_client_error() || status.is_server_error())
                && let Some(key) = reflected_key.as_deref()
            {
                redact_error_headers(upstream.headers_mut(), key);
            }
            if status.is_success()
                && (requested_stream || active_streaming)
                && !is_sse
                && (route == "/v1/responses"
                    || matches!(
                        active_mode,
                        Some(bridge::Mode::MessagesToResponses | bridge::Mode::ResponsesToMessages)
                    ))
            {
                let recorded = record_upstream_body_failure(
                    &state,
                    header_tokens.incomplete(),
                    &parts.method,
                    route,
                    estimate,
                    attempts,
                    req_started,
                    task_id_str,
                    ticket,
                    ledger_ctx,
                    active_mode,
                    group_members,
                    None,
                    "invalid_upstream_content_type",
                    did_failover,
                    last_failover_from,
                    last_failover_reason,
                    redacted_count,
                    did_oauth_refresh,
                    &failover_diag_headers,
                );
                let mut diagnostic = if let Some(mode) = active_mode {
                    bridge::mismatch(mode, true, group_members)
                } else {
                    bridge::responses_stream_content_type_error(&media_type)
                };
                diagnostic.headers_mut().extend(recorded.headers().clone());
                diagnostic.extensions_mut().insert(status::TraceRecorded);
                return diagnostic;
            }
            if middleware.is_some() && status.is_success() && !(event_worker.is_some() && is_sse) {
                return record_upstream_body_failure(
                    &state,
                    header_tokens.incomplete(),
                    &parts.method,
                    route,
                    estimate,
                    attempts,
                    req_started,
                    task_id_str,
                    ticket,
                    ledger_ctx,
                    active_mode,
                    group_members,
                    None,
                    "middleware_failed",
                    did_failover,
                    last_failover_from,
                    last_failover_reason,
                    redacted_count,
                    did_oauth_refresh,
                    &failover_diag_headers,
                );
            }
            let codex_sse_to_json = active_codex_collect_sse && status == StatusCode::OK && is_sse;
            if let Some(mode) = active_mode
                && (status != StatusCode::OK || (!codex_sse_to_json && active_streaming != is_sse))
            {
                let code = if status.is_client_error() || status.is_server_error() {
                    status
                } else {
                    StatusCode::BAD_GATEWAY
                };
                log(
                    route,
                    code,
                    estimate,
                    attempts,
                    Some("bridge_upstream_error"),
                );
                let retry_after = upstream.headers().get(header::RETRY_AFTER).cloned();
                // Use the same bounded read for diagnostics and metering. Never
                // read a mismatched success stream to look for error usage.
                let error_body = if status == StatusCode::OK {
                    None
                } else {
                    tokio::time::timeout(
                        Duration::from_secs(2),
                        decoding.read(upstream, 16384, Duration::from_secs(2)),
                    )
                    .await
                    .ok()
                    .and_then(Result::ok)
                };
                let error_body = match (error_body, reflected_key.as_deref()) {
                    (Some(body), Some(key)) => Some(redact_upstream_key(body, key)),
                    (body, _) => body,
                };
                let mut tokens = header_tokens.incomplete();
                if (status.is_client_error() || status.is_server_error())
                    && let Some(body) = error_body.as_deref()
                {
                    tokens = header_tokens;
                    let path = match mode {
                        bridge::Mode::MessagesToChat
                        | bridge::Mode::ResponsesToChat
                        | bridge::Mode::GeminiToChat => "/v1/chat/completions",
                        bridge::Mode::MessagesToResponses => "/v1/responses",
                        bridge::Mode::ChatToMessages
                        | bridge::Mode::ResponsesToMessages
                        | bridge::Mode::GeminiToMessages => "/v1/messages",
                    };
                    if is_json_media_type(&media_type)
                        && let Some(reported) = usage::Tokens::from_failed_json(path, body)
                    {
                        tokens.update(reported);
                    }
                }
                state.usage_ledger.record_reported_completion(
                    &ledger_ctx,
                    code.as_u16(),
                    true,
                    0,
                    tokens,
                    req_started.elapsed().as_secs_f64() * 1000.0,
                );
                let mut err_resp = if status == StatusCode::OK {
                    bridge::mismatch(mode, active_streaming, group_members)
                } else if ledger_ctx.provider == "plugin"
                    && selected_plugin.is_some()
                    && let Some((kind, message)) = error_body
                        .as_deref()
                        .and_then(|body| plugin::host_diagnostic(status, body))
                {
                    bridge::diagnostic(mode, code, kind, &message, group_members)
                } else {
                    if status == StatusCode::TOO_MANY_REQUESTS
                        && matches!(
                            mode,
                            bridge::Mode::MessagesToChat | bridge::Mode::ResponsesToChat
                        )
                        && ledger_ctx.provider == "plugin"
                        && selected_plugin.is_some()
                        && error_body.as_deref().is_some_and(|body| {
                            plugin::is_workbuddy_queue(ledger_ctx.model.as_deref(), body)
                        })
                    {
                        let mut envelope = plugin::workbuddy_queue_error();
                        if mode == bridge::Mode::MessagesToChat {
                            envelope["type"] = json!("error");
                        }
                        return (status, axum::Json(envelope)).into_response();
                    }
                    let summary = error_body
                        .as_deref()
                        .map(bridge::safe_summary)
                        .unwrap_or_default();
                    let advice = match status.as_u16() {
                        401 | 403 => "Check your provider key and model access.",
                        429 => "Check your quota and retry later.",
                        400..=499 => "Check the model and request parameters.",
                        _ => "Check the provider status and retry later.",
                    };
                    let summary = if summary.is_empty() {
                        "No safe error details were available.".to_owned()
                    } else {
                        format!("{summary}.")
                    };
                    let detail = format!("upstream returned {status}. {summary} {advice}");
                    bridge::diagnostic(mode, code, "upstream_status", &detail, group_members)
                };
                if code == StatusCode::TOO_MANY_REQUESTS || ledger_ctx.provider == "plugin" {
                    if let Some(secs) = retry_after_override
                        && let Ok(val) = secs.to_string().parse()
                    {
                        err_resp.headers_mut().insert(header::RETRY_AFTER, val);
                    } else if let Some(ra) = retry_after {
                        err_resp
                            .headers_mut()
                            .insert(header::RETRY_AFTER, ra.clone());
                    }
                }
                return err_resp;
            }
            let no_body = parts.method == Method::HEAD
                || matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED);
            let idle_timeout = Duration::from_secs(state.config.stream_idle_secs);
            if codex_sse_to_json && !no_body {
                let collected = decoding
                    .read(upstream, MAX_JSON_BODY_BYTES, idle_timeout)
                    .await
                    .and_then(|raw| {
                        oauth::extract_completed_response_from_sse(&raw)
                            .ok_or("invalid_responses_sse")
                    });
                let Ok(collected) = collected else {
                    return record_upstream_body_failure(
                        &state,
                        header_tokens.incomplete(),
                        &parts.method,
                        original_route,
                        estimate,
                        attempts,
                        req_started,
                        task_id_str,
                        ticket,
                        ledger_ctx,
                        active_mode,
                        group_members,
                        None,
                        collected.unwrap_err(),
                        did_failover,
                        last_failover_from,
                        last_failover_reason,
                        redacted_count,
                        did_oauth_refresh,
                        &failover_diag_headers,
                    );
                };
                let parsed_collected: Option<Value> = serde_json::from_slice(&collected).ok();
                let upstream_tokens = parsed_collected
                    .as_ref()
                    .map(usage::Tokens::from_json)
                    .unwrap_or_default();
                let bytes: Bytes = if active_mode == Some(bridge::Mode::MessagesToResponses) {
                    let Some(translated) = bridge::messages_from_responses_json_bytes(&collected)
                    else {
                        return record_upstream_body_failure(
                            &state,
                            header_tokens.merged(upstream_tokens),
                            &parts.method,
                            original_route,
                            estimate,
                            attempts,
                            req_started,
                            task_id_str,
                            ticket,
                            ledger_ctx,
                            active_mode,
                            group_members,
                            None,
                            "invalid_bridge_json",
                            did_failover,
                            last_failover_from,
                            last_failover_reason,
                            redacted_count,
                            did_oauth_refresh,
                            &failover_diag_headers,
                        );
                    };
                    translated
                } else {
                    Bytes::from(collected)
                };
                let bytes = if restore_privacy {
                    state.privacy.restore_json_bytes(&bytes)
                } else {
                    bytes
                };
                let mut headers = HeaderMap::new();
                headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
                headers.insert(header::CONTENT_LENGTH, bytes.len().into());
                let ttfb_ms = req_started.elapsed().as_secs_f64() * 1000.0;
                ledger_ctx.ttfb_ms = Some((ttfb_ms * 1000.0).round() / 1000.0);
                let mut trace_flags = Vec::new();
                if did_failover {
                    trace_flags.push("failover".to_owned());
                }
                if redacted_count > 0 {
                    trace_flags.push("redacted".to_owned());
                }
                if did_oauth_refresh {
                    trace_flags.push("oauth_refresh".to_owned());
                }
                let trace_seq = state.requests.push_trace(
                    status::TraceStart {
                        inflight_id: in_flight_guard.as_ref().map(|g| g.id()),
                        method: parts.method.as_str().to_owned(),
                        path: public_path(route).to_owned(),
                        client: ledger_ctx.client.clone(),
                        agent: ledger_ctx.agent.clone(),
                        request_model: ledger_ctx.request_model.clone(),
                        provider: Some(ledger_ctx.provider.clone()),
                        routed_model: ledger_ctx.model.clone(),
                        account: ledger_ctx.account.clone(),
                        group: ledger_ctx.group.clone(),
                        status: status.as_u16(),
                        ttfb_ms,
                        reason: None,
                        task: task_id_str.clone(),
                        failover_from: last_failover_from.clone(),
                        failover_reason: last_failover_reason.clone(),
                        flags: trace_flags,
                    },
                    false,
                );
                if let Some(guard) = &in_flight_guard {
                    guard.set_provider(&ledger_ctx.provider);
                    guard.set_route(
                        ledger_ctx.request_model.as_deref(),
                        ledger_ctx.model.as_deref(),
                        ledger_ctx.group.as_deref(),
                        Some(false),
                    );
                }
                let mut report = usage::Report::new(
                    route,
                    status,
                    ticket.map(|ticket| (Arc::clone(&state.tasks), ticket)),
                    Some(bytes.len() as u64),
                    false,
                )
                .with_started(req_started)
                .with_inflight_guard(in_flight_guard.take())
                .with_trace(Arc::clone(&state.requests), trace_seq)
                .with_usage_ledger(
                    Arc::clone(&state.usage_ledger),
                    ledger_ctx,
                    header_tokens,
                );
                if let Some(turn) = pending_responses_turn {
                    report = report.with_session_capture(Arc::clone(&state.sessions), turn);
                }
                let mut completed_response = parsed_collected
                    .filter(|v| v.get("object").and_then(Value::as_str) == Some("response"));
                if active_privacy && let Some(response) = &mut completed_response {
                    state.privacy.redact_request_value(response);
                }
                let chunk = usage::Chunk {
                    bytes,
                    tokens: upstream_tokens,
                    completed_response,
                    parsed: None,
                };
                report.observe(&chunk);
                report.eof();
                drop(report);
                let body = Body::from(chunk.bytes);
                (status, headers, body)
            } else {
                let translating = active_mode.is_some();
                let mut headers = if translating {
                    let mut h = HeaderMap::new();
                    h.insert(
                        header::CONTENT_TYPE,
                        if is_sse {
                            "text/event-stream"
                        } else {
                            "application/json"
                        }
                        .parse()
                        .unwrap(),
                    );
                    h
                } else {
                    end_to_end(upstream.headers())
                };
                if status == StatusCode::TOO_MANY_REQUESTS
                    && let Some(secs) = retry_after_override
                    && let Ok(val) = secs.to_string().parse()
                {
                    headers.insert(header::RETRY_AFTER, val);
                }
                let inspect_json = !no_body && is_json_media_type(&media_type);
                let redact_key =
                    if !no_body && (status.is_client_error() || status.is_server_error()) {
                        reflected_key.clone()
                    } else {
                        None
                    };
                let expected_bytes = if redact_key.is_some() {
                    headers.remove(header::CONTENT_LENGTH);
                    headers.remove(header::ETAG);
                    None
                } else if no_body {
                    Some(0)
                } else if is_sse || translating || decoding.is_encoded() {
                    None
                } else if status.is_client_error() || status.is_server_error() {
                    // Quota peeking replays a stream without its size hint. Hyper
                    // may stop polling at Content-Length without asking for EOF.
                    upstream.content_length().or_else(|| {
                        headers
                            .get(header::CONTENT_LENGTH)?
                            .to_str()
                            .ok()?
                            .parse()
                            .ok()
                    })
                } else {
                    upstream.content_length()
                };
                let ttfb_ms = req_started.elapsed().as_secs_f64() * 1000.0;
                ledger_ctx.ttfb_ms = Some((ttfb_ms * 1000.0).round() / 1000.0);
                let mut trace_flags = Vec::new();
                if did_failover {
                    trace_flags.push("failover".to_owned());
                }
                if redacted_count > 0 {
                    trace_flags.push("redacted".to_owned());
                }
                if did_oauth_refresh {
                    trace_flags.push("oauth_refresh".to_owned());
                }
                let trace_seq = state.requests.push_trace(
                    status::TraceStart {
                        inflight_id: in_flight_guard.as_ref().map(|g| g.id()),
                        method: parts.method.as_str().to_owned(),
                        path: public_path(route).to_owned(),
                        client: ledger_ctx.client.clone(),
                        agent: ledger_ctx.agent.clone(),
                        request_model: ledger_ctx.request_model.clone(),
                        provider: Some(ledger_ctx.provider.clone()),
                        routed_model: ledger_ctx.model.clone(),
                        account: ledger_ctx.account.clone(),
                        group: ledger_ctx.group.clone(),
                        status: status.as_u16(),
                        ttfb_ms,
                        reason: None,
                        task: task_id_str.clone(),
                        failover_from: last_failover_from.clone(),
                        failover_reason: last_failover_reason.clone(),
                        flags: trace_flags,
                    },
                    false,
                );
                if let Some(guard) = &in_flight_guard {
                    guard.set_provider(&ledger_ctx.provider);
                    guard.set_route(
                        ledger_ctx.request_model.as_deref(),
                        ledger_ctx.model.as_deref(),
                        ledger_ctx.group.as_deref(),
                        Some(is_sse),
                    );
                }
                let mut report = usage::Report::new(
                    route,
                    status,
                    ticket.map(|ticket| (Arc::clone(&state.tasks), ticket)),
                    expected_bytes,
                    inspect_json,
                )
                .with_started(req_started)
                .with_inflight_guard(in_flight_guard.take())
                .with_trace(Arc::clone(&state.requests), trace_seq)
                .with_usage_ledger(
                    Arc::clone(&state.usage_ledger),
                    ledger_ctx,
                    header_tokens,
                );
                if let Some(turn) = pending_responses_turn {
                    report = report.with_session_capture(Arc::clone(&state.sessions), turn);
                }
                let report_error =
                    move |reason| log(&route_owned, status, estimate, attempts, Some(reason));
                // A 422 SSE refusal can end after a single error frame. Replay
                // it verbatim without requiring a successful stream terminator.
                let body = if let Some(key) = redact_key {
                    // Decode before matching so chunk boundaries cannot split an echoed key.
                    response_stream(
                        futures_util::stream::once(async move {
                            let bytes = decoding
                                .read(
                                    upstream,
                                    decompress::MAX_ERROR_DECOMPRESSED_BYTES,
                                    idle_timeout,
                                )
                                .await
                                .map_err(std::io::Error::other)?;
                            Ok::<_, std::io::Error>(usage::Chunk::from(redact_upstream_key(
                                bytes, &key,
                            )))
                        }),
                        report,
                    )
                } else if is_sse && !no_body && status != StatusCode::UNPROCESSABLE_ENTITY {
                    // Invalid SSE terminates the response body after the original status and headers.
                    headers.remove(header::CONTENT_LENGTH);
                    if !headers.contains_key(header::CONTENT_TYPE) {
                        headers.insert(header::CONTENT_TYPE, "text/event-stream".parse().unwrap());
                    }
                    let sse_mode = if (active_mode.is_none()
                        && (original_route == "/v1/responses"
                            || original_route.starts_with("/v1/responses/")))
                        || active_mode == Some(bridge::Mode::MessagesToResponses)
                    {
                        sse::Mode::Responses
                    } else if status.is_success()
                        && ((active_mode.is_none() && original_route == "/v1/messages")
                            || matches!(
                                active_mode,
                                Some(
                                    bridge::Mode::ChatToMessages
                                        | bridge::Mode::ResponsesToMessages
                                        | bridge::Mode::GeminiToMessages
                                )
                            ))
                    {
                        sse::Mode::Messages
                    } else if status.is_success()
                        && ((active_mode.is_none() && original_route == "/v1/chat/completions")
                            || matches!(
                                active_mode,
                                Some(
                                    bridge::Mode::MessagesToChat
                                        | bridge::Mode::ResponsesToChat
                                        | bridge::Mode::GeminiToChat
                                )
                            ))
                    {
                        sse::Mode::ChatCompletions
                    } else {
                        sse::Mode::Default
                    };
                    let max_decoded_bytes = Some(if status.is_success() {
                        decompress::MAX_SSE_DECOMPRESSED_BYTES
                    } else {
                        decompress::MAX_ERROR_DECOMPRESSED_BYTES
                    });
                    let events = sse::validated_with_key(
                        reflected_key,
                        decoding.stream(upstream, idle_timeout, max_decoded_bytes),
                        sse_mode,
                        report_error.clone(),
                    );
                    let events = match slow_key.filter(|_| status.is_success()) {
                        Some(key) => futures_util::future::Either::Left(slow::measure_stream(
                            events,
                            Arc::clone(&state.slow),
                            key,
                        )),
                        None => futures_util::future::Either::Right(events),
                    };
                    let vault = active_privacy.then(|| Arc::clone(&state.privacy));
                    if vault.is_some() {
                        for name in [
                            "etag",
                            "digest",
                            "content-digest",
                            "repr-digest",
                            "content-md5",
                        ] {
                            headers.remove(name);
                        }
                    }
                    macro_rules! finish_sse {
                        ($stream:expr) => {
                            if let Some(v) = vault {
                                response_stream(
                                    privacy::protect_sse_stream(Box::pin($stream), v),
                                    report,
                                )
                            } else {
                                response_stream($stream, report)
                            }
                        };
                    }
                    if let Some(worker) = event_worker.filter(|_| status.is_success()) {
                        for name in [
                            "etag",
                            "digest",
                            "content-digest",
                            "repr-digest",
                            "content-md5",
                        ] {
                            headers.remove(name);
                        }
                        headers.insert("x-should-retry", "false".parse().unwrap());
                        response_stream(
                            worker.stream(Arc::clone(&state), events, report_error),
                            report,
                        )
                    } else {
                        match active_mode {
                            Some(bridge::Mode::MessagesToChat) => {
                                finish_sse!(bridge::stream(events))
                            }
                            Some(bridge::Mode::MessagesToResponses) => {
                                finish_sse!(bridge::messages_from_responses_stream(events))
                            }
                            Some(bridge::Mode::ChatToMessages) => {
                                finish_sse!(bridge::chat_stream(events, active_include_usage))
                            }
                            Some(bridge::Mode::ResponsesToChat) => {
                                finish_sse!(bridge::responses_chat::chat_to_responses_stream(
                                    events,
                                    previous_response_id
                                ))
                            }
                            Some(bridge::Mode::ResponsesToMessages) => {
                                finish_sse!(bridge::responses_stream(events))
                            }
                            Some(bridge::Mode::GeminiToMessages) => {
                                finish_sse!(gemini::from_anthropic_stream(events))
                            }
                            Some(bridge::Mode::GeminiToChat) => {
                                finish_sse!(gemini::from_openai_chat_stream(events))
                            }
                            None => match resume::Proto::from_sse(sse_mode)
                                .filter(|_| status.is_success())
                            {
                                Some(proto) => {
                                    let plan = (!resume_targets.is_empty()).then(|| resume::Plan {
                                        client: state.client.clone(),
                                        targets: std::mem::take(&mut resume_targets),
                                        header_timeout: Duration::from_secs(
                                            state.config.upstream_timeout_secs,
                                        ),
                                        idle_timeout,
                                    });
                                    finish_sse!(resume::stream(events, proto, plan))
                                }
                                None => finish_sse!(events),
                            },
                        }
                    }
                } else {
                    let max_decoded_bytes = Some(if status.is_success() {
                        decompress::MAX_STREAM_DECOMPRESSED_BYTES
                    } else {
                        decompress::MAX_ERROR_DECOMPRESSED_BYTES
                    });
                    response_stream(
                        decoding
                            .stream(upstream, idle_timeout, max_decoded_bytes)
                            .map(move |result| {
                                if let Err(ref err) = result {
                                    report_error(decompress::error_reason(err));
                                }
                                result.map(usage::Chunk::from)
                            }),
                        report,
                    )
                };
                (status, headers, body)
            }
        }
    };
    log(original_route, status, estimate, attempts, None);
    for name in ["x-magpie-task-requests", "x-magpie-task-input-bytes"] {
        headers.remove(name);
    }
    if let Some(ticket) = ticket {
        headers.insert("x-magpie-task-requests", ticket.requests.into());
        headers.insert("x-magpie-task-input-bytes", ticket.input_bytes.into());
    }
    if let Some((provider, model, group)) = routed_meta {
        if let Ok(val) = provider.parse() {
            headers.insert("x-magpie-provider", val);
        }
        if let Ok(val) = model.parse() {
            headers.insert("x-magpie-model", val);
        }
        if let Some(g) = group
            && let Ok(val) = g.parse()
        {
            headers.insert("x-magpie-group", val);
        }
    }
    if did_failover {
        if let Some(ref from) = last_failover_from
            && let Ok(val) = from.parse()
        {
            headers.insert("x-magpie-failover-from", val);
        }
        if let Some(ref reason) = last_failover_reason
            && let Ok(val) = reason.parse()
        {
            headers.insert("x-magpie-failover-reason", val);
        }
    }
    for (name, value) in failover_diag_headers {
        if let Ok(val) = value.parse() {
            headers.insert(name, val);
        }
    }
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
        .headers_mut()
        .insert("x-magpie-estimate-bytes", estimate.into());
    response
        .headers_mut()
        .insert("x-magpie-limit-bytes", limit.into());
    response.extensions_mut().insert(status::TraceRecorded);
    response
}

fn upstream_key(headers: &HeaderMap) -> Option<String> {
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .or_else(|| {
            headers
                .get(header::AUTHORIZATION)?
                .to_str()
                .ok()?
                .strip_prefix("Bearer ")
        })
        .filter(|key| key.len() >= 8)
        .map(str::to_owned)
}

fn redact_error_headers(headers: &mut HeaderMap, key: &str) {
    headers.remove(header::ETAG);
    for value in headers.values_mut() {
        if value
            .as_bytes()
            .windows(key.len())
            .any(|w| w == key.as_bytes())
        {
            let bytes = redact_upstream_key(Bytes::copy_from_slice(value.as_bytes()), key);
            *value = HeaderValue::from_bytes(&bytes)
                .unwrap_or_else(|_| HeaderValue::from_static("[REDACTED_UPSTREAM_KEY]"));
        }
    }
}

fn redact_upstream_key(bytes: Bytes, key: &str) -> Bytes {
    let mut rest = bytes.as_ref();
    let mut out = Vec::new();
    while let Some(offset) = rest.windows(key.len()).position(|w| w == key.as_bytes()) {
        out.extend_from_slice(&rest[..offset]);
        out.extend_from_slice(b"[REDACTED_UPSTREAM_KEY]");
        rest = &rest[offset + key.len()..];
    }
    if out.is_empty() {
        return bytes;
    }
    out.extend_from_slice(rest);
    out.into()
}

fn response_stream<E>(
    stream: impl Stream<Item = Result<usage::Chunk, E>> + Send + 'static,
    mut report: usage::Report,
) -> Body
where
    E: Into<axum::BoxError> + Send + 'static,
{
    Body::from_stream(async_stream::stream! {
        pin_mut!(stream);
        while let Some(result) = stream.next().await {
            match result {
                Ok(chunk) => {
                    report.observe(&chunk);
                    if !chunk.bytes.is_empty() {
                        yield Ok(chunk.bytes);
                    }
                }
                Err(err) => {
                    report.failed();
                    // Flush earlier bytes before the body error closes the connection.
                    tokio::task::yield_now().await;
                    yield Err(err);
                    return;
                }
            }
        }
        report.eof();
    })
}

#[cfg(test)]
mod failed_attempt_tests {
    use super::*;
    use futures_util::{StreamExt, stream};

    fn error(body: reqwest::Body) -> reqwest::Response {
        axum::http::Response::builder()
            .status(429)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap()
            .into()
    }

    #[tokio::test]
    async fn failed_attempt_usage_requires_complete_bounded_json_without_waiting() {
        let json = br#"{"usage":{"input_tokens":4,"total_tokens":30}}"#;
        let first = stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(json))]);
        let pending = reqwest::Body::wrap_stream(first.chain(stream::pending()));
        assert!(failed_attempt_usage(error(pending), "/v1/messages").is_empty());
        let mut padded = json.to_vec();
        padded.resize(routes::MAX_ERROR_PEEK_BYTES + 1, b' ');
        assert!(failed_attempt_usage(error(padded.into()), "/v1/messages").is_empty());
        let tokens = failed_attempt_usage(error(json.to_vec().into()), "/v1/responses");
        assert_eq!(tokens.input(), Some(4));
        assert_eq!(tokens.total(), Some(30));
        assert_eq!(tokens.output(), None);
    }
}

#[cfg(test)]
mod bool_flag_tests {
    use super::*;

    #[test]
    fn parse_bool_flag_accepts_common_boolish_values() {
        for truthy in ["true", "TRUE", "1", "yes", "Yes", "on", " 1 "] {
            assert_eq!(parse_bool_flag(truthy), Ok(true), "{truthy}");
        }
        for falsy in ["false", "FALSE", "0", "no", "No", "off", " 0 "] {
            assert_eq!(parse_bool_flag(falsy), Ok(false), "{falsy}");
        }
        for bad in ["", "maybe", "2", "truthy"] {
            let err = parse_bool_flag(bad).unwrap_err();
            assert!(err.contains("true, false, 1, 0, yes, no"), "{bad}: {err}");
        }
    }

    #[test]
    fn request_limit_accepts_the_ceiling_and_rejects_larger_values() {
        let parse =
            |limit| Cli::try_parse_from(["magpie-rust", "serve", "--max-request-bytes", limit]);
        let Command::Serve(cfg) = parse("67108864").unwrap().command else {
            panic!("expected serve");
        };
        assert_eq!(cfg.max_request_bytes, 64 * 1024 * 1024);
        assert!(parse("67108865").is_err());
        let over = message("request_bytes_exceeded", 67_108_865, cfg.max_request_bytes);
        assert!(over.contains("largest magpie-rust allows"));
        assert!(!over.contains("larger --max-request-bytes"));
    }

    #[test]
    fn serve_bool_cli_flags_work_without_value_argument() {
        let cli = Cli::try_parse_from([
            "magpie-rust",
            "serve",
            "--upstream",
            "http://127.0.0.1:8080",
            "--shared-idempotency",
            "--failover-on-5xx",
            "--persist-sessions",
            "--privacy",
            "--share",
            "--require-key-local",
        ])
        .unwrap();
        let Command::Serve(cfg) = cli.command else {
            panic!("expected serve");
        };
        assert!(cfg.shared_idempotency);
        assert!(cfg.failover_on_5xx);
        assert!(cfg.persist_sessions);
        assert!(cfg.privacy);
        assert!(cfg.share);
        assert!(cfg.require_key_local);
    }

    #[test]
    fn duplicate_tracker_evicts_oldest_at_capacity_and_blocks_duplicates() {
        let mut tracker = DuplicateTracker::default();
        let base = Instant::now();
        let window = Duration::from_secs(2);
        let mut keys = Vec::new();
        for i in 0..(DuplicateTracker::CAPACITY + 500) {
            let mut k = [0u8; 32];
            k[..8].copy_from_slice(&(i as u64).to_be_bytes());
            keys.push(k);
            assert!(
                tracker
                    .check(k, base + Duration::from_micros(i as u64), window, 2)
                    .is_ok(),
                "unique key #{i} must not be rejected at capacity"
            );
        }
        assert_eq!(tracker.entries.len(), DuplicateTracker::CAPACITY);
        assert_eq!(tracker.order.len(), DuplicateTracker::CAPACITY);
        // Earliest 500 keys were evicted; newest key is still tracked and blocked on 3rd hit.
        assert!(!tracker.entries.contains_key(&keys[0]));
        let newest = *keys.last().unwrap();
        assert!(
            tracker
                .check(newest, base + Duration::from_millis(10), window, 2)
                .is_ok()
        );
        let err = tracker
            .check(newest, base + Duration::from_millis(11), window, 2)
            .unwrap_err();
        assert_eq!(err.0, "duplicate_request");
    }

    #[test]
    fn raw_json_inspect_and_model_splice_preserve_semantics() {
        let raw = Bytes::from_static(
            br#"{ "model": "openai/gpt-4o", "stream": true, "messages": [{"role":"user","content":"hello \"world\""}] }"#,
        );
        let idx = inspect_json_object(&raw).ok().unwrap();
        assert_eq!(idx.model.as_deref(), Some("openai/gpt-4o"));
        assert!(matches!(
            inspect_json_object(b"[1,2,3]"),
            Err(RawJsonError::NotObject)
        ));
        assert!(matches!(
            inspect_json_object(b"{\"bad\":"),
            Err(RawJsonError::Invalid(_))
        ));

        let rewritten = rewrite_model_from(&raw, None, Some(&idx), "gpt-4o", true).unwrap();
        let v: Value = serde_json::from_slice(&rewritten).unwrap();
        assert_eq!(v["model"], json!("gpt-4o"));
        assert_eq!(v["stream_options"]["include_usage"], json!(true));
        assert_eq!(v["messages"][0]["content"], json!("hello \"world\""));

        // Zero-copy passthrough when model already matches and no stream_options needed.
        let clean = Bytes::from_static(br#"{"model":"gpt-4o","messages":[]}"#);
        let clean_idx = inspect_json_object(&clean).ok().unwrap();
        let passthrough =
            rewrite_model_from(&clean, None, Some(&clean_idx), "gpt-4o", true).unwrap();
        assert_eq!(passthrough, clean);
        assert_eq!(passthrough.as_ptr(), clean.as_ptr());
    }
}

#[cfg(test)]
mod credential_regression_tests {
    use super::*;
    use crate::registry::{AuthMode, Candidate, Protocol, Provider};

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn wildcard_usage_uses_only_the_outbound_model() {
        let body = br#"{"messages":[{"model":"nested"}],"model":"actual"}"#;
        assert_eq!(ledger_model_for_attempt("*", body), "actual");
        assert_eq!(ledger_model_for_attempt("fixed", body), "fixed");
        for input in [r#"{}"#, r#"{"model":null}"#, r#"{"model":" "}"#, "invalid"] {
            assert_eq!(ledger_model_for_attempt("*", input.as_bytes()), "*");
        }
    }

    fn candidate(protocol: Protocol, auth: AuthMode, base_url: &str) -> Candidate {
        Candidate {
            provider: Provider {
                name: "test-provider".into(),
                protocol,
                base_url: base_url.into(),
                auth,
                magpie_user_agent: false,
                user_agent: None,
                api_key: None,
                api_keys: Vec::new(),
                api_key_env: Some("MAGPIE_TEST_MISSING_KEY".into()),
                oauth: None,
                models: vec!["test-model".into()],
                model_caps: Default::default(),
                priority: 100,
                weight: 1,
                enabled: true,
                quota_limit: None,
                quota_reset: None,
                quota_groups: Vec::new(),
                privacy: registry::ProviderPrivacy::Inherit,
            },
            model: "test-model".into(),
            group: None,
        }
    }

    fn route(protocol: Protocol) -> &'static str {
        match protocol {
            Protocol::Anthropic => "/v1/messages",
            Protocol::Openai => "/v1/chat/completions",
            Protocol::OpenaiResponses => "/v1/responses",
        }
    }

    #[test]
    fn api_key_missing_is_rejected_before_same_protocol_headers_are_copied() {
        let _guard = ENV_LOCK.lock().unwrap();
        unsafe { std::env::remove_var("MAGPIE_TEST_MISSING_KEY") };
        let sessions = sessions::SessionStore::open(Default::default());
        let oauth = oauth::OAuthManager::new(None);
        for protocol in [
            Protocol::Anthropic,
            Protocol::Openai,
            Protocol::OpenaiResponses,
        ] {
            for auth_name in ["x-api-key", "authorization"] {
                let mut headers = HeaderMap::new();
                headers.insert(auth_name, HeaderValue::from_static("client-secret"));
                let cand = candidate(protocol, AuthMode::ApiKey, "https://upstream.invalid");
                let result = prepare_candidates_for_target(
                    route(protocol),
                    route(protocol),
                    &Bytes::from_static(br#"{"model":"test-model","messages":[]}"#),
                    None,
                    None,
                    &headers,
                    None,
                    &cand,
                    &mut sessions.reader(),
                    &oauth,
                );
                let err = match result {
                    Ok(_) => panic!("missing provider credential was accepted"),
                    Err(err) => err,
                };
                let (code, detail) = err.describe();
                assert_eq!(code, "missing_provider_credential");
                assert!(detail.contains("MAGPIE_TEST_MISSING_KEY"));
                assert!(detail.contains("restart the gateway"));
            }
        }
    }

    #[test]
    fn explicit_missing_key_env_is_rejected_for_loopback_routes() {
        let _guard = ENV_LOCK.lock().unwrap();
        unsafe { std::env::remove_var("MAGPIE_TEST_MISSING_KEY") };
        let sessions = sessions::SessionStore::open(Default::default());
        let oauth = oauth::OAuthManager::new(None);
        for protocol in [
            Protocol::Anthropic,
            Protocol::Openai,
            Protocol::OpenaiResponses,
        ] {
            let mut cand = candidate(protocol, AuthMode::ApiKey, "http://127.0.0.1:1");
            cand.provider.api_key_env = Some("MAGPIE_TEST_MISSING_KEY".into());
            let mut headers = HeaderMap::new();
            headers.insert("authorization", HeaderValue::from_static("client-secret"));
            let result = prepare_candidates_for_target(
                route(protocol),
                route(protocol),
                &Bytes::from_static(br#"{"model":"test-model","messages":[]}"#),
                None,
                None,
                &headers,
                None,
                &cand,
                &mut sessions.reader(),
                &oauth,
            );
            let err = match result {
                Ok(_) => panic!("loopback route accepted missing explicit api_key_env"),
                Err(err) => err,
            };
            assert_eq!(err.describe().0, "missing_provider_credential");
        }
    }

    #[test]
    fn loopback_env_key_pool_missing_is_rejected() {
        let _guard = ENV_LOCK.lock().unwrap();
        unsafe { std::env::remove_var("MAGPIE_TEST_MISSING_KEY") };
        let sessions = sessions::SessionStore::open(Default::default());
        let oauth = oauth::OAuthManager::new(None);
        let mut cand = candidate(Protocol::Openai, AuthMode::ApiKey, "http://127.0.0.1:1");
        cand.provider.api_key_env = None;
        cand.provider.api_key = Some("env:MISSING_A".into());
        cand.provider.api_keys = vec!["env:MISSING_A".into(), "$MISSING_B".into()];
        let result = prepare_candidates_for_target(
            "/v1/chat/completions",
            "/v1/chat/completions",
            &Bytes::from_static(br#"{"model":"test-model","messages":[]}"#),
            None,
            None,
            &HeaderMap::new(),
            None,
            &cand,
            &mut sessions.reader(),
            &oauth,
        );
        let err = match result {
            Ok(_) => panic!("loopback env key pool was accepted"),
            Err(err) => err,
        };
        let (code, detail) = err.describe();
        assert_eq!(code, "missing_provider_credential");
        assert!(detail.contains("MISSING_A") && detail.contains("MISSING_B"));
        assert!(!detail.contains("env:MISSING_A"));
    }

    #[test]
    fn blank_api_key_env_has_actionable_diagnostic() {
        let mut cand = candidate(
            Protocol::Openai,
            AuthMode::ApiKey,
            "https://upstream.invalid",
        );
        cand.provider.api_key_env = Some("   ".into());
        let err = missing_credential(&cand);
        let (code, detail) = err.describe();
        assert_eq!(code, "missing_provider_credential");
        assert!(detail.contains("api_key_env") && detail.contains("blank"));
    }

    #[test]
    fn configured_key_overrides_both_client_auth_headers_for_json_and_sse_bodies() {
        let _guard = ENV_LOCK.lock().unwrap();
        unsafe { std::env::set_var("MAGPIE_TEST_MISSING_KEY", "provider-secret") };
        let sessions = sessions::SessionStore::open(Default::default());
        let oauth = oauth::OAuthManager::new(None);
        for protocol in [
            Protocol::Anthropic,
            Protocol::Openai,
            Protocol::OpenaiResponses,
        ] {
            for stream in [false, true] {
                let mut headers = HeaderMap::new();
                headers.insert("x-api-key", HeaderValue::from_static("client-x"));
                headers.insert(
                    header::AUTHORIZATION,
                    HeaderValue::from_static("Bearer client-a"),
                );
                let body = if stream {
                    Bytes::from_static(br#"{"model":"test-model","messages":[],"stream":true}"#)
                } else {
                    Bytes::from_static(br#"{"model":"test-model","messages":[]}"#)
                };
                let cand = candidate(protocol, AuthMode::ApiKey, "https://upstream.invalid");
                let out = prepare_candidates_for_target(
                    route(protocol),
                    route(protocol),
                    &body,
                    None,
                    None,
                    &headers,
                    None,
                    &cand,
                    &mut sessions.reader(),
                    &oauth,
                )
                .unwrap();
                let h = &out[0].headers;
                match protocol {
                    Protocol::Anthropic => {
                        assert_eq!(h.get("x-api-key").unwrap(), "provider-secret");
                        assert!(!h.contains_key(header::AUTHORIZATION));
                    }
                    Protocol::Openai | Protocol::OpenaiResponses => {
                        assert_eq!(
                            h.get(header::AUTHORIZATION).unwrap(),
                            "Bearer provider-secret"
                        );
                        assert!(!h.contains_key("x-api-key"));
                    }
                }
            }
        }
        unsafe { std::env::remove_var("MAGPIE_TEST_MISSING_KEY") };
    }

    #[test]
    fn passthrough_is_the_only_mode_that_forwards_client_auth_and_loopback_strips_it() {
        let _guard = ENV_LOCK.lock().unwrap();
        unsafe { std::env::remove_var("MAGPIE_TEST_MISSING_KEY") };
        let sessions = sessions::SessionStore::open(Default::default());
        let oauth = oauth::OAuthManager::new(None);
        for protocol in [
            Protocol::Anthropic,
            Protocol::Openai,
            Protocol::OpenaiResponses,
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("x-api-key", HeaderValue::from_static("client-x"));
            headers.insert(
                header::AUTHORIZATION,
                HeaderValue::from_static("Bearer client-a"),
            );
            let pass = candidate(protocol, AuthMode::Passthrough, "https://upstream.invalid");
            let out = prepare_candidates_for_target(
                route(protocol),
                route(protocol),
                &Bytes::from_static(br#"{"model":"test-model","messages":[]}"#),
                None,
                None,
                &headers,
                None,
                &pass,
                &mut sessions.reader(),
                &oauth,
            )
            .unwrap();
            assert_eq!(out[0].headers.get("x-api-key"), headers.get("x-api-key"));
            assert_eq!(
                out[0].headers.get(header::AUTHORIZATION),
                headers.get(header::AUTHORIZATION)
            );

            let mut local = candidate(protocol, AuthMode::ApiKey, "http://127.0.0.1:9");
            local.provider.api_key_env = None;
            let out = prepare_candidates_for_target(
                route(protocol),
                route(protocol),
                &Bytes::from_static(br#"{"model":"test-model","messages":[]}"#),
                None,
                None,
                &headers,
                None,
                &local,
                &mut sessions.reader(),
                &oauth,
            )
            .unwrap();
            assert!(!out[0].headers.contains_key("x-api-key"));
            assert!(!out[0].headers.contains_key(header::AUTHORIZATION));
        }
    }
}

#[cfg(test)]
mod protocol_p1_tests {
    use super::*;

    fn betas(headers: &HeaderMap) -> Vec<String> {
        headers
            .get_all("anthropic-beta")
            .iter()
            .map(|v| v.to_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn anthropic_beta_lines_merge_like_one_comma_separated_line() {
        let mut two_lines = HeaderMap::new();
        two_lines.append(
            "anthropic-beta",
            HeaderValue::from_static("context-1m-2025-08-07"),
        );
        two_lines.append(
            "anthropic-beta",
            HeaderValue::from_static(
                "files-api-2025-04-14, fine-grained-tool-streaming-2025-05-14",
            ),
        );
        let mut one_line = HeaderMap::new();
        one_line.insert(
            "anthropic-beta",
            HeaderValue::from_static(
                "context-1m-2025-08-07,files-api-2025-04-14,fine-grained-tool-streaming-2025-05-14",
            ),
        );
        for headers in [&mut two_lines, &mut one_line] {
            merge_anthropic_betas(headers, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        }
        let want = vec![
            "context-1m-2025-08-07,files-api-2025-04-14,fine-grained-tool-streaming-2025-05-14,oauth-2025-04-20"
                .to_owned(),
        ];
        assert_eq!(betas(&two_lines), want);
        assert_eq!(betas(&one_line), want);
        // A retry or a fresh token reapplies it; nothing repeats.
        for _ in 0..3 {
            merge_anthropic_betas(&mut two_lines, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        }
        assert_eq!(betas(&two_lines), want);
    }

    #[test]
    fn anthropic_beta_repeats_blanks_and_case_are_folded_in_order() {
        let mut headers = HeaderMap::new();
        headers.append("anthropic-beta", HeaderValue::from_static(" b ,, a"));
        headers.append(
            "anthropic-beta",
            HeaderValue::from_static("A,OAUTH-2025-04-20, c"),
        );
        headers.append("anthropic-beta", HeaderValue::from_static(""));
        merge_anthropic_betas(&mut headers, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        assert_eq!(betas(&headers), vec!["b,a,OAUTH-2025-04-20,c".to_owned()]);

        let mut empty = HeaderMap::new();
        empty.append("anthropic-beta", HeaderValue::from_static(" , "));
        merge_anthropic_betas(&mut empty, None);
        assert!(!empty.contains_key("anthropic-beta"));
        merge_anthropic_betas(&mut empty, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        assert_eq!(betas(&empty), vec!["oauth-2025-04-20".to_owned()]);
    }

    #[test]
    fn anthropic_beta_opaque_values_are_kept_and_oauth_added_once() {
        let mut headers = HeaderMap::new();
        headers.append(
            "anthropic-beta",
            HeaderValue::from_bytes(b"caf\xe9").unwrap(),
        );
        headers.append(
            "anthropic-beta",
            HeaderValue::from_static("files-api-2025-04-14"),
        );
        merge_anthropic_betas(&mut headers, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        merge_anthropic_betas(&mut headers, Some(oauth::CLAUDE_OAUTH_BETA_HEADER));
        let all: Vec<&[u8]> = headers
            .get_all("anthropic-beta")
            .iter()
            .map(HeaderValue::as_bytes)
            .collect();
        assert_eq!(
            all,
            vec![
                &b"caf\xe9"[..],
                b"files-api-2025-04-14",
                b"oauth-2025-04-20"
            ]
        );
    }

    fn normalized(body: &str) -> Option<Value> {
        normalize_responses_reasoning_effort(body.as_bytes())
            .map(|out| serde_json::from_slice(&out).expect("normalized body is valid JSON"))
    }

    #[test]
    fn responses_top_level_effort_moves_into_reasoning() {
        assert_eq!(
            normalized(r#"{"model":"m","input":"hi","reasoning_effort":"low"}"#).unwrap(),
            json!({"model":"m","input":"hi","reasoning":{"effort":"low"}})
        );
        // First key, with whitespace; other reasoning members are kept.
        assert_eq!(
            normalized(
                r#"{ "reasoning_effort" : "high" , "model":"m","reasoning":{"summary":"auto"}}"#
            )
            .unwrap(),
            json!({"model":"m","reasoning":{"effort":"high","summary":"auto"}})
        );
        assert_eq!(
            normalized(r#"{"model":"m","reasoning":{},"reasoning_effort":"xhigh"}"#).unwrap(),
            json!({"model":"m","reasoning":{"effort":"xhigh"}})
        );
        assert_eq!(
            normalized(r#"{"model":"m","reasoning":null,"reasoning_effort":"medium"}"#).unwrap(),
            json!({"model":"m","reasoning":{"effort":"medium"}})
        );
        assert_eq!(
            normalized(r#"{"model":"m","reasoning":{"effort":null,"summary":"auto"},"reasoning_effort":"max"}"#)
                .unwrap(),
            json!({"model":"m","reasoning":{"effort":"max","summary":"auto"}})
        );
        assert_eq!(
            normalized(r#"{"reasoning_effort":"low"}"#).unwrap(),
            json!({"reasoning":{"effort":"low"}})
        );
    }

    #[test]
    fn responses_nested_effort_wins_and_empty_top_level_is_dropped() {
        assert_eq!(
            normalized(r#"{"model":"m","reasoning":{"effort":"low","summary":"auto"},"reasoning_effort":"high"}"#)
                .unwrap(),
            json!({"model":"m","reasoning":{"effort":"low","summary":"auto"}})
        );
        for empty in [r#""""#, r#"" ""#, "null"] {
            let body = format!(r#"{{"model":"m","reasoning_effort":{empty},"input":"x"}}"#);
            assert_eq!(normalized(&body).unwrap(), json!({"model":"m","input":"x"}));
        }
    }

    #[test]
    fn responses_bodies_without_top_level_effort_keep_their_bytes() {
        for body in [
            r#"{"model":"m","input":"hi","reasoning":{"effort":"high"}}"#,
            // The name inside a value or a nested object is not the field.
            r#"{"model":"m","input":"say reasoning_effort","metadata":{"reasoning_effort":"x"}}"#,
            // Unicode escapes in values without a top-level field still keep bytes untouched.
            r#"{"model":"m","input":"\u4e2d\u6587","reasoning":{"effort":"high"}}"#,
            // Shapes that are not ours to judge go as they came.
            r#"{"model":"m","reasoning_effort":3}"#,
            r#"{"model":"m","reasoning_effort":"low","reasoning":"odd"}"#,
            r#"{"model":"m","reasoning_effort":"low","reasoning_effort":"high"}"#,
            r#"{"model":"m","reasoning_effort":"low","reasoning\u005feffort":"high"}"#,
            r#"not json reasoning_effort"#,
        ] {
            assert!(normalized(body).is_none(), "{body}");
        }
    }

    #[test]
    fn responses_escaped_top_level_effort_normalizes_regardless_of_input() {
        for input in ["hi", "reasoning_effort", r#"\u4e2d\u6587"#] {
            let body =
                format!(r#"{{"model":"m","reasoning\u005feffort":"high","input":"{input}"}}"#);
            let want_input: Value = serde_json::from_str(&format!(r#""{input}""#)).unwrap();
            assert_eq!(
                normalized(&body).unwrap(),
                json!({"model":"m","input":want_input,"reasoning":{"effort":"high"}}),
                "{body}"
            );
        }
        assert_eq!(
            normalized(
                r#"{"model":"m","reason\u0069ng":{"summary":"auto"},"reasoning\u005feffort":"hi\u0067h","input":"hi"}"#
            )
            .unwrap(),
            json!({"model":"m","reasoning":{"effort":"high","summary":"auto"},"input":"hi"})
        );
        assert_eq!(
            normalized(r#"{"model":"m","reasoning\u005feffort":null,"input":"hi"}"#).unwrap(),
            json!({"model":"m","input":"hi"})
        );
    }
}
