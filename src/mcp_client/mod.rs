//! Conflict-safe, reversible MCP client registration (`magpie-rust mcp-client`).
//!
//! Manages only the dedicated `"magpie-rust"` MCP server entry in:
//! OpenWork workspaces, OpenCode, Claude Code, Codex, Gemini CLI, and Cursor.
//!
//! Key guarantees:
//! - Never writes to real global user config by default (requires `--project`, `--home`, or explicit `--global`).
//! - Preserves JSON(C) and TOML comments, unknown fields, user MCPs, BOM, and CRLF.
//! - Disconnect removes only our managed entry without losing subsequent user edits.
//! - Protects existing `src/clients.rs` HTTP proxy markers (`.magpie-rust.json`) from corruption.
//! - Blocks writing broken configs if `magpie-rust mcp serve` is not yet available (before MCP core merges),
//!   unless targeting a verified `--binary` or explicitly staging with `--allow-pending-core`.
//! - Never auto-approves tools in any client.

pub(crate) mod deskdive;
pub(crate) mod formats;
pub(crate) mod jsonc;

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use clap::{Args, CommandFactory, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use self::formats::{
    ClientKind, EditOutcome, EntryState, PathResolution, Scope, ServerSpec, inspect_entry,
    keep_empty_container_for, plan_connect, plan_disconnect, resolve_target_path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum ClientArg {
    Openwork,
    Opencode,
    #[value(alias = "claude-code")]
    Claude,
    Codex,
    Gemini,
    Cursor,
    All,
}

impl ClientArg {
    fn expand(self) -> Vec<ClientKind> {
        match self {
            ClientArg::Openwork => vec![ClientKind::Openwork],
            ClientArg::Opencode => vec![ClientKind::Opencode],
            ClientArg::Claude => vec![ClientKind::Claude],
            ClientArg::Codex => vec![ClientKind::Codex],
            ClientArg::Gemini => vec![ClientKind::Gemini],
            ClientArg::Cursor => vec![ClientKind::Cursor],
            ClientArg::All => ClientKind::ALL.to_vec(),
        }
    }

    fn is_single_openwork(self) -> bool {
        self == ClientArg::Openwork
    }
}

#[derive(Args, Debug)]
pub struct McpClientArgs {
    #[command(subcommand)]
    pub command: McpClientCmd,
}

#[derive(Args, Debug, Clone)]
pub struct ScopeFlags {
    /// Target project/workspace directory (required for OpenWork workspace config).
    #[arg(long)]
    pub project: Option<PathBuf>,
    /// Explicitly opt in to reading/writing real user-global configs under $HOME.
    /// Mutually exclusive with --project and --home.
    #[arg(long)]
    pub global: bool,
    /// Override the executable path registered in client MCP configs (e.g. a stdio test fixture).
    #[arg(long)]
    pub binary: Option<PathBuf>,
    /// Print machine-readable JSON instead of human text.
    #[arg(long)]
    pub json: bool,
}

#[derive(Subcommand, Debug)]
pub enum McpClientCmd {
    /// Preview the exact MCP config change without writing any file.
    Preview {
        #[arg(value_enum)]
        client: ClientArg,
        #[command(flatten)]
        scope: ScopeFlags,
    },
    /// Register `magpie-rust ... mcp serve --client NAME` in a client's MCP config.
    Connect {
        #[arg(value_enum)]
        client: ClientArg,
        #[command(flatten)]
        scope: ScopeFlags,
        /// Allow writing config even when this build does not yet include `mcp serve`
        /// (useful only for staging/integration testing before the MCP core branch merges).
        #[arg(long)]
        allow_pending_core: bool,
    },
    /// Show MCP registration status, target paths, and conflict/proxy diagnostics.
    Status {
        #[arg(value_enum, default_value_t = ClientArg::All)]
        client: ClientArg,
        #[command(flatten)]
        scope: ScopeFlags,
    },
    /// Remove only the managed `magpie-rust` MCP entry without losing subsequent user edits.
    Disconnect {
        #[arg(value_enum)]
        client: ClientArg,
        #[command(flatten)]
        scope: ScopeFlags,
    },
    /// Print optional read-only DeskDive v0.5.2 / OpenWork v0.18.83 MCP connection snippets.
    #[command(name = "deskdive-guide")]
    DeskDiveGuide {
        #[arg(value_enum, default_value_t = ClientArg::All)]
        client: ClientArg,
        /// Print machine-readable JSON instead of human text.
        #[arg(long)]
        json: bool,
    },
}

pub fn run(args: McpClientArgs, cli_home: Option<PathBuf>) -> Result<(), String> {
    match args.command {
        McpClientCmd::Preview { client, scope } => run_preview(client, scope, cli_home),
        McpClientCmd::Connect {
            client,
            scope,
            allow_pending_core,
        } => run_connect(client, scope, cli_home, allow_pending_core),
        McpClientCmd::Status { client, scope } => run_status(client, scope, cli_home),
        McpClientCmd::Disconnect { client, scope } => run_disconnect(client, scope, cli_home),
        McpClientCmd::DeskDiveGuide { client, json } => {
            let guide = deskdive::build_guide(&client.expand());
            if json {
                println!("{}", deskdive::to_json_value(&guide));
            } else {
                print!("{}", deskdive::format_human(&guide));
            }
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Serialize)]
struct CoreReadiness {
    ready: bool,
    source: String,
    detail: String,
}

fn detect_mcp_core_ready(explicit_binary: Option<&Path>) -> CoreReadiness {
    if let Some(bin) = explicit_binary {
        if !bin.exists() {
            return CoreReadiness {
                ready: false,
                source: "explicit_binary".to_owned(),
                detail: format!("specified --binary does not exist: {}", bin.display()),
            };
        }
        if bin.is_dir() {
            return CoreReadiness {
                ready: false,
                source: "explicit_binary".to_owned(),
                detail: format!("specified --binary is a directory: {}", bin.display()),
            };
        }
        match probe_binary_mcp_serve(bin) {
            Ok(true) => CoreReadiness {
                ready: true,
                source: "explicit_binary".to_owned(),
                detail: format!("verified `{}` supports `mcp serve --help`", bin.display()),
            },
            Ok(false) => CoreReadiness {
                ready: false,
                source: "explicit_binary".to_owned(),
                detail: format!(
                    "`{}` exited non-zero for `mcp serve --help` (MCP core unavailable in target binary)",
                    bin.display()
                ),
            },
            Err(err) => CoreReadiness {
                ready: false,
                source: "explicit_binary".to_owned(),
                detail: format!("failed to probe `{}`: {err}", bin.display()),
            },
        }
    } else {
        let has_mcp_serve = crate::Cli::command()
            .find_subcommand("mcp")
            .and_then(|mcp| mcp.find_subcommand("serve"))
            .is_some();
        if has_mcp_serve {
            CoreReadiness {
                ready: true,
                source: "builtin_cli".to_owned(),
                detail: "this magpie-rust binary includes `mcp serve`".to_owned(),
            }
        } else {
            CoreReadiness {
                ready: false,
                source: "builtin_cli".to_owned(),
                detail: "pending MCP core integration: this magpie-rust build does not yet include `mcp serve`".to_owned(),
            }
        }
    }
}

fn probe_binary_mcp_serve(bin: &Path) -> io::Result<bool> {
    let mut child = Command::new(bin)
        .args(["mcp", "serve", "--help"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "timed out waiting for `mcp serve --help`",
            ));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn resolve_binary_string(explicit: Option<&Path>) -> Result<String, String> {
    let path = match explicit {
        Some(p) => p.to_path_buf(),
        None => env::current_exe()
            .map_err(|e| format!("failed to resolve current magpie-rust executable: {e}"))?,
    };
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("executable path is not valid UTF-8: {}", path.display()))
}

fn resolve_scope(
    scope_flags: &ScopeFlags,
    cli_home: Option<&Path>,
    allow_default_project_read: bool,
) -> Result<(Scope, Option<PathBuf>, bool), String> {
    if scope_flags.global && scope_flags.project.is_some() {
        return Err("cannot combine `--global` and `--project`; choose one scope".to_owned());
    }
    if scope_flags.global && cli_home.is_some() {
        return Err(
            "cannot combine `--global` and `--home`; `--home` targets an isolated home directory"
                .to_owned(),
        );
    }
    if let Some(project) = &scope_flags.project {
        if project.as_os_str().is_empty() {
            return Err("empty `--project` directory".to_owned());
        }
        return Ok((
            Scope::Project(project.clone()),
            cli_home.map(Path::to_path_buf),
            false,
        ));
    }
    if let Some(home) = cli_home {
        return Ok((
            Scope::IsolatedHome(home.to_path_buf()),
            Some(home.to_path_buf()),
            false,
        ));
    }
    if scope_flags.global {
        let real_home = env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(PathBuf::from)
            .ok_or_else(|| "cannot resolve user home directory; pass `--home <DIR>`".to_owned())?;
        return Ok((Scope::RealGlobal(real_home), None, false));
    }
    if allow_default_project_read {
        let cwd =
            env::current_dir().map_err(|e| format!("failed to resolve current directory: {e}"))?;
        return Ok((Scope::Project(cwd), None, true));
    }
    Err(
        "refusing to modify real global client configs by default. Specify `--project <DIR>` (workspace/project scope, required for OpenWork), `--home <DIR>` (isolated home directory), or `--global` (explicit opt-in to real user-global configs)."
            .to_owned(),
    )
}

#[derive(Clone, Debug, Serialize)]
struct ProxyMarkerInfo {
    active: bool,
    marker_path: String,
    listen: Option<String>,
    intact: bool,
}

fn detect_proxy_marker(target_path: &Path) -> Option<ProxyMarkerInfo> {
    let mut marker_os = target_path.as_os_str().to_owned();
    marker_os.push(".magpie-rust.json");
    let marker_path = PathBuf::from(marker_os);
    let raw = fs::read(&marker_path).ok()?;
    let meta: Value = serde_json::from_slice(&raw).ok()?;
    if meta.get("managed").and_then(Value::as_str) != Some("magpie-rust") {
        return None;
    }
    let listen = meta
        .get("listen")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let intact = fs::read(target_path).ok().is_some_and(|bytes| {
        let hash = format!("{:x}", Sha256::digest(&bytes));
        meta.get("installed").and_then(Value::as_str) == Some(hash.as_str())
    });
    Some(ProxyMarkerInfo {
        active: true,
        marker_path: marker_path.display().to_string(),
        listen,
        intact,
    })
}

fn proxy_conflict_message(client: ClientKind, path: &Path, marker: &ProxyMarkerInfo) -> String {
    format!(
        "{} is currently managed by Magpie-Rust HTTP proxy wiring ({}); editing it in place would break `magpie-rust doctor` and `magpie-rust disconnect {}`. Use `--project <DIR>` for project-scoped MCP wiring (recommended), or run `magpie-rust disconnect {}` first, then connect MCP, then reconnect the proxy.",
        path.display(),
        marker.marker_path,
        client.as_str(),
        client.as_str(),
    )
}

struct FileLockGuard {
    _file: fs::File,
}

fn lock_target_path(
    cli_home: Option<&Path>,
    scope: &Scope,
    target_path: &Path,
) -> io::Result<FileLockGuard> {
    let lock_dir = if let Some(h) = cli_home {
        h.join(".config").join("magpie-rust").join("locks")
    } else if matches!(scope, Scope::Project(_)) {
        env::temp_dir().join("magpie-rust-mcp-locks")
    } else if let Some(cfg) = crate::paths::config_path() {
        cfg.parent().unwrap_or(Path::new(".")).join("locks")
    } else {
        env::temp_dir().join("magpie-rust-mcp-locks")
    };
    fs::create_dir_all(&lock_dir)?;
    let key = normalize_for_lock(target_path);
    let digest = format!("{:x}", Sha256::digest(key.as_os_str().as_encoded_bytes()));
    let lock_path = lock_dir.join(format!("mcp-client-{digest}.lock"));
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(FileLockGuard { _file: file })
}

fn normalize_for_lock(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(canon) = fs::canonicalize(&cur) {
            let mut out = canon;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name().map(|n| n.to_os_string()) else {
            return path.to_path_buf();
        };
        tail.push(name);
        if !cur.pop() {
            return path.to_path_buf();
        }
    }
}

fn format_path_err(client: ClientKind, path: &Path, err: impl std::fmt::Display) -> String {
    let msg = err.to_string();
    let path_str = path.display().to_string();
    if msg.contains(&path_str) {
        format!("{}: {msg}", client.as_str())
    } else {
        format!("{}: {path_str}: {msg}", client.as_str())
    }
}

fn read_existing_utf8(path: &Path) -> Result<Option<String>, String> {
    let resolved =
        crate::paths::resolve_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !resolved.exists {
        return Ok(None);
    }
    let bytes = fs::read(&resolved.write_path).map_err(|e| format!("{}: {e}", path.display()))?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| format!("{}: expected UTF-8 config file", path.display()))
}

fn run_preview(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, defaulted_project) =
        resolve_scope(&scope_flags, cli_home.as_deref(), true)?;
    let binary = resolve_binary_string(scope_flags.binary.as_deref())?;
    let readiness = detect_mcp_core_ready(scope_flags.binary.as_deref());
    let clients = client_arg.expand();

    let mut items = Vec::new();
    for client in clients {
        let resolution = resolve_target_path(client, &scope);
        match resolution {
            PathResolution::UnsupportedInScope { reason } => {
                if client_arg.is_single_openwork() {
                    return Err(reason);
                }
                items.push(json!({
                    "client": client.as_str(),
                    "status": "unsupported_in_scope",
                    "reason": reason,
                }));
            }
            PathResolution::Target { path, mut notes } => {
                let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
                let proxy = detect_proxy_marker(&path);
                let existing = read_existing_utf8(&path)?;
                let mut entry = json!({
                    "client": client.as_str(),
                    "display_name": client.display_name(),
                    "path": path.display().to_string(),
                    "format": client.format_label(),
                    "exists": existing.is_some(),
                    "command": spec.binary,
                    "args": spec.args,
                    "approval_note": client.approval_note(),
                    "proxy_managed": proxy.as_ref().is_some_and(|p| p.active),
                });
                if let Some(p) = &proxy {
                    notes.push(proxy_conflict_message(client, &path, p));
                    entry["proxy_marker"] = serde_json::to_value(p).expect("serializable");
                    entry["status"] = json!("blocked_by_proxy_marker");
                } else {
                    match plan_connect(&spec, existing.as_deref()) {
                        Ok(plan) => {
                            notes.extend(plan.notes);
                            entry["status"] = json!(plan.outcome);
                            entry["would_write"] = json!(plan.next_content.is_some());
                            if let Some(next) = plan.next_content {
                                entry["preview_content"] = json!(next);
                            }
                        }
                        Err(err) => {
                            entry["status"] = json!("conflict");
                            entry["error"] = json!(err);
                        }
                    }
                }
                entry["notes"] = json!(notes);
                items.push(entry);
            }
        }
    }

    let report = json!({
        "action": "preview",
        "scope": scope.label(),
        "defaulted_to_cwd_project": defaulted_project,
        "mcp_core_ready": readiness.ready,
        "mcp_core": readiness,
        "clients": items,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_preview_human(&report));
    }
    Ok(())
}

fn run_connect(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
    allow_pending_core: bool,
) -> Result<(), String> {
    let (scope, home_arg, _) = resolve_scope(&scope_flags, cli_home.as_deref(), false)?;
    let binary = resolve_binary_string(scope_flags.binary.as_deref())?;
    let readiness = detect_mcp_core_ready(scope_flags.binary.as_deref());
    if !readiness.ready && !allow_pending_core {
        return Err(format!(
            "refusing to write MCP client config: {}. Run `magpie-rust mcp-client preview {} ...` to inspect the planned change, pass `--binary <PATH>` for a build/fixture providing `mcp serve`, or pass `--allow-pending-core` to stage the config anyway.",
            readiness.detail,
            client_arg.expand().first().map_or("claude", |c| c.as_str()),
        ));
    }

    let clients = client_arg.expand();
    let mut plans = Vec::new();
    let mut skipped = Vec::new();
    let mut _locks = Vec::new();
    let mut seen_paths = std::collections::BTreeMap::<PathBuf, ClientKind>::new();

    for client in clients {
        match resolve_target_path(client, &scope) {
            PathResolution::UnsupportedInScope { reason } => {
                if client_arg.is_single_openwork() {
                    return Err(reason);
                }
                skipped.push(json!({
                    "client": client.as_str(),
                    "status": "unsupported_in_scope",
                    "reason": reason,
                }));
            }
            PathResolution::Target { path, mut notes } => {
                let norm = normalize_for_lock(&path);
                if let Some(prev) = seen_paths.insert(norm, client) {
                    return Err(format!(
                        "cannot connect both '{}' and '{}' to the same file ({}) because they use different MCP layouts (flat `mcp.<name>` vs v2 `mcp.servers.<name>`). Connect either '{}' or '{}' individually.",
                        prev.as_str(),
                        client.as_str(),
                        path.display(),
                        prev.as_str(),
                        client.as_str(),
                    ));
                }
                _locks.push(
                    lock_target_path(cli_home.as_deref(), &scope, &path)
                        .map_err(|e| format!("{}: lock failed: {e}", client.as_str()))?,
                );
                if let Some(marker) = detect_proxy_marker(&path) {
                    return Err(proxy_conflict_message(client, &path, &marker));
                }
                // Check writability up front before planning/applying across clients.
                crate::paths::resolve_for_write(&path)
                    .map_err(|e| format_path_err(client, &path, e))?;
                let existing = read_existing_utf8(&path)?;
                let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
                let plan = plan_connect(&spec, existing.as_deref())?;
                notes.extend(plan.notes);
                plans.push((client, path, spec, plan.outcome, plan.next_content, notes));
            }
        }
    }

    let mut results = Vec::new();
    for (client, path, spec, outcome, next_content, notes) in plans {
        if let Some(content) = next_content {
            crate::paths::write_atomic(&path, content.as_bytes(), false, None)
                .map_err(|e| format_path_err(client, &path, e))?;
        }
        results.push(json!({
            "client": client.as_str(),
            "display_name": client.display_name(),
            "path": path.display().to_string(),
            "format": client.format_label(),
            "status": outcome,
            "command": spec.binary,
            "args": spec.args,
            "approval_note": client.approval_note(),
            "notes": notes,
        }));
    }
    results.extend(skipped);

    let report = json!({
        "action": "connect",
        "scope": scope.label(),
        "mcp_core_ready": readiness.ready,
        "staged_with_pending_core": !readiness.ready && allow_pending_core,
        "mcp_core": readiness,
        "clients": results,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_action_human(&report, true));
    }
    Ok(())
}

fn run_disconnect(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, _) = resolve_scope(&scope_flags, cli_home.as_deref(), false)?;
    let binary = resolve_binary_string(scope_flags.binary.as_deref())?;
    let clients = client_arg.expand();
    let mut resolved_targets = Vec::new();
    let mut skipped = Vec::new();

    for client in clients {
        match resolve_target_path(client, &scope) {
            PathResolution::UnsupportedInScope { reason } => {
                if client_arg.is_single_openwork() {
                    return Err(reason);
                }
                skipped.push(json!({
                    "client": client.as_str(),
                    "status": "unsupported_in_scope",
                    "reason": reason,
                }));
            }
            PathResolution::Target { path, notes } => {
                resolved_targets.push((client, path, notes));
            }
        }
    }

    // Group targets by normalized path so `disconnect all --project DIR` handles shared
    // opencode.json(c) cleanly when either openwork OR opencode owns the entry.
    let mut path_counts = std::collections::BTreeMap::<PathBuf, usize>::new();
    for (_, path, _) in &resolved_targets {
        *path_counts.entry(normalize_for_lock(path)).or_insert(0) += 1;
    }

    let mut plans = Vec::new();
    let mut _locks = Vec::new();
    let mut locked_paths = std::collections::BTreeSet::<PathBuf>::new();
    let mut handled_shared = std::collections::BTreeSet::<PathBuf>::new();

    for (client, path, mut notes) in resolved_targets {
        let norm = normalize_for_lock(&path);
        if locked_paths.insert(norm.clone()) {
            _locks.push(
                lock_target_path(cli_home.as_deref(), &scope, &path)
                    .map_err(|e| format!("{}: lock failed: {e}", client.as_str()))?,
            );
        }
        let shared = path_counts.get(&norm).copied().unwrap_or(0) > 1;
        if shared && handled_shared.contains(&norm) {
            plans.push((client, path, EditOutcome::AlreadyDisconnected, None, notes));
            continue;
        }
        let existing = read_existing_utf8(&path)?;
        let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
        let keep_empty = keep_empty_container_for(client, &scope);
        let plan = match plan_disconnect(&spec, existing.as_deref(), keep_empty) {
            Ok(plan) => plan,
            Err(err) if shared && client_arg == ClientArg::All => {
                // In `disconnect all`, if the sibling client sharing this file owns the entry,
                // let that sibling remove it instead of failing.
                let sibling = if client == ClientKind::Openwork {
                    ClientKind::Opencode
                } else {
                    ClientKind::Openwork
                };
                let sibling_spec = ServerSpec::new(sibling, binary.clone(), home_arg.as_deref());
                if matches!(
                    inspect_entry(&sibling_spec, existing.as_deref()),
                    Ok((
                        EntryState::ManagedExact | EntryState::ManagedUpdateable { .. },
                        _
                    ))
                ) {
                    plans.push((client, path, EditOutcome::AlreadyDisconnected, None, notes));
                    continue;
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        if plan.next_content.is_some() {
            if let Some(marker) = detect_proxy_marker(&path) {
                return Err(proxy_conflict_message(client, &path, &marker));
            }
            crate::paths::resolve_for_write(&path)
                .map_err(|e| format_path_err(client, &path, e))?;
            if shared {
                handled_shared.insert(norm);
            }
        }
        notes.extend(plan.notes);
        plans.push((client, path, plan.outcome, plan.next_content, notes));
    }

    let mut results = Vec::new();
    for (client, path, outcome, next_content, notes) in plans {
        if let Some(content) = next_content {
            crate::paths::write_atomic(&path, content.as_bytes(), false, None)
                .map_err(|e| format_path_err(client, &path, e))?;
        }
        results.push(json!({
            "client": client.as_str(),
            "display_name": client.display_name(),
            "path": path.display().to_string(),
            "status": outcome,
            "notes": notes,
        }));
    }
    results.extend(skipped);

    let report = json!({
        "action": "disconnect",
        "scope": scope.label(),
        "clients": results,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_action_human(&report, false));
    }
    Ok(())
}

fn run_status(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, defaulted_project) =
        resolve_scope(&scope_flags, cli_home.as_deref(), true)?;
    let binary = resolve_binary_string(scope_flags.binary.as_deref())?;
    let readiness = detect_mcp_core_ready(scope_flags.binary.as_deref());
    let clients = client_arg.expand();

    let mut items = Vec::new();
    for client in clients {
        match resolve_target_path(client, &scope) {
            PathResolution::UnsupportedInScope { reason } => {
                if client_arg.is_single_openwork() {
                    return Err(reason);
                }
                items.push(json!({
                    "client": client.as_str(),
                    "status": "unsupported_in_scope",
                    "connected": false,
                    "reason": reason,
                }));
            }
            PathResolution::Target { path, mut notes } => {
                let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
                let proxy = detect_proxy_marker(&path);
                let read_res = read_existing_utf8(&path);
                let mut entry = json!({
                    "client": client.as_str(),
                    "display_name": client.display_name(),
                    "path": path.display().to_string(),
                    "format": client.format_label(),
                    "proxy_managed": proxy.as_ref().is_some_and(|p| p.active),
                });
                if let Some(p) = &proxy {
                    entry["proxy_marker"] = serde_json::to_value(p).expect("serializable");
                    notes.push(proxy_conflict_message(client, &path, p));
                }
                match read_res {
                    Err(err) => {
                        entry["exists"] = json!(true);
                        entry["connected"] = json!(false);
                        entry["status"] = json!("error");
                        entry["error"] = json!(err);
                    }
                    Ok(existing) => {
                        entry["exists"] = json!(existing.is_some());
                        match inspect_entry(&spec, existing.as_deref()) {
                            Ok((EntryState::Absent, extra)) => {
                                notes.extend(extra);
                                entry["connected"] = json!(false);
                                entry["status"] = json!("not_connected");
                            }
                            Ok((EntryState::ManagedExact, extra)) => {
                                notes.extend(extra);
                                entry["connected"] = json!(true);
                                entry["status"] = json!("connected");
                                entry["command"] = json!(spec.binary);
                                entry["args"] = json!(spec.args);
                            }
                            Ok((EntryState::ManagedUpdateable { existing_command }, extra)) => {
                                notes.extend(extra);
                                entry["connected"] = json!(true);
                                entry["status"] = json!("connected_outdated");
                                entry["existing_command"] = json!(existing_command);
                            }
                            Ok((EntryState::Conflict { reason }, extra)) => {
                                notes.extend(extra);
                                entry["connected"] = json!(false);
                                entry["status"] = json!("conflict");
                                entry["error"] = json!(reason);
                            }
                            Err(err) => {
                                entry["connected"] = json!(false);
                                entry["status"] = json!("invalid_config");
                                entry["error"] = json!(err);
                            }
                        }
                    }
                }
                entry["notes"] = json!(notes);
                items.push(entry);
            }
        }
    }

    let report = json!({
        "action": "status",
        "scope": scope.label(),
        "defaulted_to_cwd_project": defaulted_project,
        "mcp_core_ready": readiness.ready,
        "mcp_core": readiness,
        "clients": items,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_status_human(&report));
    }
    Ok(())
}

fn format_preview_human(report: &Value) -> String {
    let mut out = String::new();
    let scope = report["scope"].as_str().unwrap_or("project");
    out.push_str(&format!(
        "Magpie-Rust MCP Client Preview (scope: {scope})\n"
    ));
    if report["defaulted_to_cwd_project"] == true {
        out.push_str("  Note: defaulted to current working directory (--project .); connect requires explicit --project, --home, or --global.\n");
    }
    if report["mcp_core_ready"] == false {
        out.push_str(&format!(
            "  ! {}\n",
            report["mcp_core"]["detail"]
                .as_str()
                .unwrap_or("MCP core pending")
        ));
    }
    if let Some(clients) = report["clients"].as_array() {
        for item in clients {
            let name = item["client"].as_str().unwrap_or("?");
            let status = item["status"].as_str().unwrap_or("?");
            let path = item["path"].as_str().unwrap_or("-");
            out.push_str(&format!("\n[{name}] {status} -> {path}\n"));
            if let Some(reason) = item["reason"].as_str().or_else(|| item["error"].as_str()) {
                out.push_str(&format!("  ! {reason}\n"));
            }
            if let Some(preview) = item["preview_content"].as_str() {
                out.push_str("  --- planned file ---\n");
                for line in preview.lines() {
                    out.push_str(&format!("  {line}\n"));
                }
                out.push_str("  --- end ---\n");
            }
            if let Some(note) = item["approval_note"].as_str() {
                out.push_str(&format!("  Approval: {note}\n"));
            }
            if let Some(notes) = item["notes"].as_array() {
                for n in notes.iter().filter_map(Value::as_str) {
                    out.push_str(&format!("  Note: {n}\n"));
                }
            }
        }
    }
    out
}

fn format_action_human(report: &Value, is_connect: bool) -> String {
    let mut out = String::new();
    let title = if is_connect {
        "Magpie-Rust MCP Client Connect"
    } else {
        "Magpie-Rust MCP Client Disconnect"
    };
    let scope = report["scope"].as_str().unwrap_or("project");
    out.push_str(&format!("{title} (scope: {scope})\n"));
    if report["staged_with_pending_core"] == true {
        out.push_str("  ! Staged with --allow-pending-core: `magpie-rust mcp serve` is not yet built into this binary.\n");
    }
    if let Some(clients) = report["clients"].as_array() {
        for item in clients {
            let name = item["client"].as_str().unwrap_or("?");
            let status = item["status"].as_str().unwrap_or("?");
            let path = item["path"].as_str().unwrap_or("-");
            let mark = match status {
                "added" | "updated" | "removed" => "✓",
                "already_connected" | "already_disconnected" | "unsupported_in_scope" => "·",
                _ => "!",
            };
            out.push_str(&format!("  {mark} {name:<10} {status:<20} {path}\n"));
            if let Some(reason) = item["reason"].as_str() {
                out.push_str(&format!("    {reason}\n"));
            }
            if let Some(note) = item["approval_note"].as_str() {
                out.push_str(&format!("    {note}\n"));
            }
        }
    }
    out
}

fn format_status_human(report: &Value) -> String {
    let mut out = String::new();
    let scope = report["scope"].as_str().unwrap_or("project");
    out.push_str(&format!("Magpie-Rust MCP Client Status (scope: {scope})\n"));
    if report["mcp_core_ready"] == false {
        out.push_str(&format!(
            "  ! {}\n",
            report["mcp_core"]["detail"]
                .as_str()
                .unwrap_or("MCP core pending")
        ));
    }
    if let Some(clients) = report["clients"].as_array() {
        for item in clients {
            let name = item["client"].as_str().unwrap_or("?");
            let status = item["status"].as_str().unwrap_or("?");
            let path = item["path"].as_str().unwrap_or("-");
            let mark = match status {
                "connected" => "✓",
                "connected_outdated" | "conflict" | "error" | "invalid_config" => "!",
                _ => "·",
            };
            out.push_str(&format!("  {mark} {name:<10} {status:<20} {path}\n"));
            if let Some(err) = item["error"].as_str().or_else(|| item["reason"].as_str()) {
                out.push_str(&format!("    {err}\n"));
            }
            if item["proxy_managed"] == true {
                out.push_str("    proxy-managed file (.magpie-rust.json active)\n");
            }
        }
    }
    out
}

#[allow(dead_code)]
fn _outcome_marker(_: EditOutcome) {}
