pub(crate) mod agent;
pub(super) mod bun;
mod bun_setup;
pub(super) mod direct;
mod events;
pub(crate) mod gateway;
pub(super) mod install;
pub(super) mod mail_watch;
mod mcp;
mod middleware;
mod oauth;
mod options;
mod page;
mod page_usage;
mod provider;
mod queue;
mod session;
mod skill_events;
mod skills;
mod snapshots;
mod source;
mod supervisor;
mod unpack;
mod upgrade;
mod worker;

use crate::paths;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Args)]
pub(super) struct Named {
    #[arg(long)]
    pub(super) name: String,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Render a reviewed Skill Usage dashboard from one JSONL session on stdin.
    SkillUsage {
        #[arg(long,value_parser=["codex","claude"])]
        agent: String,
        #[arg(long)]
        output: PathBuf,
        #[arg(long,default_value="en",value_parser=["zh","en"])]
        lang: String,
    },
    /// Preview Mail Watch alerts from stdin, or explicitly read recent local gateway errors. Never sends mail.
    MailWatch {
        /// Read the local ledger instead of stdin, for up to one day.
        #[arg(long,value_parser=clap::value_parser!(u32).range(1..=1440))]
        recent_minutes: Option<u32>,
    },
    /// Export a reviewed plugin page as a local, sandboxed HTML snapshot.
    Page {
        /// Reviewed digest from plugin add.
        #[arg(long)]
        sha256: String,
        /// New private HTML file. Existing files are never replaced.
        #[arg(long)]
        output: PathBuf,
        /// Include aggregated model usage only when declared by the page.
        #[arg(long)]
        allow_usage_summary: bool,
        /// Share daily totals per agent/provider/model. Agent Office gets only today’s recognized agent totals.
        #[arg(long, conflicts_with = "allow_usage_summary")]
        allow_usage_day: bool,
        /// Fixed UTC offset in minutes for daily boundaries, e.g. 480 for UTC+8.
        #[arg(long,requires="allow_usage_day",allow_negative_numbers=true,value_parser=clap::value_parser!(i32).range(-720..=840))]
        day_offset_minutes: Option<i32>,
        /// Display language (browser default, or English for script-free Agent Office).
        #[arg(long, value_parser = ["en", "zh"])]
        lang: Option<String>,
    },
    /// Inspect the locally available Bun runtime without downloading or changing it.
    Bun,
    /// Download and verify a private Bun 1.5.0 runtime for this OS user.
    SetupBun,
    /// Verify and unpack a local npm tarball for review without running code.
    Unpack {
        archive: PathBuf,
        /// Expected sha512-... integrity from a trusted source.
        #[arg(long)]
        integrity: String,
        /// New directory under an existing, trusted parent.
        #[arg(long)]
        dir: PathBuf,
    },
    /// Show the local entry point, version and digest without running code.
    Inspect {
        path: PathBuf,
        /// Select the package's magpie.middleware entry, even when it has a main export.
        #[arg(long)]
        middleware_entry: bool,
    },
    /// List local registrations and their current trust status.
    List,
    /// Trust reviewed code with your OS privileges. Registers it disabled.
    Trust {
        #[command(flatten)]
        plugin: Named,
        /// Omit for an installed package addressed by the reviewed digest.
        path: Option<PathBuf>,
        /// Exact SHA-256 from inspect. Re-trusting replaces the previous approval.
        #[arg(long)]
        sha256: String,
        /// Select the package's magpie.middleware entry, even when it has a main export.
        #[arg(long)]
        middleware_entry: bool,
    },
    /// Configure MCP tools, provider options or runtime grants for this approved version.
    Configure {
        #[command(flatten)]
        plugin: Named,
        /// JSON object in a local file (64 KiB maximum). Replaces all MCP tool settings.
        #[arg(long, required_unless_present_any = ["clear", "provider_option", "unset_provider_option", "env_allow", "unset_env_allow", "inherit_path", "idle_timeout_secs"], conflicts_with = "clear")]
        file: Option<PathBuf>,
        /// Set PROVIDER.KEY=VALUE (JSON or plain string). Repeat to set more options.
        #[arg(long, value_name = "PROVIDER.KEY=VALUE")]
        provider_option: Vec<String>,
        /// Remove a provider option. Applied after all assignments.
        #[arg(long, value_name = "PROVIDER.KEY")]
        unset_provider_option: Vec<String>,
        /// Expose this host variable (including any secret) to trusted provider code. Repeatable.
        #[arg(long, value_name = "KEY")]
        env_allow: Vec<String>,
        /// Revoke a host variable after additions. Repeatable.
        #[arg(long, value_name = "KEY")]
        unset_env_allow: Vec<String>,
        /// Inherit host PATH. Risk: plugins can resolve and execute host programs.
        #[arg(long)]
        inherit_path: Option<bool>,
        /// Reclaim an idle plugin worker after 1 to 86400 seconds.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=86400))]
        idle_timeout_secs: Option<u64>,
        /// Clear MCP tool settings only.
        #[arg(long)]
        clear: bool,
    },
    /// Preview a separate local version. Use --accept DIGEST to switch, disabled.
    Update {
        #[command(flatten)]
        plugin: Named,
        path: PathBuf,
        #[arg(long)]
        accept: Option<String>,
    },
    /// Preview or restore the previous reviewed version, disabled.
    Rollback {
        #[command(flatten)]
        plugin: Named,
        #[arg(long)]
        accept: Option<String>,
    },
    /// Enable a trusted, unchanged plugin.
    Enable(Named),
    /// Revoke permission to launch further calls.
    Disable(Named),
    /// Forget the registration and trust decision. Keep the source files.
    Uninstall(Named),
    /// Run community cases.json against an enabled, reviewed middleware entry.
    CheckMiddleware {
        #[command(flatten)]
        plugin: Named,
        #[arg(long)]
        cases: PathBuf,
        /// Timeout for the whole suite, in seconds.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: u64,
    },
    /// Manage explicit read-only skills:read authorization for a local plugin.
    #[command(subcommand)]
    Skills(skills::Command),
    /// Show sign-in method indices, types, labels and prompts without starting login.
    AuthMethods(Named),
    /// List configured accounts without revealing credentials.
    Accounts(Named),
    /// Sign in with OAuth, an API key or an imported session.
    Login(oauth::Login),
    /// Show only local sign-in presence and expiry.
    Status(oauth::Account),
    /// Remove a local plugin sign-in.
    Logout(oauth::Account),
    /// Serve a trusted provider plugin on loopback Chat and Responses endpoints.
    Serve(provider::Options),
    /// Serve one trusted plugin as MCP over stdio.
    Mcp {
        #[command(flatten)]
        plugin: Named,
        /// Timeout for each Bun invocation, in seconds.
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: u64,
        /// Opt in to reusing a trusted stateless tool worker within this session.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=1000))]
        reuse_idle_ms: Option<u64>,
    },
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Approval {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    middleware_entry: bool,
    /// Selected from magpie.gateway: only check-middleware strategy cases may run it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    strategies_only: bool,
    path: PathBuf,
    entry: PathBuf,
    package: Option<String>,
    version: Option<String>,
    sha256: String,
}

/// Only trusted provider code receives these variables, including any secrets
/// they contain. This is environment hygiene, not an OS sandbox. PATH needs
/// separate consent because it also controls executable resolution.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Runtime {
    #[serde(skip_serializing_if = "Option::is_none")]
    idle_timeout_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_rss_mb: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    env_allow: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    inherit_path: bool,
}

const BAD_ENV: &str = "invalid or reserved plugin runtime.env_allow variable";

impl Runtime {
    // Check even absent variables. A later restart must not silently enable a
    // runtime preload, change the trust store or expose host control settings.
    fn validate(&self) -> Result<()> {
        for key in &self.env_allow {
            let name = key.to_ascii_uppercase();
            let reserved = [
                "LD_",
                "DYLD_",
                "BUN_",
                "NODE_",
                "SSL_",
                "DENO_",
                "PYTHON",
                "RUST",
                "CARGO",
                "MAGPIE_RUST_",
                "MAGPIE_PLUGIN_",
            ];
            if !matches!(name.as_bytes().first(), Some(b'A'..=b'Z' | b'_'))
                || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || reserved.iter().any(|prefix| name.starts_with(prefix))
                || matches!(
                    name.as_str(),
                    "CURL_CA_BUNDLE"
                        | "HTTPS_PROXY"
                        | "HTTP_PROXY"
                        | "ALL_PROXY"
                        | "NO_PROXY"
                        | "MAGPIE_KEY"
                        | "MAGPIE_GATEWAY_KEY"
                        | "PATH"
                        | "HOME"
                        | "USERPROFILE"
                        | "XDG_CONFIG_HOME"
                        | "XDG_DATA_HOME"
                        | "XDG_CACHE_HOME"
                        | "TMPDIR"
                        | "TEMP"
                        | "TMP"
                        | "SYSTEMROOT"
                        | "COMSPEC"
                        | "PATHEXT"
                )
            {
                return Err(BAD_ENV);
            }
        }
        Ok(())
    }

    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Registration {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    provider_options: options::Providers,
    #[serde(default, skip_serializing_if = "Runtime::is_default")]
    runtime: Runtime,
    approval: Approval,
    enabled: bool,
    #[serde(default)]
    generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Approval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_options: Option<serde_json::Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skills: Option<skills::Grant>,
}

impl Registration {
    fn configured(&self) -> bool {
        self.tool_options.is_some()
            || !self.provider_options.is_empty()
            || !self.runtime.is_default()
    }
}

fn generation() -> Result<Option<u64>> {
    getrandom::u64().map(Some).map_err(|_| BAD_STATE)
}

type Registry = BTreeMap<String, Registration>;
const BAD_STATE: &str = "cannot safely access plugin-host.json";

fn private_dir(dir: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(err) = builder.create(dir)
        && err.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(BAD_STATE);
    }
    if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(BAD_STATE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|_| BAD_STATE)?;
    }
    Ok(())
}

fn state_path() -> Result<PathBuf> {
    let config = paths::config_path().ok_or(BAD_STATE)?;
    let dir = config.parent().ok_or(BAD_STATE)?;
    if dir.file_name() != Some("magpie-rust".as_ref()) || dir.join("plugins.json").exists() {
        return Err(BAD_STATE);
    }
    if dir.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
        return Err(BAD_STATE);
    }
    Ok(dir.join("plugin-host.json"))
}

fn load(path: &Path) -> Result<Registry> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Registry::new()),
        Ok(meta) if meta.is_file() && meta.len() <= super::LIMIT as u64 => (),
        _ => return Err(BAD_STATE),
    }
    let bytes = fs::read(path).map_err(|_| BAD_STATE)?;
    let entries: Registry = serde_json::from_slice(&bytes).map_err(|_| BAD_STATE)?;
    for entry in entries.values() {
        entry.runtime.validate()?;
    }
    Ok(entries)
}

// Repair legacy lock modes through the verified descriptor only. Never
// chmod a symlink, hard link, or a file belonging to another user.
fn private_lock(path: &Path) -> std::io::Result<fs::File> {
    let invalid = || std::io::Error::other("unsafe plugin lock");
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(invalid());
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(invalid());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let named = path.symlink_metadata()?;
        // SAFETY: geteuid only reads the process's effective user ID.
        if !named.is_file()
            || meta.nlink() != 1
            || meta.uid() != unsafe { libc::geteuid() }
            || (named.dev(), named.ino()) != (meta.dev(), meta.ino())
        {
            return Err(invalid());
        }
        if meta.mode() & 0o7777 != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(file)
}

fn edit(path: &Path, command: Command) -> Result<Value> {
    edit_registry(path, command, false)
}

fn edit_registry(path: &Path, command: Command, enable_on_trust: bool) -> Result<Value> {
    if let Command::Update { accept: None, .. } | Command::Rollback { accept: None, .. } = &command
    {
        return upgrade::plan(&mut load(path)?, command);
    }
    fs::create_dir_all(path.parent().ok_or(BAD_STATE)?).map_err(|_| BAD_STATE)?;
    let lock = path.with_extension("lock");
    let file = private_lock(&lock).map_err(|_| BAD_STATE)?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| BAD_STATE)?;
    let before = load(path)?;
    let mut entries = before.clone();
    let response = match command {
        command @ (Command::Update { .. } | Command::Rollback { .. }) => {
            upgrade::plan(&mut entries, command)?
        }
        Command::Trust {
            plugin,
            path: source_path,
            sha256,
            middleware_entry,
        } => {
            if !valid_name(&plugin.name) {
                return Err("expected 1–24 letters, digits, underscores or hyphens for --name");
            }
            if enable_on_trust && entries.contains_key(&plugin.name) {
                return Err(
                    "plugin name already registered; use plugin host update to switch versions",
                );
            }
            let source_path = match source_path {
                Some(path) => path,
                None => {
                    if middleware_entry
                        || sha256.len() != 64
                        || !sha256.bytes().all(|c| c.is_ascii_hexdigit())
                    {
                        return Err(
                            "provide an explicit path for a separate middleware entry or a valid installed digest",
                        );
                    }
                    if entries.contains_key(&plugin.name) {
                        return Err(
                            "plugin name already registered; use plugin host update to switch versions",
                        );
                    }
                    let dir = path.with_file_name("plugin-packages");
                    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                        return Err("no installed package directory");
                    }
                    dir.join(&sha256)
                }
            };
            let approval = source::select(&source_path, None, middleware_entry)?;
            if approval.sha256 != sha256 {
                return Err("digest differs from --sha256, inspect and review the plugin again");
            }
            entries.insert(
                plugin.name.clone(),
                Registration {
                    provider_options: BTreeMap::new(),
                    runtime: Runtime::default(),
                    approval,
                    enabled: enable_on_trust,
                    generation: generation()?,
                    previous: None,
                    tool_options: None,
                    skills: None,
                },
            );
            json!({"name":plugin.name,"action":if enable_on_trust {"trusted_enabled"} else {"trusted_disabled"}})
        }
        Command::Configure {
            plugin,
            file,
            clear,
            provider_option,
            unset_provider_option,
            env_allow,
            unset_env_allow,
            inherit_path,
            idle_timeout_secs,
        } => {
            let row = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            let options = file.as_deref().map(options::read).transpose()?;
            if options.is_some()
                || !provider_option.is_empty()
                || !env_allow.is_empty()
                || inherit_path == Some(true)
            {
                row.approval.check(None)?;
            }
            let previous_runtime = row.runtime.clone();
            if idle_timeout_secs.is_some() {
                row.runtime.idle_timeout_secs = idle_timeout_secs;
            }
            for key in env_allow {
                if !row.runtime.env_allow.contains(&key) {
                    row.runtime.env_allow.push(key);
                }
            }
            row.runtime.validate()?;
            row.runtime
                .env_allow
                .retain(|key| !unset_env_allow.contains(key));
            if let Some(inherit) = inherit_path {
                row.runtime.inherit_path = inherit;
            }
            options::update(
                &mut row.provider_options,
                provider_option,
                unset_provider_option,
            )?;
            let tools_changed = (clear || options.is_some()) && row.tool_options != options;
            if tools_changed {
                row.tool_options = options;
            }
            let changed = tools_changed || previous_runtime != row.runtime;
            if changed {
                row.generation = generation()?;
            }
            json!({"action":"configured","name":plugin.name,"configured":row.configured(),"restart_required":changed && row.enabled})
        }
        Command::Skills(cmd) => skills::edit(path, &mut entries, cmd)?,
        Command::Enable(plugin) => {
            let entry = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            entry.approval.check(None)?;
            entry.enabled = true;
            json!({"name":plugin.name,"action":"enabled"})
        }
        Command::Disable(plugin) => {
            let entry = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            entry.enabled = false;
            entry.generation = generation()?;
            json!({"name":plugin.name,"action":"disabled"})
        }
        Command::Uninstall(plugin) => {
            entries.remove(&plugin.name).ok_or("unknown local plugin")?;
            json!({"name":plugin.name,"action":"uninstalled"})
        }
        _ => unreachable!(),
    };
    let data = serde_json::to_vec_pretty(&entries).map_err(|_| BAD_STATE)?;
    if data.len() > super::LIMIT {
        skills::prune_unreferenced(path, &entries, &before);
        return Err(BAD_STATE);
    }
    if paths::write_atomic(path, &data, false, Some(0o600)).is_err() {
        skills::prune_unreferenced(path, &entries, &before);
        return Err(BAD_STATE);
    }
    skills::prune_unreferenced(path, &before, &entries);
    Ok(response)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 24
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// Validate the approval without loading or executing the plugin.
pub(crate) fn check_mcp_plugin(name: &str) -> Result<()> {
    registration(name)?.approval.check(None)
}

/// Strictly redacted read-only summary of registered local plugins for `/api/status`.
/// Never reads plugin directories, executes code, or exposes host paths or digests.
pub(crate) fn status_summary() -> Vec<Value> {
    let Ok(path) = state_path() else {
        return Vec::new();
    };
    let Ok(reg) = load(&path) else {
        return Vec::new();
    };
    reg.into_iter()
        .map(|(name, row)| {
            json!({
                "name": name,
                "status": if row.enabled { "enabled" } else { "disabled" },
                "package": row.approval.package,
                "version": row.approval.version,
            })
        })
        .collect()
}

const UNKNOWN_PLUGIN: &str = "unknown local plugin, inspect and trust it first";
const DISABLED_PLUGIN: &str = "local plugin disabled, use plugin host enable";

/// Recheck local prerequisites after a host failure. Never forward child output.
pub(super) async fn mcp_start_issue(name: &str) -> Option<(&'static str, String)> {
    match registration(name) {
        Err(UNKNOWN_PLUGIN) => Some((
            "plugin_unregistered",
            "Review the plugin, then use plugin host inspect, trust and enable.".to_owned(),
        )),
        Err(DISABLED_PLUGIN) => Some((
            "plugin_disabled",
            "Review the approval, then use plugin host enable --name NAME.".to_owned(),
        )),
        Err(STRATEGIES_ONLY) => Some((
            "plugin_strategies_only",
            "This approval only runs strategy cases with plugin host check-middleware.".to_owned(),
        )),
        Ok(entry) if entry.approval.check(None).is_err() => Some((
            "plugin_changed",
            "Check the source with plugin host inspect, review the new digest, then trust and enable it.".to_owned(),
        )),
        Ok(_) => bun::bun_issue()
            .await
            .map(|hint| ("bun_unavailable", hint)),
        _ => None,
    }
}

const STRATEGIES_ONLY: &str = "this approval selects magpie.gateway strategies, which only plugin host check-middleware can run";

// MCP, provider and gateway hooks never run a strategy-only approval.
fn registration(name: &str) -> Result<Registration> {
    let entry = any_registration(name)?;
    if entry.approval.strategies_only {
        return Err(STRATEGIES_ONLY);
    }
    Ok(entry)
}

fn any_registration(name: &str) -> Result<Registration> {
    if !valid_name(name) {
        return Err("invalid local plugin name");
    }
    let entry = load(&state_path()?)?.remove(name).ok_or(UNKNOWN_PLUGIN)?;
    if !entry.enabled {
        return Err(DISABLED_PLUGIN);
    }
    Ok(entry)
}

impl Approval {
    fn check(&self, copy: Option<&Path>) -> Result<()> {
        if source::select(&self.path, copy, self.middleware_entry)? != *self {
            return Err("plugin changed, inspect and trust the new digest before enabling");
        }
        Ok(())
    }
}

pub(super) async fn run(command: Command) -> Result<Value> {
    match command {
        Command::SkillUsage {
            agent,
            output,
            lang,
        } => page::usage::export(&agent, &output, &lang),
        Command::MailWatch { recent_minutes } => mail_watch::run(recent_minutes),
        Command::Page {
            sha256,
            output,
            allow_usage_summary,
            allow_usage_day,
            day_offset_minutes,
            lang,
        } => page::export(
            &sha256,
            &output,
            allow_usage_summary,
            allow_usage_day.then_some(day_offset_minutes.unwrap_or(0)),
            lang.as_deref(),
        ),
        Command::Bun => Ok(bun::report().await),
        Command::SetupBun => bun_setup::run().await,
        Command::Unpack {
            archive,
            integrity,
            dir,
        } => unpack::run(&archive, &integrity, &dir),
        Command::Inspect {
            path,
            middleware_entry,
        } => source::inspect_report(&path, middleware_entry),
        Command::List => {
            let mut rows = Vec::new();
            for (name, row) in load(&state_path()?)? {
                let status =
                    match source::select(&row.approval.path, None, row.approval.middleware_entry) {
                        Err(_) => "unavailable",
                        Ok(current) if current != row.approval => "changed",
                        Ok(_) if row.enabled => "enabled",
                        Ok(_) => "disabled",
                    };
                let skills = row.skills.as_ref().map(|grant| {
                    json!({"permission": grant.permission, "sha256": grant.sha256, "count": grant.count})
                });
                rows.push(json!({"name":name,"status":status,"approval":row.approval,"previous":row.previous,"skills":skills,"configured":row.configured()}));
            }
            Ok(json!({"plugins":rows}))
        }
        Command::Skills(skills::Command::Show(plugin)) => {
            let path = state_path()?;
            skills::show(&path, &load(&path)?, &plugin)
        }
        Command::CheckMiddleware {
            plugin,
            cases,
            timeout,
        } => middleware::check(&plugin.name, &cases, timeout).await,
        Command::Mcp {
            plugin,
            timeout,
            reuse_idle_ms,
        } => {
            mcp::serve(&plugin.name, timeout, reuse_idle_ms).await?;
            Ok(Value::Null)
        }
        Command::Accounts(plugin) => oauth::accounts(plugin).await,
        Command::Login(options) => oauth::login(options).await,
        Command::Status(account) => oauth::status(account, false),
        Command::Logout(account) => oauth::status(account, true),
        Command::AuthMethods(plugin) => provider::auth_methods(plugin).await,
        Command::Serve(options) => provider::serve(options).await,
        command => edit(&state_path()?, command),
    }
}
