//! Conflict-safe, reversible MCP client registration (`magpie-rust mcp-client`).
//!
//! Manages only the dedicated `"magpie-rust"` MCP server entry in:
//! OpenWork workspaces, OpenCode, Claude Code, Codex, Gemini CLI, and Cursor.
//!
//! Key guarantees:
//! - Never writes to real global user config by default (requires `--project`, `--home`, or explicit `--global`).
//! - Normalizes `--home`, `--project`, and `--binary` to reliable absolute paths before saving.
//! - Enforces strict symlink/parent isolation boundaries for `--project` and `--home` on all reads and writes.
//! - Preserves JSON(C) and TOML comments, trailing commas, unknown fields, user MCPs, original bytes, and Unix modes.
//! - Rejects UTF-8 BOM OpenWork workspace configs (upstream OpenWork v0.18.83 marks them invalid) with lossless fix steps.
//! - Stages all batch (`all`) writes before committing any file, with safe rollback preserving concurrent user edits
//!   and explicit recovery guidance on partial failure.
//! - Distinguishes newly created files from pre-existing/user-modified files on `disconnect`.
//! - Protects existing `src/clients.rs` HTTP proxy markers (`.magpie-rust.json`) from corruption.
//! - Never auto-approves tools in any client.

pub(crate) mod deskdive;
pub(crate) mod formats;
pub(crate) mod jsonc;

use std::{
    env, fs, io,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use self::formats::{
    ClientKind, EditOutcome, EntryState, PathResolution, Scope, ServerSpec, has_no_user_content,
    inspect_entry, keep_empty_container_for, plan_connect, plan_disconnect, resolve_target_path,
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

    fn as_cli_str(self) -> &'static str {
        match self {
            ClientArg::Openwork => "openwork",
            ClientArg::Opencode => "opencode",
            ClientArg::Claude => "claude",
            ClientArg::Codex => "codex",
            ClientArg::Gemini => "gemini",
            ClientArg::Cursor => "cursor",
            ClientArg::All => "all",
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
    /// Override the executable path registered in client MCP configs.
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
    let abs_cli_home = cli_home.as_deref().map(absolutize_path).transpose()?;
    match args.command {
        McpClientCmd::Preview { client, scope } => run_preview(client, scope, abs_cli_home),
        McpClientCmd::Connect { client, scope } => run_connect(client, scope, abs_cli_home),
        McpClientCmd::Status { client, scope } => run_status(client, scope, abs_cli_home),
        McpClientCmd::Disconnect { client, scope } => run_disconnect(client, scope, abs_cli_home),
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

/// Strips Windows verbatim `\\?\` / `\\?\UNC\` prefixes returned by `fs::canonicalize`
/// so stored CLI paths remain clean, portable Windows paths.
fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str() {
            if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{unc}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

/// Converts a relative or non-canonical path into a stable, absolute path.
/// Canonicalizes the deepest existing ancestor so relative paths remain valid
/// regardless of which working directory a client later launches the MCP server from.
fn absolutize_path(path: &Path) -> Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("empty path".to_owned());
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .map_err(|e| format!("failed to resolve current directory: {e}"))?
            .join(path)
    };
    let lexical = lexical_normalize(&abs);
    if let Ok(canon) = fs::canonicalize(&lexical) {
        return Ok(strip_windows_verbatim(canon));
    }
    let mut tail = Vec::new();
    let mut cur = lexical.clone();
    loop {
        if let Ok(canon) = fs::canonicalize(&cur) {
            let mut out = strip_windows_verbatim(canon);
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return Ok(out);
        }
        let Some(name) = cur.file_name().map(|n| n.to_os_string()) else {
            return Ok(lexical);
        };
        tail.push(name);
        if !cur.pop() {
            return Ok(lexical);
        }
    }
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Verifies that `target` and every existing parent directory / symlink beneath the isolated
/// `--project` or `--home` boundary resolves strictly inside that boundary.
fn ensure_within_boundary(scope: &Scope, target: &Path) -> Result<(), String> {
    let root = match scope {
        Scope::Project(p) | Scope::IsolatedHome(p) => p,
        Scope::RealGlobal(_) => return Ok(()),
    };
    let canon_root = absolutize_path(root)?;
    let rel = target.strip_prefix(root).map_err(|_| {
        format!(
            "refusing to access {}: path is outside the isolated {} boundary {}",
            target.display(),
            scope.label(),
            canon_root.display()
        )
    })?;

    let mut cur = root.to_path_buf();
    let components: Vec<Component<'_>> = rel.components().collect();
    for (idx, comp) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        match comp {
            Component::Normal(part) => cur.push(part),
            Component::CurDir => continue,
            _ => {
                return Err(format!(
                    "refusing to access {}: invalid path component inside isolated {} boundary",
                    target.display(),
                    scope.label()
                ));
            }
        }
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let resolved = fs::canonicalize(&cur).map_err(|e| {
                        format!(
                            "refusing dangling or unreadable symlink {} inside isolated {} boundary: {e}",
                            cur.display(),
                            scope.label()
                        )
                    })?;
                    let resolved = strip_windows_verbatim(resolved);
                    if !resolved.starts_with(&canon_root) {
                        return Err(format!(
                            "refusing to access {}: symlink {} resolves to {} outside the isolated {} boundary {}",
                            target.display(),
                            cur.display(),
                            resolved.display(),
                            scope.label(),
                            canon_root.display()
                        ));
                    }
                    let target_meta = fs::metadata(&resolved).map_err(|e| {
                        format!("cannot inspect symlink target {}: {e}", cur.display())
                    })?;
                    if is_last && !target_meta.is_file() {
                        return Err(format!(
                            "refusing symlink {} pointing to a non-file",
                            cur.display()
                        ));
                    }
                    if !is_last && !target_meta.is_dir() {
                        return Err(format!(
                            "refusing parent path {} pointing to a non-directory",
                            cur.display()
                        ));
                    }
                } else if is_last {
                    if !meta.is_file() {
                        return Err(format!("refusing non-file path {}", cur.display()));
                    }
                } else if !meta.is_dir() {
                    return Err(format!(
                        "refusing parent path {} which is not a directory",
                        cur.display()
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Verify the deepest existing ancestor resolves inside `canon_root`.
                if let Some(parent) = cur.parent() {
                    let canon_parent = absolutize_path(parent)?;
                    if !canon_parent.starts_with(&canon_root) {
                        return Err(format!(
                            "refusing to access {}: parent {} resolves to {} outside the isolated {} boundary {}",
                            target.display(),
                            parent.display(),
                            canon_parent.display(),
                            scope.label(),
                            canon_root.display()
                        ));
                    }
                }
                break;
            }
            Err(e) => {
                return Err(format!("cannot inspect {}: {e}", cur.display()));
            }
        }
    }

    // Final sanity check on the resolved path of the target itself if it exists.
    if target.symlink_metadata().is_ok() {
        let canon_target = strip_windows_verbatim(
            fs::canonicalize(target)
                .map_err(|e| format!("cannot resolve {}: {e}", target.display()))?,
        );
        if !canon_target.starts_with(&canon_root) {
            return Err(format!(
                "refusing to access {}: resolved path {} escapes isolated {} boundary {}",
                target.display(),
                canon_target.display(),
                scope.label(),
                canon_root.display()
            ));
        }
    }
    Ok(())
}

fn verify_explicit_binary(bin: &Path) -> Result<(), String> {
    if !bin.exists() {
        return Err(format!(
            "specified --binary does not exist: {}",
            bin.display()
        ));
    }
    if bin.is_dir() {
        return Err(format!(
            "specified --binary is a directory: {}",
            bin.display()
        ));
    }
    match probe_binary_mcp_serve(bin) {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "specified --binary `{}` exited non-zero for `mcp serve --help`",
            bin.display()
        )),
        Err(err) => Err(format!(
            "failed to probe specified --binary `{}`: {err}",
            bin.display()
        )),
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

fn resolve_binary(explicit: Option<&Path>, verify_for_connect: bool) -> Result<String, String> {
    let abs = match explicit {
        Some(p) => {
            let abs = absolutize_path(p)?;
            if verify_for_connect {
                verify_explicit_binary(&abs)?;
            }
            abs
        }
        None => {
            let exe = env::current_exe()
                .map_err(|e| format!("failed to resolve current magpie-rust executable: {e}"))?;
            absolutize_path(&exe)?
        }
    };
    abs.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("executable path is not valid UTF-8: {}", abs.display()))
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
        let abs_project = absolutize_path(project)?;
        return Ok((
            Scope::Project(abs_project),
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
        return Ok((Scope::RealGlobal(absolutize_path(&real_home)?), None, false));
    }
    if allow_default_project_read {
        let cwd =
            env::current_dir().map_err(|e| format!("failed to resolve current directory: {e}"))?;
        return Ok((Scope::Project(absolutize_path(&cwd)?), None, true));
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

fn detect_proxy_marker(
    scope: &Scope,
    target_path: &Path,
) -> Result<Option<ProxyMarkerInfo>, String> {
    let mut marker_os = target_path.as_os_str().to_owned();
    marker_os.push(".magpie-rust.json");
    let marker_path = PathBuf::from(marker_os);
    if marker_path.symlink_metadata().is_ok() {
        ensure_within_boundary(scope, &marker_path)?;
    }
    let Ok(raw) = fs::read(&marker_path) else {
        return Ok(None);
    };
    let Ok(meta) = serde_json::from_slice::<Value>(&raw) else {
        return Ok(None);
    };
    if meta.get("managed").and_then(Value::as_str) != Some("magpie-rust") {
        return Ok(None);
    }
    let listen = meta
        .get("listen")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let intact = fs::read(target_path).ok().is_some_and(|bytes| {
        let hash = sha256_hex(&bytes);
        meta.get("installed").and_then(Value::as_str) == Some(hash.as_str())
    });
    Ok(Some(ProxyMarkerInfo {
        active: true,
        marker_path: marker_path.display().to_string(),
        listen,
        intact,
    }))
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

fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

#[cfg(unix)]
fn read_unix_mode(path: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .ok()
        .map(|m| m.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn read_unix_mode(_path: &Path) -> Option<u32> {
    None
}

struct FileLockGuard {
    _file: fs::File,
}

fn state_dir_for(_cli_home: Option<&Path>, scope: &Scope) -> Result<PathBuf, String> {
    match scope {
        Scope::IsolatedHome(h) => {
            let lock_dir = h.join(".config").join("magpie-rust").join("locks");
            ensure_within_boundary(scope, &lock_dir.join("probe.lock"))?;
            Ok(lock_dir)
        }
        Scope::Project(_) => Ok(env::temp_dir().join("magpie-rust-mcp-locks")),
        Scope::RealGlobal(_) => {
            if let Some(cfg) = crate::paths::config_path() {
                return Ok(cfg.parent().unwrap_or(Path::new(".")).join("locks"));
            }
            Ok(env::temp_dir().join("magpie-rust-mcp-locks"))
        }
    }
}

fn lock_target_path(
    cli_home: Option<&Path>,
    scope: &Scope,
    target_path: &Path,
) -> Result<FileLockGuard, String> {
    let lock_dir = state_dir_for(cli_home, scope)?;
    fs::create_dir_all(&lock_dir).map_err(|e| {
        format!(
            "failed to create lock directory {}: {e}",
            lock_dir.display()
        )
    })?;
    let key = normalize_for_lock(target_path);
    let digest = sha256_hex(key.as_os_str().as_encoded_bytes());
    let lock_path = lock_dir.join(format!("mcp-client-{digest}.lock"));
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("failed to open lock file: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    fs2::FileExt::lock_exclusive(&file).map_err(|e| format!("failed to acquire file lock: {e}"))?;
    Ok(FileLockGuard { _file: file })
}

/// Secret-free creation metadata stored strictly in `state_dir_for` (never inside `--project`),
/// allowing `disconnect` to distinguish an untouched file created by `connect` from a
/// pre-existing or user-modified file without ever storing raw config contents.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct CreationState {
    created: bool,
    installed_sha256: String,
}

fn creation_state_path(
    cli_home: Option<&Path>,
    scope: &Scope,
    target_path: &Path,
) -> Result<PathBuf, String> {
    let dir = state_dir_for(cli_home, scope)?;
    let key = normalize_for_lock(target_path);
    let digest = sha256_hex(key.as_os_str().as_encoded_bytes());
    Ok(dir.join(format!("mcp-created-{digest}.json")))
}

fn read_creation_state(
    cli_home: Option<&Path>,
    scope: &Scope,
    target_path: &Path,
) -> Option<CreationState> {
    let p = creation_state_path(cli_home, scope, target_path).ok()?;
    let bytes = fs::read(p).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_creation_state(
    cli_home: Option<&Path>,
    scope: &Scope,
    target_path: &Path,
    state: &CreationState,
) {
    if let Ok(p) = creation_state_path(cli_home, scope, target_path)
        && let Ok(bytes) = serde_json::to_vec(state)
    {
        let _ = crate::paths::write_atomic(&p, &bytes, false, Some(0o600));
    }
}

fn remove_creation_state(cli_home: Option<&Path>, scope: &Scope, target_path: &Path) {
    if let Ok(p) = creation_state_path(cli_home, scope, target_path) {
        let _ = fs::remove_file(p);
    }
}

fn normalize_for_lock(path: &Path) -> PathBuf {
    absolutize_path(path).unwrap_or_else(|_| path.to_path_buf())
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

fn read_existing_utf8(scope: &Scope, path: &Path) -> Result<Option<(String, Vec<u8>)>, String> {
    ensure_within_boundary(scope, path)?;
    let resolved =
        crate::paths::resolve_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !resolved.exists {
        return Ok(None);
    }
    let bytes = fs::read(&resolved.write_path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8(bytes.clone())
        .map_err(|_| format!("{}: expected UTF-8 config file", path.display()))?;
    Ok(Some((text, bytes)))
}

fn run_preview(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, defaulted_project) =
        resolve_scope(&scope_flags, cli_home.as_deref(), true)?;
    let binary = resolve_binary(scope_flags.binary.as_deref(), false)?;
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
                if let Err(err) = ensure_within_boundary(&scope, &path) {
                    if client_arg != ClientArg::All {
                        return Err(err);
                    }
                    items.push(json!({
                        "client": client.as_str(),
                        "display_name": client.display_name(),
                        "path": path.display().to_string(),
                        "status": "boundary_error",
                        "error": err,
                    }));
                    continue;
                }
                let proxy = detect_proxy_marker(&scope, &path)?;
                let existing = read_existing_utf8(&scope, &path)?;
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
                    match plan_connect(&spec, existing.as_ref().map(|(s, _)| s.as_str())) {
                        Ok(plan) => {
                            notes.extend(plan.notes);
                            entry["status"] = json!(plan.outcome);
                            entry["would_write"] = json!(plan.next_content.is_some());
                            if let Some(next) = plan.next_content {
                                entry["preview_content"] = json!(next);
                            }
                        }
                        Err(err) => {
                            let status = if err.contains("UTF-8 BOM") {
                                "invalid_config"
                            } else {
                                "conflict"
                            };
                            entry["status"] = json!(status);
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
        "clients": items,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_preview_human(&report));
    }
    Ok(())
}

enum StagedAction {
    NoOp,
    Write {
        tmp: tempfile::NamedTempFile,
        target: PathBuf,
        written_bytes: Vec<u8>,
        next_creation_state: Option<CreationState>,
    },
    DeleteFile {
        target: PathBuf,
    },
}

struct StagedPlan {
    client: ClientKind,
    path: PathBuf,
    spec: ServerSpec,
    outcome: EditOutcome,
    notes: Vec<String>,
    original_bytes: Option<Vec<u8>>,
    original_mode: Option<u32>,
    original_creation_state: Option<CreationState>,
    action: StagedAction,
}

#[derive(Clone, Debug, Serialize)]
struct RollbackRecord {
    client: String,
    path: String,
    status: String,
    detail: String,
}

#[derive(Clone, Debug, Serialize)]
struct BatchFailureReport {
    action: String,
    scope: String,
    phase: String,
    failed_client: String,
    failed_path: String,
    error: String,
    rolled_back: Vec<RollbackRecord>,
    remaining_committed: Vec<RollbackRecord>,
    not_attempted: Vec<Value>,
    recovery_commands: Vec<String>,
}

struct CommittedOp {
    client: ClientKind,
    path: PathBuf,
    spec: ServerSpec,
    is_connect: bool,
    original_bytes: Option<Vec<u8>>,
    original_mode: Option<u32>,
    original_creation_state: Option<CreationState>,
    written_bytes: Option<Vec<u8>>,
}

/// Probes that a file can be removed (file is writable and parent directory allows unlink/rename)
/// without leaving any stray files behind.
fn stage_delete_check(path: &Path) -> io::Result<PathBuf> {
    let resolved = crate::paths::resolve_for_write(path)?;
    if resolved.is_symlink {
        return Err(io::Error::other(format!(
            "refusing to delete symlink {}",
            path.display()
        )));
    }
    let dir = resolved.write_path.parent().unwrap_or(Path::new("."));
    let probe =
        tempfile::NamedTempFile::new_in(dir).map_err(|e| crate::paths::strip_temp_path(&e))?;
    drop(probe);
    Ok(resolved.write_path)
}

fn build_recovery_commands(
    is_connect: bool,
    client_arg: ClientArg,
    scope: &Scope,
    cli_home: Option<&Path>,
    explicit_binary: Option<&Path>,
) -> Vec<String> {
    let mut prefix = vec!["magpie-rust".to_owned()];
    if let Some(h) = cli_home {
        prefix.push("--home".to_owned());
        prefix.push(shell_quote(&h.display().to_string()));
    }
    let mut suffix = Vec::new();
    match scope {
        Scope::Project(p) => {
            suffix.push("--project".to_owned());
            suffix.push(shell_quote(&p.display().to_string()));
        }
        Scope::RealGlobal(_) => suffix.push("--global".to_owned()),
        Scope::IsolatedHome(_) => {}
    }
    if let Some(b) = explicit_binary {
        suffix.push("--binary".to_owned());
        suffix.push(shell_quote(&b.display().to_string()));
    }
    let action = if is_connect { "connect" } else { "disconnect" };
    let status_cmd = format!(
        "{} mcp-client status {} {}",
        prefix.join(" "),
        client_arg.as_cli_str(),
        suffix.join(" ")
    )
    .trim()
    .to_owned();
    let retry_cmd = format!(
        "{} mcp-client {} {} {}",
        prefix.join(" "),
        action,
        client_arg.as_cli_str(),
        suffix.join(" ")
    )
    .trim()
    .to_owned();
    vec![status_cmd, retry_cmd]
}

fn shell_quote(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | ':' | '\\'))
    {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn collect_missing_ancestors(path: &Path) -> Vec<PathBuf> {
    let mut missing = Vec::new();
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir.exists() {
            break;
        }
        missing.push(dir.to_path_buf());
        cur = dir.parent();
    }
    missing
}

fn cleanup_empty_dirs(dirs: &[PathBuf]) {
    // Remove deepest created directories first; ignore non-empty directories.
    for dir in dirs {
        let _ = fs::remove_dir(dir);
    }
}

struct BatchCtx<'a> {
    is_connect: bool,
    scope: &'a Scope,
    json_output: bool,
    recovery_commands: &'a [String],
}

fn emit_stage_failure(
    ctx: &BatchCtx<'_>,
    client: ClientKind,
    path: &Path,
    err: String,
    created_dirs: &[PathBuf],
) -> String {
    cleanup_empty_dirs(created_dirs);
    let report = BatchFailureReport {
        action: if ctx.is_connect {
            "connect".to_owned()
        } else {
            "disconnect".to_owned()
        },
        scope: ctx.scope.label().to_owned(),
        phase: "stage".to_owned(),
        failed_client: client.as_str().to_owned(),
        failed_path: path.display().to_string(),
        error: err,
        rolled_back: Vec::new(),
        remaining_committed: Vec::new(),
        not_attempted: Vec::new(),
        recovery_commands: ctx.recovery_commands.to_vec(),
    };
    if ctx.json_output {
        println!("{}", serde_json::to_value(&report).expect("serializable"));
    }
    format_batch_failure_human(&report)
}

fn run_connect(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, _) = resolve_scope(&scope_flags, cli_home.as_deref(), false)?;
    let binary = resolve_binary(scope_flags.binary.as_deref(), true)?;
    let recovery = build_recovery_commands(
        true,
        client_arg,
        &scope,
        cli_home.as_deref(),
        scope_flags.binary.as_deref(),
    );
    let batch_ctx = BatchCtx {
        is_connect: true,
        scope: &scope,
        json_output: scope_flags.json,
        recovery_commands: &recovery,
    };
    let clients = client_arg.expand();

    let mut staged = Vec::new();
    let mut skipped = Vec::new();
    let mut _locks = Vec::new();
    let mut created_dirs = Vec::new();
    let mut seen_paths = std::collections::BTreeMap::<PathBuf, ClientKind>::new();

    // Phase 1: Validate boundaries, locks, proxy markers, conflicts, AND stage every temp file
    // before committing ANY target file. Any failure here leaves ZERO files modified.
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
                if let Err(err) = ensure_within_boundary(&scope, &path) {
                    cleanup_empty_dirs(&created_dirs);
                    return Err(err);
                }
                let norm = normalize_for_lock(&path);
                if let Some(prev) = seen_paths.insert(norm, client) {
                    cleanup_empty_dirs(&created_dirs);
                    return Err(format!(
                        "cannot connect both '{}' and '{}' to the same file ({}) because they use different MCP layouts (flat `mcp.<name>` vs v2 `mcp.servers.<name>`). Connect either '{}' or '{}' individually.",
                        prev.as_str(),
                        client.as_str(),
                        path.display(),
                        prev.as_str(),
                        client.as_str(),
                    ));
                }
                match lock_target_path(cli_home.as_deref(), &scope, &path) {
                    Ok(guard) => _locks.push(guard),
                    Err(e) => {
                        return Err(emit_stage_failure(
                            &batch_ctx,
                            client,
                            &path,
                            e,
                            &created_dirs,
                        ));
                    }
                }
                if let Some(marker) = detect_proxy_marker(&scope, &path)? {
                    cleanup_empty_dirs(&created_dirs);
                    return Err(proxy_conflict_message(client, &path, &marker));
                }
                let existing = read_existing_utf8(&scope, &path)?;
                let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
                let original_creation_state =
                    read_creation_state(cli_home.as_deref(), &scope, &path);
                let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
                let plan = match plan_connect(&spec, existing.as_ref().map(|(s, _)| s.as_str())) {
                    Ok(p) => p,
                    Err(e) => {
                        cleanup_empty_dirs(&created_dirs);
                        return Err(e);
                    }
                };
                notes.extend(plan.notes);

                let action = if let Some(content) = plan.next_content {
                    let written_bytes = content.into_bytes();
                    let next_creation_state = match (&existing, &original_creation_state) {
                        (None, _) => Some(CreationState {
                            created: true,
                            installed_sha256: sha256_hex(&written_bytes),
                        }),
                        (Some((_, orig_bytes)), Some(prev))
                            if prev.created && sha256_hex(orig_bytes) == prev.installed_sha256 =>
                        {
                            Some(CreationState {
                                created: true,
                                installed_sha256: sha256_hex(&written_bytes),
                            })
                        }
                        _ => None,
                    };
                    let new_dirs = collect_missing_ancestors(&path);
                    let (tmp, target) =
                        match crate::paths::prepare_write(&path, &written_bytes, None) {
                            Ok(pair) => {
                                created_dirs.extend(new_dirs);
                                pair
                            }
                            Err(e) => {
                                return Err(emit_stage_failure(
                                    &batch_ctx,
                                    client,
                                    &path,
                                    format_path_err(client, &path, e),
                                    &created_dirs,
                                ));
                            }
                        };
                    StagedAction::Write {
                        tmp,
                        target,
                        written_bytes,
                        next_creation_state,
                    }
                } else {
                    StagedAction::NoOp
                };

                staged.push(StagedPlan {
                    client,
                    path,
                    spec,
                    outcome: plan.outcome,
                    notes,
                    original_bytes: existing.map(|(_, b)| b),
                    original_mode,
                    original_creation_state,
                    action,
                });
            }
        }
    }

    // Phase 2: Commit staged files with safe rollback & structured partial-failure reporting.
    let results = commit_staged_plans(
        staged,
        true,
        &scope,
        cli_home.as_deref(),
        scope_flags.json,
        &recovery,
        |_| Ok(()),
    )?;

    let mut all_results = results;
    all_results.extend(skipped);

    let report = json!({
        "action": "connect",
        "scope": scope.label(),
        "clients": all_results,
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
    let binary = resolve_binary(scope_flags.binary.as_deref(), false)?;
    let recovery = build_recovery_commands(
        false,
        client_arg,
        &scope,
        cli_home.as_deref(),
        scope_flags.binary.as_deref(),
    );
    let batch_ctx = BatchCtx {
        is_connect: false,
        scope: &scope,
        json_output: scope_flags.json,
        recovery_commands: &recovery,
    };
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
                ensure_within_boundary(&scope, &path)?;
                resolved_targets.push((client, path, notes));
            }
        }
    }

    let mut path_counts = std::collections::BTreeMap::<PathBuf, usize>::new();
    for (_, path, _) in &resolved_targets {
        *path_counts.entry(normalize_for_lock(path)).or_insert(0) += 1;
    }

    let mut staged = Vec::new();
    let mut _locks = Vec::new();
    let mut locked_paths = std::collections::BTreeSet::<PathBuf>::new();
    let mut handled_shared = std::collections::BTreeSet::<PathBuf>::new();

    // Phase 1: Validate boundaries, locks, proxy markers, conflicts, AND stage every edit/delete
    // before committing ANY change.
    for (client, path, mut notes) in resolved_targets {
        let norm = normalize_for_lock(&path);
        if locked_paths.insert(norm.clone()) {
            _locks.push(
                lock_target_path(cli_home.as_deref(), &scope, &path)
                    .map_err(|e| format!("{}: {e}", client.as_str()))?,
            );
        }
        let shared = path_counts.get(&norm).copied().unwrap_or(0) > 1;
        let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
        if shared && handled_shared.contains(&norm) {
            staged.push(StagedPlan {
                client,
                path,
                spec,
                outcome: EditOutcome::AlreadyDisconnected,
                notes,
                original_bytes: None,
                original_mode: None,
                original_creation_state: None,
                action: StagedAction::NoOp,
            });
            continue;
        }
        let existing = read_existing_utf8(&scope, &path)?;
        let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
        let original_creation_state = read_creation_state(cli_home.as_deref(), &scope, &path);
        let keep_empty = keep_empty_container_for(client, &scope);
        let plan = match plan_disconnect(
            &spec,
            existing.as_ref().map(|(s, _)| s.as_str()),
            keep_empty,
        ) {
            Ok(plan) => plan,
            Err(err) if shared && client_arg == ClientArg::All => {
                let sibling = if client == ClientKind::Openwork {
                    ClientKind::Opencode
                } else {
                    ClientKind::Openwork
                };
                let sibling_spec = ServerSpec::new(sibling, binary.clone(), home_arg.as_deref());
                if matches!(
                    inspect_entry(&sibling_spec, existing.as_ref().map(|(s, _)| s.as_str())),
                    Ok((
                        EntryState::ManagedExact | EntryState::ManagedUpdateable { .. },
                        _
                    ))
                ) {
                    staged.push(StagedPlan {
                        client,
                        path,
                        spec,
                        outcome: EditOutcome::AlreadyDisconnected,
                        notes,
                        original_bytes: existing.map(|(_, b)| b),
                        original_mode,
                        original_creation_state,
                        action: StagedAction::NoOp,
                    });
                    continue;
                }
                return Err(err);
            }
            Err(err) => return Err(err),
        };
        notes.extend(plan.notes);

        let action = if let Some(next_text) = plan.next_content {
            if let Some(marker) = detect_proxy_marker(&scope, &path)? {
                return Err(proxy_conflict_message(client, &path, &marker));
            }
            if shared {
                handled_shared.insert(norm);
            }
            // Delete the file ONLY if we created it AND the user made zero subsequent edits
            // AND removing our entry leaves no user content or comments.
            let should_delete_created_file = original_creation_state.as_ref().is_some_and(|st| {
                st.created
                    && existing
                        .as_ref()
                        .is_some_and(|(_, b)| sha256_hex(b) == st.installed_sha256)
            }) && has_no_user_content(client, &next_text);

            if should_delete_created_file {
                let target = match stage_delete_check(&path) {
                    Ok(t) => t,
                    Err(e) => {
                        return Err(emit_stage_failure(
                            &batch_ctx,
                            client,
                            &path,
                            format_path_err(client, &path, e),
                            &[],
                        ));
                    }
                };
                StagedAction::DeleteFile { target }
            } else {
                let written_bytes = next_text.into_bytes();
                let (tmp, target) = match crate::paths::prepare_write(&path, &written_bytes, None) {
                    Ok(pair) => pair,
                    Err(e) => {
                        return Err(emit_stage_failure(
                            &batch_ctx,
                            client,
                            &path,
                            format_path_err(client, &path, e),
                            &[],
                        ));
                    }
                };
                StagedAction::Write {
                    tmp,
                    target,
                    written_bytes,
                    next_creation_state: None,
                }
            }
        } else {
            StagedAction::NoOp
        };

        staged.push(StagedPlan {
            client,
            path,
            spec,
            outcome: plan.outcome,
            notes,
            original_bytes: existing.map(|(_, b)| b),
            original_mode,
            original_creation_state,
            action,
        });
    }

    // Phase 2: Commit staged operations with safe rollback & structured partial-failure reporting.
    let results = commit_staged_plans(
        staged,
        false,
        &scope,
        cli_home.as_deref(),
        scope_flags.json,
        &recovery,
        |_| Ok(()),
    )?;

    let mut all_results = results;
    all_results.extend(skipped);

    let report = json!({
        "action": "disconnect",
        "scope": scope.label(),
        "clients": all_results,
    });
    if scope_flags.json {
        println!("{report}");
    } else {
        print!("{}", format_action_human(&report, false));
    }
    Ok(())
}

fn persist_staged(tmp: tempfile::NamedTempFile, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut tmp = tmp;
        let mut attempt = 0usize;
        loop {
            match tmp.persist(target) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    let err = crate::paths::strip_temp_path(&e.error);
                    let transient = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32));
                    let readonly = fs::metadata(target).is_ok_and(|m| m.permissions().readonly());
                    if attempt < 15 && transient && !readonly {
                        tmp = e.file;
                        let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                        std::thread::sleep(Duration::from_millis(delay_ms));
                        attempt += 1;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        tmp.persist(target)
            .map(|_| ())
            .map_err(|e| crate::paths::strip_temp_path(&e.error))
    }
}

fn commit_staged_plans<F>(
    plans: Vec<StagedPlan>,
    is_connect: bool,
    scope: &Scope,
    cli_home: Option<&Path>,
    json_output: bool,
    recovery_commands: &[String],
    mut before_commit: F,
) -> Result<Vec<Value>, String>
where
    F: FnMut(ClientKind) -> Result<(), String>,
{
    let mut committed: Vec<CommittedOp> = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    let mut iter = plans.into_iter();

    while let Some(plan) = iter.next() {
        let commit_res: Result<bool, String> = (|| match plan.action {
            StagedAction::NoOp => Ok(false),
            StagedAction::Write {
                tmp,
                target,
                written_bytes,
                next_creation_state,
            } => {
                ensure_within_boundary(scope, &plan.path)?;
                before_commit(plan.client)?;
                persist_staged(tmp, &target)
                    .map_err(|e| format_path_err(plan.client, &plan.path, e))?;
                if is_connect {
                    if let Some(st) = &next_creation_state {
                        write_creation_state(cli_home, scope, &plan.path, st);
                    } else {
                        remove_creation_state(cli_home, scope, &plan.path);
                    }
                } else {
                    remove_creation_state(cli_home, scope, &plan.path);
                }
                committed.push(CommittedOp {
                    client: plan.client,
                    path: plan.path.clone(),
                    spec: plan.spec.clone(),
                    is_connect,
                    original_bytes: plan.original_bytes,
                    original_mode: plan.original_mode,
                    original_creation_state: plan.original_creation_state,
                    written_bytes: Some(written_bytes),
                });
                Ok(false)
            }
            StagedAction::DeleteFile { target } => {
                ensure_within_boundary(scope, &plan.path)?;
                before_commit(plan.client)?;
                fs::remove_file(&target)
                    .map_err(|e| format_path_err(plan.client, &plan.path, e))?;
                remove_creation_state(cli_home, scope, &plan.path);
                committed.push(CommittedOp {
                    client: plan.client,
                    path: plan.path.clone(),
                    spec: plan.spec.clone(),
                    is_connect,
                    original_bytes: plan.original_bytes,
                    original_mode: plan.original_mode,
                    original_creation_state: plan.original_creation_state,
                    written_bytes: None,
                });
                Ok(true)
            }
        })();

        match commit_res {
            Ok(file_removed) => {
                if is_connect {
                    results.push(json!({
                        "client": plan.client.as_str(),
                        "display_name": plan.client.display_name(),
                        "path": plan.path.display().to_string(),
                        "format": plan.client.format_label(),
                        "status": plan.outcome,
                        "command": plan.spec.binary,
                        "args": plan.spec.args,
                        "approval_note": plan.client.approval_note(),
                        "notes": plan.notes,
                    }));
                } else {
                    results.push(json!({
                        "client": plan.client.as_str(),
                        "display_name": plan.client.display_name(),
                        "path": plan.path.display().to_string(),
                        "status": plan.outcome,
                        "file_removed": file_removed,
                        "notes": plan.notes,
                    }));
                }
            }
            Err(err) => {
                let not_attempted: Vec<Value> = iter
                    .map(|p| {
                        json!({
                            "client": p.client.as_str(),
                            "path": p.path.display().to_string(),
                        })
                    })
                    .collect();
                let (rolled_back, remaining_committed) =
                    rollback_committed(committed, scope, cli_home);
                let report = BatchFailureReport {
                    action: if is_connect {
                        "connect".to_owned()
                    } else {
                        "disconnect".to_owned()
                    },
                    scope: scope.label().to_owned(),
                    phase: "commit".to_owned(),
                    failed_client: plan.client.as_str().to_owned(),
                    failed_path: plan.path.display().to_string(),
                    error: err,
                    rolled_back,
                    remaining_committed,
                    not_attempted,
                    recovery_commands: recovery_commands.to_vec(),
                };
                if json_output {
                    println!("{}", serde_json::to_value(&report).expect("serializable"));
                }
                return Err(format_batch_failure_human(&report));
            }
        }
    }

    Ok(results)
}

fn rollback_committed(
    committed: Vec<CommittedOp>,
    scope: &Scope,
    cli_home: Option<&Path>,
) -> (Vec<RollbackRecord>, Vec<RollbackRecord>) {
    let mut rolled_back = Vec::new();
    let mut remaining = Vec::new();

    for op in committed.into_iter().rev() {
        if let Err(err) = ensure_within_boundary(scope, &op.path) {
            remaining.push(RollbackRecord {
                client: op.client.as_str().to_owned(),
                path: op.path.display().to_string(),
                status: "rollback_blocked_boundary".to_owned(),
                detail: err,
            });
            continue;
        }

        let restore_state =
            |cli_home: Option<&Path>, scope: &Scope, path: &Path, st: &Option<CreationState>| {
                if let Some(s) = st {
                    write_creation_state(cli_home, scope, path, s);
                } else {
                    remove_creation_state(cli_home, scope, path);
                }
            };

        match (&op.written_bytes, &op.original_bytes) {
            // We wrote `written` to disk.
            (Some(written), orig_opt) => {
                let current = fs::read(&op.path).ok();
                if current.as_deref() == Some(written.as_slice()) {
                    // Disk matches exactly what we just wrote -> safe exact rollback.
                    let rb_res = match orig_opt {
                        Some(orig) => {
                            crate::paths::write_atomic(&op.path, orig, false, op.original_mode)
                        }
                        None => fs::remove_file(&op.path),
                    };
                    match rb_res {
                        Ok(()) => {
                            restore_state(cli_home, scope, &op.path, &op.original_creation_state);
                            rolled_back.push(RollbackRecord {
                                client: op.client.as_str().to_owned(),
                                path: op.path.display().to_string(),
                                status: "rolled_back".to_owned(),
                                detail: if orig_opt.is_some() {
                                    "restored exact pre-operation bytes and permissions".to_owned()
                                } else {
                                    "removed newly created file".to_owned()
                                },
                            });
                        }
                        Err(e) => {
                            remaining.push(RollbackRecord {
                                client: op.client.as_str().to_owned(),
                                path: op.path.display().to_string(),
                                status: "rollback_failed".to_owned(),
                                detail: format!("failed to roll back: {e}"),
                            });
                        }
                    }
                } else if op.is_connect
                    && let Some(cur_bytes) = current
                    && let Ok(cur_text) = String::from_utf8(cur_bytes)
                {
                    // File changed concurrently after commit: NEVER overwrite user edits!
                    // Attempt surgical removal of ONLY our entry so user's new edits survive.
                    let keep_empty = keep_empty_container_for(op.client, scope);
                    match plan_disconnect(&op.spec, Some(&cur_text), keep_empty) {
                        Ok(plan) if plan.next_content.is_some() => {
                            let next = plan.next_content.unwrap();
                            match crate::paths::write_atomic(&op.path, next.as_bytes(), false, None)
                            {
                                Ok(()) => {
                                    remove_creation_state(cli_home, scope, &op.path);
                                    rolled_back.push(RollbackRecord {
                                        client: op.client.as_str().to_owned(),
                                        path: op.path.display().to_string(),
                                        status: "rolled_back_preserving_user_edit".to_owned(),
                                        detail: "removed only managed entry while preserving concurrent user edits".to_owned(),
                                    });
                                }
                                Err(e) => {
                                    remaining.push(RollbackRecord {
                                        client: op.client.as_str().to_owned(),
                                        path: op.path.display().to_string(),
                                        status: "rollback_failed".to_owned(),
                                        detail: format!(
                                            "file changed concurrently and surgical rollback failed: {e}"
                                        ),
                                    });
                                }
                            }
                        }
                        _ => {
                            remaining.push(RollbackRecord {
                                client: op.client.as_str().to_owned(),
                                path: op.path.display().to_string(),
                                status: "skipped_user_modified".to_owned(),
                                detail: "file changed concurrently after commit; skipped rollback to preserve user edits".to_owned(),
                            });
                        }
                    }
                } else {
                    remaining.push(RollbackRecord {
                        client: op.client.as_str().to_owned(),
                        path: op.path.display().to_string(),
                        status: "skipped_user_modified".to_owned(),
                        detail: "file changed concurrently after commit; skipped rollback to preserve user edits".to_owned(),
                    });
                }
            }
            // We deleted a newly created file; restore it only if path is still absent.
            (None, Some(orig)) => {
                if op.path.symlink_metadata().is_err() {
                    match crate::paths::write_atomic(&op.path, orig, true, op.original_mode) {
                        Ok(()) => {
                            restore_state(cli_home, scope, &op.path, &op.original_creation_state);
                            rolled_back.push(RollbackRecord {
                                client: op.client.as_str().to_owned(),
                                path: op.path.display().to_string(),
                                status: "rolled_back".to_owned(),
                                detail: "restored deleted file".to_owned(),
                            });
                        }
                        Err(e) => {
                            remaining.push(RollbackRecord {
                                client: op.client.as_str().to_owned(),
                                path: op.path.display().to_string(),
                                status: "rollback_failed".to_owned(),
                                detail: format!("failed to restore deleted file: {e}"),
                            });
                        }
                    }
                } else {
                    remaining.push(RollbackRecord {
                        client: op.client.as_str().to_owned(),
                        path: op.path.display().to_string(),
                        status: "skipped_user_modified".to_owned(),
                        detail: "file was recreated concurrently; skipped rollback to preserve user edits".to_owned(),
                    });
                }
            }
            (None, None) => {}
        }
    }

    (rolled_back, remaining)
}

fn format_batch_failure_human(report: &BatchFailureReport) -> String {
    let mut out = format!(
        "{} failed on {} ({}): {}",
        report.action, report.failed_client, report.failed_path, report.error
    );
    if !report.rolled_back.is_empty() {
        out.push_str("\nRolled back:");
        for r in &report.rolled_back {
            out.push_str(&format!(
                "\n  - {} ({}): {} — {}",
                r.client, r.path, r.status, r.detail
            ));
        }
    }
    if !report.remaining_committed.is_empty() {
        out.push_str("\nStill committed (could not safely roll back):");
        for r in &report.remaining_committed {
            out.push_str(&format!(
                "\n  - {} ({}): {} — {}",
                r.client, r.path, r.status, r.detail
            ));
        }
    }
    if !report.not_attempted.is_empty() {
        out.push_str("\nNot attempted:");
        for item in &report.not_attempted {
            out.push_str(&format!(
                "\n  - {} ({})",
                item["client"].as_str().unwrap_or("?"),
                item["path"].as_str().unwrap_or("?"),
            ));
        }
    }
    if !report.recovery_commands.is_empty() {
        out.push_str("\nRecovery:");
        for cmd in &report.recovery_commands {
            out.push_str(&format!("\n  {cmd}"));
        }
    }
    out
}

fn run_status(
    client_arg: ClientArg,
    scope_flags: ScopeFlags,
    cli_home: Option<PathBuf>,
) -> Result<(), String> {
    let (scope, home_arg, defaulted_project) =
        resolve_scope(&scope_flags, cli_home.as_deref(), true)?;
    let binary = resolve_binary(scope_flags.binary.as_deref(), false)?;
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
                if let Err(err) = ensure_within_boundary(&scope, &path) {
                    if client_arg != ClientArg::All {
                        return Err(err);
                    }
                    items.push(json!({
                        "client": client.as_str(),
                        "display_name": client.display_name(),
                        "path": path.display().to_string(),
                        "connected": false,
                        "status": "boundary_error",
                        "error": err,
                    }));
                    continue;
                }
                let proxy = detect_proxy_marker(&scope, &path)?;
                let read_res = read_existing_utf8(&scope, &path);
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
                        match inspect_entry(&spec, existing.as_ref().map(|(s, _)| s.as_str())) {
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
    if let Some(clients) = report["clients"].as_array() {
        for item in clients {
            let name = item["client"].as_str().unwrap_or("?");
            let status = item["status"].as_str().unwrap_or("?");
            let path = item["path"].as_str().unwrap_or("-");
            let mark = match status {
                "connected" => "✓",
                "connected_outdated" | "conflict" | "error" | "invalid_config"
                | "boundary_error" => "!",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn build_stage_for_test(
        client: ClientKind,
        path: PathBuf,
        binary: &str,
        scope: &Scope,
        cli_home: Option<&Path>,
    ) -> StagedPlan {
        let existing = read_existing_utf8(scope, &path).unwrap();
        let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
        let original_creation_state = read_creation_state(cli_home, scope, &path);
        let spec = ServerSpec::new(client, binary.to_owned(), cli_home);
        let plan = plan_connect(&spec, existing.as_ref().map(|(s, _)| s.as_str())).unwrap();
        let written_bytes = plan.next_content.unwrap().into_bytes();
        let next_creation_state = existing.is_none().then(|| CreationState {
            created: true,
            installed_sha256: sha256_hex(&written_bytes),
        });
        let (tmp, target) = crate::paths::prepare_write(&path, &written_bytes, None).unwrap();
        StagedPlan {
            client,
            path,
            spec,
            outcome: plan.outcome,
            notes: Vec::new(),
            original_bytes: existing.map(|(_, b)| b),
            original_mode,
            original_creation_state,
            action: StagedAction::Write {
                tmp,
                target,
                written_bytes,
                next_creation_state,
            },
        }
    }

    #[test]
    fn mid_commit_failure_rolls_back_cleanly_and_preserves_concurrent_user_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";

        // 1. Pre-existing claude file (will be rolled back to exact original bytes).
        let claude_path = root.join(".claude.json");
        let orig_claude = "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {}\n}\n";
        fs::write(&claude_path, orig_claude).unwrap();

        // 2. Pre-existing gemini file that gets a concurrent user edit right before failure.
        let gemini_path = root.join(".gemini").join("settings.json");
        fs::create_dir_all(gemini_path.parent().unwrap()).unwrap();
        fs::write(&gemini_path, "{\n  \"theme\": \"light\"\n}\n").unwrap();

        // 3. Brand-new cursor file (will fail at commit time).
        let cursor_path = root.join(".cursor").join("mcp.json");

        let plans = vec![
            build_stage_for_test(
                ClientKind::Claude,
                claude_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
            build_stage_for_test(
                ClientKind::Gemini,
                gemini_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
            build_stage_for_test(
                ClientKind::Cursor,
                cursor_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
        ];
        let recovery = build_recovery_commands(true, ClientArg::All, &scope, Some(&root), None);
        let gemini_for_hook = gemini_path.clone();

        let err = commit_staged_plans(
            plans,
            true,
            &scope,
            Some(&root),
            false,
            &recovery,
            move |c| {
                if c == ClientKind::Cursor {
                    // Simulate a user concurrently editing gemini/settings.json after gemini committed.
                    let cur = fs::read_to_string(&gemini_for_hook).unwrap();
                    let edited = cur.replace("\"theme\": \"light\"", "\"theme\": \"solarized\"");
                    fs::write(&gemini_for_hook, edited).unwrap();
                    return Err("injected commit failure on cursor".to_owned());
                }
                Ok(())
            },
        )
        .unwrap_err();

        assert!(err.contains("injected commit failure on cursor"), "{err}");
        assert!(err.contains("Rolled back:"), "{err}");
        assert!(err.contains("Recovery:"), "{err}");

        // Claude restored byte-for-byte to original!
        assert_eq!(fs::read_to_string(&claude_path).unwrap(), orig_claude);

        // Gemini kept the user's concurrent edit ("solarized") while surgically removing magpie-rust!
        let gemini_after = fs::read_to_string(&gemini_path).unwrap();
        assert!(gemini_after.contains("\"solarized\""), "{gemini_after}");
        assert!(!gemini_after.contains("magpie-rust"), "{gemini_after}");

        // Cursor was never committed!
        assert!(!cursor_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn mid_commit_unsafe_rollback_reports_partial_manifest_and_recovery() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";

        let claude_path = root.join(".claude.json");
        let cursor_path = root.join(".cursor").join("mcp.json");
        let plans = vec![
            build_stage_for_test(
                ClientKind::Claude,
                claude_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
            build_stage_for_test(
                ClientKind::Cursor,
                cursor_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
        ];
        let recovery = build_recovery_commands(true, ClientArg::All, &scope, Some(&root), None);
        let root_for_hook = root.clone();

        let err = commit_staged_plans(
            plans,
            true,
            &scope,
            Some(&root),
            false,
            &recovery,
            move |c| {
                if c == ClientKind::Cursor {
                    // Make root read-only so unlinking newly created .claude.json fails during rollback.
                    fs::set_permissions(&root_for_hook, fs::Permissions::from_mode(0o555)).unwrap();
                    return Err("injected commit failure on cursor".to_owned());
                }
                Ok(())
            },
        )
        .unwrap_err();

        let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o755));

        assert!(
            err.contains("Still committed (could not safely roll back):"),
            "{err}"
        );
        assert!(err.contains("claude"), "{err}");
        assert!(err.contains("Recovery:"), "{err}");
        assert!(err.contains("mcp-client status all"), "{err}");
    }
}
