//! Conflict-safe, reversible MCP client registration (`magpie-rust mcp-client`).
//!
//! Manages only the dedicated `"magpie-rust"` MCP server entry in:
//! OpenWork workspaces, OpenCode, Claude Code, Codex, Gemini CLI, and Cursor.
//!
//! Key guarantees:
//! - Never writes to real global user config by default (requires `--project`, `--home`, or explicit `--global`).
//! - Normalizes `--home`, `--project`, and `--binary` to reliable absolute paths while preserving stable
//!   symlink entrypoints (such as Homebrew `bin/magpie-rust -> ../Cellar/...`).
//! - Enforces strict symlink/parent isolation boundaries for `--project` and `--home` across config files,
//!   proxy markers, lock files, and binding-state metadata.
//! - Preserves JSON(C) and TOML comments (outer and inner), trailing commas, unknown fields, user MCPs,
//!   original bytes, and Unix file modes.
//! - Rejects UTF-8 BOM OpenWork workspace configs (upstream OpenWork v0.18.83 marks them invalid) with lossless fix steps.
//! - Stages all batch (`all`) writes before committing any file (cleaning empty dirs on stage failure),
//!   with safe rollback distinguishing first-time adds vs updates to existing bindings and preserving concurrent user edits.
//! - Distinguishes newly created files from pre-existing/user-modified files on `disconnect`.
//! - Protects existing `src/clients.rs` HTTP proxy markers (`.magpie-rust.json`) from corruption.
//! - Never auto-approves tools in any client.

pub(crate) mod deskdive;
pub(crate) mod formats;
pub(crate) mod jsonc;

use std::{
    env,
    ffi::OsStr,
    fs, io,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use clap::{Args, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use self::formats::{
    ClientKind, EditOutcome, EntryState, PathResolution, Scope, ServerSpec, VerifiedOrigin,
    existing_container_flags, has_no_user_content, inspect_entry, inspect_entry_for_disconnect,
    keep_empty_container_for, opencode_dot_opencode_candidates, plan_connect, plan_disconnect,
    resolve_target_path, restore_updated_entry,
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
    /// Inspect client registration and visible servers offline. This does not test connections.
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

/// Canonicalizes the parent directory of `path` while preserving the leaf filename/symlink
/// (for example, keeping Homebrew's stable `/opt/homebrew/bin/magpie-rust` symlink instead
/// of dereferencing it to a volatile `Cellar/magpie-rust/<version>/bin/magpie-rust` path).
fn absolutize_preserving_leaf_symlink(path: &Path) -> Result<PathBuf, String> {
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
    let Some(name) = lexical.file_name().map(|n| n.to_os_string()) else {
        return absolutize_path(&lexical);
    };
    let Some(parent) = lexical.parent() else {
        return Ok(lexical);
    };
    let abs_parent = absolutize_path(parent)?;
    Ok(abs_parent.join(name))
}

fn find_in_path(name: &Path) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        if candidate.extension().is_none() {
            let with_exe = candidate.with_extension("exe");
            if with_exe.is_file() {
                return Some(with_exe);
            }
        }
    }
    None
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

/// Validates a base path from environment variables (`XDG_CONFIG_HOME`, `HOME`,
/// `APPDATA`, `USERPROFILE`, or `MAGPIE_RUST_CONFIG` parent) used to anchor
/// Magpie-Rust's persistent user state directory.
fn validate_state_base_path(label: &str, path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err(format!("refusing empty {label} path"));
    }
    if !path.is_absolute() {
        return Err(format!(
            "refusing unsafe {label} path `{}`: must be an absolute path",
            path.display()
        ));
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!(
            "refusing unsafe {label} path `{}`: must not contain `..`",
            path.display()
        ));
    }
    ensure_existing_dir_or_missing(path, label)
}

fn ensure_existing_dir_or_missing(path: &Path, label: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(_) => match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => Ok(()),
            Ok(_) => Err(format!(
                "refusing non-directory at {label} {}",
                path.display()
            )),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(format!(
                "refusing dangling symlink at {label} {}",
                path.display()
            )),
            Err(e) => Err(format!("cannot inspect {label} {}: {e}", path.display())),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot inspect {label} {}: {e}", path.display())),
    }
}

fn ensure_non_symlink_dir_or_missing(path: &Path, label: &str) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!("refusing symlink at {label} {}", path.display()));
            }
            if !meta.is_dir() {
                return Err(format!(
                    "refusing non-directory at {label} {}",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("cannot inspect {label} {}: {e}", path.display())),
    }
}

fn ensure_safe_state_dir(scope: &Scope, state_dir: &Path) -> Result<(), String> {
    if let Scope::IsolatedHome(_) = scope {
        ensure_within_boundary(scope, &state_dir.join("probe.lock"))?;
    }
    if let Some(app_dir) = state_dir.parent() {
        if let Some(base_dir) = app_dir.parent()
            && app_dir.file_name() == Some(OsStr::new("magpie-rust"))
        {
            ensure_existing_dir_or_missing(base_dir, "Magpie-Rust user config directory")?;
            ensure_non_symlink_dir_or_missing(app_dir, "Magpie-Rust state directory")?;
        } else {
            ensure_existing_dir_or_missing(app_dir, "Magpie-Rust state parent directory")?;
        }
    }
    ensure_non_symlink_dir_or_missing(state_dir, "Magpie-Rust lock directory")?;
    Ok(())
}

fn ensure_state_dir_created(scope: &Scope, state_dir: &Path) -> Result<(), String> {
    ensure_safe_state_dir(scope, state_dir)?;
    let existed = state_dir.symlink_metadata().is_ok();
    fs::create_dir_all(state_dir).map_err(|e| {
        format!(
            "failed to create metadata directory {}: {e}",
            state_dir.display()
        )
    })?;
    ensure_safe_state_dir(scope, state_dir)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(state_dir, fs::Permissions::from_mode(0o700)).map_err(|e| {
            format!(
                "failed to set permissions on metadata directory {}: {e}",
                state_dir.display()
            )
        })?;
    }
    #[cfg(not(unix))]
    let _ = existed;
    Ok(())
}

/// Validates a Magpie-Rust metadata file (lock file or binding-state file):
/// - All parent directories must obey any isolated `--home` boundary and Magpie-Rust's own
///   state/lock directories must never be symlinks or non-directories.
/// - The metadata file itself MUST NEVER be a symlink or non-regular file.
fn ensure_safe_metadata_file(scope: &Scope, meta_path: &Path) -> Result<(), String> {
    if let Scope::IsolatedHome(_) = scope {
        ensure_within_boundary(scope, meta_path)?;
    }
    if let Some(dir) = meta_path.parent() {
        ensure_safe_state_dir(scope, dir)?;
    }
    match fs::symlink_metadata(meta_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing symlink at Magpie-Rust metadata path {}",
                    meta_path.display()
                ));
            }
            if !meta.is_file() {
                return Err(format!(
                    "refusing non-file at Magpie-Rust metadata path {}",
                    meta_path.display()
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "cannot inspect Magpie-Rust metadata path {}: {e}",
            meta_path.display()
        )),
    }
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

fn is_executable_busy(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::ExecutableFileBusy || err.raw_os_error() == Some(26)
}

fn probe_binary_mcp_serve(bin: &Path) -> io::Result<bool> {
    let mut attempt = 0usize;
    let mut child = loop {
        match Command::new(bin)
            .args(["mcp", "serve", "--help"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => break child,
            Err(err) if is_executable_busy(&err) && attempt < 25 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(err) => return Err(err),
        }
    };
    let deadline = Instant::now() + Duration::from_secs(10);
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

/// Resolves the target executable to a stable absolute path.
/// Preserves verified symlink entrypoints (such as Homebrew `bin/magpie-rust -> ../Cellar/...`)
/// so upgrading a package manager symlink does not break client MCP configs.
pub(crate) fn resolve_binary(
    explicit: Option<&Path>,
    verify_for_connect: bool,
) -> Result<String, String> {
    let abs = match explicit {
        Some(p) => {
            let stable = absolutize_preserving_leaf_symlink(p)?;
            if verify_for_connect {
                verify_explicit_binary(&stable)?;
            }
            stable
        }
        None => {
            let exe = env::current_exe()
                .map_err(|e| format!("failed to resolve current magpie-rust executable: {e}"))?;
            let canon_exe = fs::canonicalize(&exe).ok();
            let stable_from_argv0 = env::args_os().next().and_then(|arg0| {
                let p = PathBuf::from(arg0);
                let has_sep = p.components().count() > 1;
                let candidate = if has_sep {
                    absolutize_preserving_leaf_symlink(&p).ok()?
                } else {
                    let found = find_in_path(&p)?;
                    absolutize_preserving_leaf_symlink(&found).ok()?
                };
                if let (Some(c_exe), Ok(c_cand)) = (&canon_exe, fs::canonicalize(&candidate))
                    && c_exe == &c_cand
                {
                    return Some(candidate);
                }
                None
            });
            match stable_from_argv0 {
                Some(stable) => stable,
                None => absolutize_path(&exe)?,
            }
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

fn resolve_user_project_state_dir(
    get: impl Fn(&str) -> Option<PathBuf>,
) -> Result<PathBuf, String> {
    let base = if let Some(xdg) = get("XDG_CONFIG_HOME") {
        validate_state_base_path("XDG_CONFIG_HOME", &xdg)?;
        xdg
    } else if let Some(home) = get("HOME") {
        validate_state_base_path("HOME", &home)?;
        let cfg = home.join(".config");
        ensure_existing_dir_or_missing(&cfg, "user config directory")?;
        cfg
    } else if cfg!(windows)
        && let Some(appdata) = get("APPDATA")
    {
        validate_state_base_path("APPDATA", &appdata)?;
        appdata
    } else if let Some(profile) = get("USERPROFILE") {
        validate_state_base_path("USERPROFILE", &profile)?;
        let cfg = profile.join(".config");
        ensure_existing_dir_or_missing(&cfg, "user config directory")?;
        cfg
    } else {
        return Err(
            "cannot resolve stable user state directory for project-scoped MCP bindings: set HOME or XDG_CONFIG_HOME (or APPDATA / USERPROFILE on Windows)"
                .to_owned(),
        );
    };
    Ok(base.join("magpie-rust").join("locks"))
}

fn state_dir_for(scope: &Scope) -> Result<PathBuf, String> {
    let lock_dir = match scope {
        Scope::IsolatedHome(h) => h.join(".config").join("magpie-rust").join("locks"),
        // Project-scoped locks and ownership records live in the current OS user's stable
        // state directory (independent of `--home` / `MAGPIE_RUST_CONFIG` and never in
        // `--project` or `$TMPDIR`) so switching `--home`, rebooting, or changing `TMPDIR`
        // preserves cross-command locking and verified project ownership.
        Scope::Project(_) => resolve_user_project_state_dir(|key| {
            env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })?,
        Scope::RealGlobal(real_home) => {
            if let Some(cfg) = crate::paths::config_path() {
                let parent = cfg.parent().unwrap_or(Path::new("."));
                validate_state_base_path("MAGPIE_RUST_CONFIG", parent)?;
                parent.join("locks")
            } else {
                validate_state_base_path("HOME", real_home)?;
                let base = real_home.join(".config");
                ensure_existing_dir_or_missing(&base, "user config directory")?;
                base.join("magpie-rust").join("locks")
            }
        }
    };
    ensure_safe_state_dir(scope, &lock_dir)?;
    Ok(lock_dir)
}

/// Opens a regular non-symlink lock file safely without ever following symlinks or
/// modifying permissions on any external file.
fn open_safe_lock_file(scope: &Scope, lock_path: &Path) -> Result<fs::File, String> {
    for _ in 0..4 {
        ensure_safe_metadata_file(scope, lock_path)?;
        match fs::symlink_metadata(lock_path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let mut opts = fs::OpenOptions::new();
                opts.create_new(true).read(true).write(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                match opts.open(lock_path) {
                    Ok(file) => return Ok(file),
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(err) => {
                        return Err(format!(
                            "failed to create lock file {}: {err}",
                            lock_path.display()
                        ));
                    }
                }
            }
            Ok(lstat_meta) => {
                if lstat_meta.file_type().is_symlink() || !lstat_meta.is_file() {
                    return Err(format!(
                        "refusing symlink or non-file lock path {}",
                        lock_path.display()
                    ));
                }
                let file = fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(lock_path)
                    .map_err(|e| {
                        format!("failed to open lock file {}: {e}", lock_path.display())
                    })?;
                let fd_meta = file.metadata().map_err(|e| {
                    format!("failed to inspect lock file {}: {e}", lock_path.display())
                })?;
                if !fd_meta.is_file() {
                    return Err(format!(
                        "refusing non-file lock descriptor {}",
                        lock_path.display()
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{MetadataExt, PermissionsExt};
                    if fd_meta.dev() != lstat_meta.dev() || fd_meta.ino() != lstat_meta.ino() {
                        return Err(format!(
                            "lock file {} changed concurrently during open",
                            lock_path.display()
                        ));
                    }
                    file.set_permissions(fs::Permissions::from_mode(0o600))
                        .map_err(|e| {
                            format!(
                                "failed to set permissions on lock file {}: {e}",
                                lock_path.display()
                            )
                        })?;
                }
                return Ok(file);
            }
            Err(e) => {
                return Err(format!(
                    "cannot inspect lock file {}: {e}",
                    lock_path.display()
                ));
            }
        }
    }
    Err(format!(
        "failed to safely open lock file {} after retries",
        lock_path.display()
    ))
}

fn lock_target_path(scope: &Scope, target_path: &Path) -> Result<FileLockGuard, String> {
    let lock_dir = state_dir_for(scope)?;
    let key = normalize_for_lock(target_path);
    let digest = sha256_hex(key.as_os_str().as_encoded_bytes());
    let lock_path = lock_dir.join(format!("mcp-client-{digest}.lock"));
    ensure_safe_metadata_file(scope, &lock_path)?;
    ensure_state_dir_created(scope, &lock_dir)?;
    let file = open_safe_lock_file(scope, &lock_path)?;
    fs2::FileExt::lock_exclusive(&file)
        .map_err(|e| format!("failed to acquire file lock {}: {e}", lock_path.display()))?;
    Ok(FileLockGuard { _file: file })
}

/// Secret-free binding metadata stored strictly in `state_dir_for` (never inside `--project`),
/// allowing `disconnect` to distinguish untouched newly created files from pre-existing or
/// user-modified files AND enabling verifiable migration across upgraded paths (e.g. Homebrew
/// Cellar replacements) without ever storing raw config contents or credentials.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct BindingState {
    created: bool,
    installed_sha256: String,
    #[serde(default)]
    registered_command: Option<String>,
    #[serde(default)]
    registered_args: Option<Vec<String>>,
    #[serde(default)]
    preserve_empty_container: bool,
    #[serde(default)]
    preserve_empty_parent_mcp: bool,
}

impl BindingState {
    fn verified_origin(&self) -> Option<VerifiedOrigin> {
        Some(VerifiedOrigin {
            command: self.registered_command.clone()?,
            args: self.registered_args.clone()?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindingStateSource {
    Primary,
    LegacyTmp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct LoadedBindingState {
    state: BindingState,
    source: BindingStateSource,
}

const MAX_METADATA_BYTES: u64 = 1024 * 1024;
const LEGACY_TMP_NOTE: &str = "Project ownership record is currently stored in the legacy temporary directory; run `connect` to migrate it to the stable user state directory (read-only commands do not modify disk).";

fn binding_state_digest(target_path: &Path) -> String {
    let key = normalize_for_lock(target_path);
    sha256_hex(key.as_os_str().as_encoded_bytes())
}

fn binding_state_path(scope: &Scope, target_path: &Path) -> Result<PathBuf, String> {
    let dir = state_dir_for(scope)?;
    let digest = binding_state_digest(target_path);
    Ok(dir.join(format!("mcp-created-{digest}.json")))
}

fn legacy_tmp_state_dir() -> PathBuf {
    env::temp_dir().join("magpie-rust-mcp-locks")
}

fn legacy_tmp_binding_state_path(target_path: &Path) -> PathBuf {
    let digest = binding_state_digest(target_path);
    legacy_tmp_state_dir().join(format!("mcp-created-{digest}.json"))
}

fn read_regular_metadata_bytes(
    path: &Path,
    label: &str,
    enforce_owner_and_perms: bool,
) -> Result<Option<Vec<u8>>, String> {
    let lstat_meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot inspect {label} {}: {e}", path.display())),
    };
    if lstat_meta.file_type().is_symlink() {
        return Err(format!("refusing symlink at {label} {}", path.display()));
    }
    if !lstat_meta.is_file() {
        return Err(format!("refusing non-file at {label} {}", path.display()));
    }
    #[cfg(unix)]
    if enforce_owner_and_perms {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        if lstat_meta.uid() != euid {
            return Err(format!(
                "refusing {label} {} owned by another user",
                path.display()
            ));
        }
        if (lstat_meta.mode() & 0o002) != 0 {
            return Err(format!(
                "refusing world-writable {label} {}",
                path.display()
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = enforce_owner_and_perms;

    let file = fs::File::open(path)
        .map_err(|e| format!("failed to read {label} {}: {e}", path.display()))?;
    let fd_meta = file
        .metadata()
        .map_err(|e| format!("failed to inspect {label} {}: {e}", path.display()))?;
    if !fd_meta.is_file() {
        return Err(format!(
            "refusing non-file descriptor at {label} {}",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fd_meta.dev() != lstat_meta.dev() || fd_meta.ino() != lstat_meta.ino() {
            return Err(format!(
                "{label} {} changed concurrently during read",
                path.display()
            ));
        }
        if enforce_owner_and_perms {
            let euid = unsafe { libc::geteuid() };
            if fd_meta.uid() != euid {
                return Err(format!(
                    "refusing {label} {} owned by another user",
                    path.display()
                ));
            }
            if (fd_meta.mode() & 0o002) != 0 {
                return Err(format!(
                    "refusing world-writable {label} {}",
                    path.display()
                ));
            }
        }
    }
    if fd_meta.len() > MAX_METADATA_BYTES {
        return Err(format!(
            "refusing oversized {label} {} ({} bytes)",
            path.display(),
            fd_meta.len()
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_METADATA_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("failed to read {label} {}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(format!("refusing oversized {label} {}", path.display()));
    }
    Ok(Some(bytes))
}

fn read_legacy_tmp_binding_state(target_path: &Path) -> Result<Option<BindingState>, String> {
    let legacy_dir = legacy_tmp_state_dir();
    let dir_meta = match fs::symlink_metadata(&legacy_dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "cannot inspect legacy Magpie-Rust metadata directory {}: {e}",
                legacy_dir.display()
            ));
        }
    };
    if dir_meta.file_type().is_symlink() {
        return Err(format!(
            "refusing symlink at legacy Magpie-Rust metadata directory {}",
            legacy_dir.display()
        ));
    }
    if !dir_meta.is_dir() {
        return Err(format!(
            "refusing non-directory at legacy Magpie-Rust metadata directory {}",
            legacy_dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        // On multi-user systems with a shared /tmp, ignore a legacy directory owned by
        // another user instead of trusting it or failing unrelated projects.
        if dir_meta.uid() != euid {
            return Ok(None);
        }
        if (dir_meta.mode() & 0o002) != 0 {
            return Err(format!(
                "refusing world-writable legacy Magpie-Rust metadata directory {}",
                legacy_dir.display()
            ));
        }
    }

    let legacy_path = legacy_tmp_binding_state_path(target_path);
    let Some(bytes) =
        read_regular_metadata_bytes(&legacy_path, "legacy Magpie-Rust metadata file", true)?
    else {
        return Ok(None);
    };
    let state = serde_json::from_slice::<BindingState>(&bytes).map_err(|e| {
        format!(
            "corrupt legacy Magpie-Rust metadata file {}: {e}",
            legacy_path.display()
        )
    })?;
    Ok(Some(state))
}

fn remove_legacy_tmp_binding_state(scope: &Scope, target_path: &Path) {
    if !matches!(scope, Scope::Project(_)) {
        return;
    }
    let legacy_dir = legacy_tmp_state_dir();
    let Ok(dir_meta) = fs::symlink_metadata(&legacy_dir) else {
        return;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        if dir_meta.uid() != euid || (dir_meta.mode() & 0o002) != 0 {
            return;
        }
    }
    let legacy_path = legacy_tmp_binding_state_path(target_path);
    let Ok(file_meta) = fs::symlink_metadata(&legacy_path) else {
        return;
    };
    if file_meta.file_type().is_symlink() || !file_meta.is_file() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let euid = unsafe { libc::geteuid() };
        if file_meta.uid() != euid || (file_meta.mode() & 0o002) != 0 {
            return;
        }
    }
    let _ = fs::remove_file(&legacy_path);
}

fn read_binding_state_with_source(
    scope: &Scope,
    target_path: &Path,
) -> Result<Option<LoadedBindingState>, String> {
    let path = binding_state_path(scope, target_path)?;
    ensure_safe_metadata_file(scope, &path)?;
    if let Some(bytes) = read_regular_metadata_bytes(&path, "Magpie-Rust metadata file", false)? {
        let state = serde_json::from_slice::<BindingState>(&bytes)
            .map_err(|e| format!("corrupt Magpie-Rust metadata file {}: {e}", path.display()))?;
        return Ok(Some(LoadedBindingState {
            state,
            source: BindingStateSource::Primary,
        }));
    }
    if matches!(scope, Scope::Project(_))
        && let Some(state) = read_legacy_tmp_binding_state(target_path)?
    {
        return Ok(Some(LoadedBindingState {
            state,
            source: BindingStateSource::LegacyTmp,
        }));
    }
    Ok(None)
}

#[cfg(test)]
fn read_binding_state(scope: &Scope, target_path: &Path) -> Result<Option<BindingState>, String> {
    Ok(read_binding_state_with_source(scope, target_path)?.map(|loaded| loaded.state))
}

fn write_binding_state(
    scope: &Scope,
    target_path: &Path,
    state: &BindingState,
) -> Result<(), String> {
    let path = binding_state_path(scope, target_path)?;
    ensure_safe_metadata_file(scope, &path)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    ensure_state_dir_created(scope, dir)?;
    let bytes = serde_json::to_vec(state).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| format!("{}: {}", path.display(), crate::paths::strip_temp_path(&e)))?;
    tmp.write_all(&bytes)
        .map_err(|e| format!("failed to write metadata {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("failed to set metadata permissions {}: {e}", path.display()))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("failed to sync metadata {}: {e}", path.display()))?;
    // Re-verify right before atomic rename so a concurrent symlink swap is rejected.
    ensure_safe_metadata_file(scope, &path)?;
    persist_staged(tmp, &path)
        .map_err(|e| format!("failed to persist metadata {}: {e}", path.display()))
}

fn remove_binding_state(scope: &Scope, target_path: &Path) -> Result<(), String> {
    let path = binding_state_path(scope, target_path)?;
    ensure_safe_metadata_file(scope, &path)?;
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("failed to remove metadata {}: {e}", path.display())),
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

#[derive(Clone, Debug, Serialize)]
struct BatchPathConflict {
    clients: Vec<String>,
    path: String,
    reason: String,
    resolutions: Vec<String>,
}

struct ClientPathConflict {
    reason: String,
    conflicting_clients: Vec<String>,
    resolution: String,
}

fn build_individual_connect_command(
    client: ClientKind,
    scope: &Scope,
    cli_home: Option<&Path>,
    explicit_binary: Option<&Path>,
) -> String {
    let mut parts = vec!["magpie-rust".to_owned()];
    if let Some(h) = cli_home {
        parts.push("--home".to_owned());
        parts.push(shell_quote(&h.display().to_string()));
    }
    parts.push("mcp-client".to_owned());
    parts.push("connect".to_owned());
    parts.push(client.as_str().to_owned());
    match scope {
        Scope::Project(p) => {
            parts.push("--project".to_owned());
            parts.push(shell_quote(&p.display().to_string()));
        }
        Scope::RealGlobal(_) => parts.push("--global".to_owned()),
        Scope::IsolatedHome(_) => {}
    }
    if let Some(b) = explicit_binary {
        parts.push("--binary".to_owned());
        parts.push(shell_quote(&b.display().to_string()));
    }
    parts.join(" ")
}

fn build_conflict_resolutions(
    first: ClientKind,
    second: ClientKind,
    scope: &Scope,
    cli_home: Option<&Path>,
    explicit_binary: Option<&Path>,
) -> Vec<String> {
    let cmd_first = build_individual_connect_command(first, scope, cli_home, explicit_binary);
    let cmd_second = build_individual_connect_command(second, scope, cli_home, explicit_binary);
    vec![
        format!("Connect '{}' individually: {cmd_first}", first.as_str()),
        format!("Connect '{}' individually: {cmd_second}", second.as_str()),
        "Connect non-conflicting project clients individually (`claude`, `codex`, `gemini`, `cursor`), or keep OpenWork and OpenCode in separate directories (or bind `opencode` under `--home <DIR>`).".to_owned(),
    ]
}

/// Guard single-client and batch `opencode --project <DIR>` operations when
/// `<DIR>/.opencode/opencode.json(c)` already exists:
/// - Upstream OpenWork v0.18.83 prioritizes root `opencode.json(c)` over `.opencode/opencode.json(c)`,
///   so creating root `opencode.json(c)` shadows the existing `.opencode` workspace config.
/// - Real OpenCode (verified on `opencode-ai@1.19.6`) loads and merges both root `opencode.json(c)`
///   and `.opencode/opencode.json(c)` with `.opencode/` overriding root on same-name servers, making
///   root writes ambiguous when `.opencode/opencode.json(c)` exists.
///
/// Only checks `.opencode/opencode.json(c)` (ignoring unrelated metadata such as `.opencode/openwork.json`)
/// and enforces `--project` symlink boundaries before inspecting `.opencode`.
fn detect_opencode_dot_config_conflict(
    client: ClientKind,
    scope: &Scope,
    target_path: &Path,
) -> Result<Option<String>, String> {
    let candidates = opencode_dot_opencode_candidates(client, scope);
    if candidates.is_empty() {
        return Ok(None);
    }
    let Scope::Project(project_dir) = scope else {
        return Ok(None);
    };
    let dot_dir = project_dir.join(".opencode");
    match fs::symlink_metadata(&dot_dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!("cannot inspect {}: {e}", dot_dir.display()));
        }
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                ensure_within_boundary(scope, &candidates[0])?;
            } else if !meta.is_dir() {
                return Ok(None);
            }
        }
    }

    let mut found = Vec::new();
    for candidate in &candidates {
        match fs::symlink_metadata(candidate) {
            Ok(_) => {
                ensure_within_boundary(scope, candidate)?;
                found.push(candidate.clone());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!("cannot inspect {}: {e}", candidate.display()));
            }
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    let found_list = found
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let root_exists = target_path.symlink_metadata().is_ok();
    let reason = if root_exists {
        format!(
            "found existing `.opencode` config ({found_list}) alongside root {}; writing to root {} shadows `.opencode/opencode.json(c)` in OpenWork v0.18.83 and creates ambiguous multi-file precedence in OpenCode (where `.opencode/opencode.json(c)` overrides root). Use `openwork --project <DIR>`, bind `opencode --home <DIR>`, or run `disconnect opencode --project <DIR>` to safely remove an existing managed root binding.",
            target_path.display(),
            target_path.display(),
        )
    } else {
        format!(
            "found existing `.opencode` config ({found_list}); refusing to create root {} because upstream OpenWork v0.18.83 prioritizes root `opencode.json(c)` over `.opencode/opencode.json(c)` (shadowing your `.opencode` config) and OpenCode merges both files with `.opencode/opencode.json(c)` taking precedence over root. Use `openwork --project <DIR>`, bind `opencode --home <DIR>`, or use a separate directory.",
            target_path.display(),
        )
    };
    Ok(Some(reason))
}

/// Shared batch path-conflict detector reused by both `preview` and `connect`.
/// Detects both identical target files (e.g. OpenWork + OpenCode sharing `opencode.jsonc`)
/// and OpenWork candidate-priority shadowing (OpenCode creating root `opencode.json(c)`
/// when OpenWork resolved to `.opencode/opencode.json(c)` in the same project directory).
fn detect_batch_path_conflicts(
    targets: &[(ClientKind, PathBuf)],
    scope: &Scope,
    cli_home: Option<&Path>,
    explicit_binary: Option<&Path>,
) -> (
    Vec<BatchPathConflict>,
    std::collections::BTreeMap<ClientKind, ClientPathConflict>,
) {
    let mut conflicts = Vec::new();
    let mut by_client: std::collections::BTreeMap<ClientKind, ClientPathConflict> =
        std::collections::BTreeMap::new();
    let mut seen: std::collections::BTreeMap<PathBuf, Vec<(ClientKind, PathBuf)>> =
        std::collections::BTreeMap::new();

    for (client, path) in targets {
        let norm = normalize_for_lock(path);
        seen.entry(norm).or_default().push((*client, path.clone()));
    }

    for group in seen.values() {
        if group.len() < 2 {
            continue;
        }
        let first = group[0].0;
        let second = group[1].0;
        let path = &group[0].1;
        let reason = format!(
            "cannot connect both '{}' and '{}' to the same file ({}) because they use different MCP layouts (flat `mcp.<name>` vs v2 `mcp.servers.<name>`). Connect either '{}' or '{}' individually.",
            first.as_str(),
            second.as_str(),
            path.display(),
            first.as_str(),
            second.as_str(),
        );
        let resolutions =
            build_conflict_resolutions(first, second, scope, cli_home, explicit_binary);
        let all_names: Vec<String> = group.iter().map(|(c, _)| c.as_str().to_owned()).collect();
        for (client, _) in group {
            let conflicting_clients: Vec<String> = group
                .iter()
                .filter(|(other, _)| other != client)
                .map(|(other, _)| other.as_str().to_owned())
                .collect();
            let resolution =
                build_individual_connect_command(*client, scope, cli_home, explicit_binary);
            by_client.insert(
                *client,
                ClientPathConflict {
                    reason: reason.clone(),
                    conflicting_clients,
                    resolution,
                },
            );
        }
        conflicts.push(BatchPathConflict {
            clients: all_names,
            path: path.display().to_string(),
            reason,
            resolutions,
        });
    }

    if let Scope::Project(project_dir) = scope
        && !by_client.contains_key(&ClientKind::Openwork)
        && !by_client.contains_key(&ClientKind::Opencode)
    {
        let ow = targets
            .iter()
            .find(|(c, _)| *c == ClientKind::Openwork)
            .map(|(_, p)| p);
        let oc = targets
            .iter()
            .find(|(c, _)| *c == ClientKind::Opencode)
            .map(|(_, p)| p);
        if let (Some(ow_path), Some(oc_path)) = (ow, oc) {
            let candidates = [
                normalize_for_lock(&project_dir.join("opencode.jsonc")),
                normalize_for_lock(&project_dir.join("opencode.json")),
                normalize_for_lock(&project_dir.join(".opencode").join("opencode.jsonc")),
                normalize_for_lock(&project_dir.join(".opencode").join("opencode.json")),
            ];
            let ow_norm = normalize_for_lock(ow_path);
            let oc_norm = normalize_for_lock(oc_path);
            let ow_rank = candidates.iter().position(|c| c == &ow_norm);
            let oc_rank = candidates.iter().position(|c| c == &oc_norm);
            if let (Some(ow_r), Some(oc_r)) = (ow_rank, oc_rank)
                && oc_r < ow_r
            {
                let reason = format!(
                    "cannot connect both 'openwork' ({}) and 'opencode' ({}) in the same project directory because upstream OpenWork prioritizes {} over {}, so creating OpenCode's v2 config would shadow OpenWork's flat workspace config (and OpenCode merges both files with `.opencode/` taking precedence over root). Connect 'openwork' individually, or bind 'opencode' under `--home <DIR>` or in a separate directory.",
                    ow_path.display(),
                    oc_path.display(),
                    oc_path.display(),
                    ow_path.display(),
                );
                let ow_cmd = build_individual_connect_command(
                    ClientKind::Openwork,
                    scope,
                    cli_home,
                    explicit_binary,
                );
                let resolutions = vec![
                    format!("Connect 'openwork' individually: {ow_cmd}"),
                    "Bind 'opencode' under `--home <DIR>` or in a separate project directory without `.opencode/opencode.json(c)` (single-client `connect opencode --project <DIR>` also refuses to shadow `.opencode/opencode.json(c)`).".to_owned(),
                    "Connect non-conflicting project clients individually (`claude`, `codex`, `gemini`, `cursor`).".to_owned(),
                ];
                by_client.insert(
                    ClientKind::Openwork,
                    ClientPathConflict {
                        reason: reason.clone(),
                        conflicting_clients: vec!["opencode".to_owned()],
                        resolution: ow_cmd,
                    },
                );
                by_client.insert(
                    ClientKind::Opencode,
                    ClientPathConflict {
                        reason: reason.clone(),
                        conflicting_clients: vec!["openwork".to_owned()],
                        resolution: "Bind `opencode` under `--home <DIR>` or use a separate directory without `.opencode/opencode.json(c)`.".to_owned(),
                    },
                );
                conflicts.push(BatchPathConflict {
                    clients: vec!["openwork".to_owned(), "opencode".to_owned()],
                    path: oc_path.display().to_string(),
                    reason,
                    resolutions,
                });
            }
        }
    }

    (conflicts, by_client)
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

    // First pass: resolve all target paths and check shared-file / shadowing batch conflicts
    // using the exact same detector that `connect` enforces (without touching disk).
    let mut resolved = Vec::new();
    let mut target_pairs = Vec::new();
    for client in clients {
        let resolution = resolve_target_path(client, &scope);
        match resolution {
            PathResolution::UnsupportedInScope { reason } => {
                if client_arg.is_single_openwork() {
                    return Err(reason);
                }
                resolved.push((client, Err(reason)));
            }
            PathResolution::Target { path, notes } => {
                if ensure_within_boundary(&scope, &path).is_ok() {
                    target_pairs.push((client, path.clone()));
                }
                resolved.push((client, Ok((path, notes))));
            }
        }
    }

    let (batch_conflicts, client_path_conflicts) = detect_batch_path_conflicts(
        &target_pairs,
        &scope,
        cli_home.as_deref(),
        scope_flags.binary.as_deref(),
    );

    let mut items = Vec::new();
    let mut any_client_blocked = !batch_conflicts.is_empty();
    for (client, res) in resolved {
        match res {
            Err(reason) => {
                items.push(json!({
                    "client": client.as_str(),
                    "status": "unsupported_in_scope",
                    "would_write": false,
                    "reason": reason,
                }));
            }
            Ok((path, mut notes)) => {
                let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
                if let Err(err) = ensure_within_boundary(&scope, &path) {
                    if client_arg != ClientArg::All {
                        return Err(err);
                    }
                    any_client_blocked = true;
                    items.push(json!({
                        "client": client.as_str(),
                        "display_name": client.display_name(),
                        "path": path.display().to_string(),
                        "status": "boundary_error",
                        "would_write": false,
                        "error": err,
                    }));
                    continue;
                }
                let dot_opencode_conflict =
                    match detect_opencode_dot_config_conflict(client, &scope, &path) {
                        Ok(conflict) => conflict,
                        Err(err) => {
                            if client_arg != ClientArg::All {
                                return Err(err);
                            }
                            any_client_blocked = true;
                            items.push(json!({
                                "client": client.as_str(),
                                "display_name": client.display_name(),
                                "path": path.display().to_string(),
                                "status": "boundary_error",
                                "would_write": false,
                                "error": err,
                            }));
                            continue;
                        }
                    };
                let loaded_binding = read_binding_state_with_source(&scope, &path)?;
                if loaded_binding
                    .as_ref()
                    .is_some_and(|b| b.source == BindingStateSource::LegacyTmp)
                {
                    notes.push(LEGACY_TMP_NOTE.to_owned());
                }
                let verified_origin = loaded_binding
                    .as_ref()
                    .and_then(|b| b.state.verified_origin());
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
                if let Some(conflict) = client_path_conflicts.get(&client) {
                    any_client_blocked = true;
                    entry["status"] = json!("conflict");
                    entry["would_write"] = json!(false);
                    entry["error"] = json!(conflict.reason);
                    entry["conflicting_clients"] = json!(conflict.conflicting_clients);
                    entry["resolution"] = json!(conflict.resolution);
                } else if let Some(reason) = dot_opencode_conflict {
                    any_client_blocked = true;
                    entry["status"] = json!("conflict");
                    entry["would_write"] = json!(false);
                    entry["error"] = json!(reason);
                } else if let Some(p) = &proxy {
                    any_client_blocked = true;
                    notes.push(proxy_conflict_message(client, &path, p));
                    entry["proxy_marker"] = serde_json::to_value(p).expect("serializable");
                    entry["status"] = json!("blocked_by_proxy_marker");
                    entry["would_write"] = json!(false);
                } else {
                    match plan_connect(
                        &spec,
                        existing.as_ref().map(|(s, _)| s.as_str()),
                        verified_origin.as_ref(),
                    ) {
                        Ok(plan) => {
                            notes.extend(plan.notes);
                            entry["status"] = json!(plan.outcome);
                            entry["would_write"] = json!(plan.next_content.is_some());
                            if let Some(next) = plan.next_content {
                                entry["preview_content"] = json!(next);
                            }
                        }
                        Err(err) => {
                            any_client_blocked = true;
                            let status = if err.contains("UTF-8 BOM") {
                                "invalid_config"
                            } else {
                                "conflict"
                            };
                            entry["status"] = json!(status);
                            entry["would_write"] = json!(false);
                            entry["error"] = json!(err);
                        }
                    }
                }
                entry["notes"] = json!(notes);
                items.push(entry);
            }
        }
    }

    let batch_executable = !any_client_blocked;
    if !batch_executable {
        // Because `connect all` validates every client before writing any file,
        // no file would be written by the batch command when any client is blocked.
        for item in &mut items {
            if item["would_write"] == json!(true) {
                item["would_write"] = json!(false);
                item["would_write_individually"] = json!(true);
                item["blocked_by_batch_conflict"] = json!(true);
                if let Some(client_name) = item["client"].as_str()
                    && let Some(kind) = ClientKind::ALL.iter().find(|c| c.as_str() == client_name)
                {
                    let cmd = build_individual_connect_command(
                        *kind,
                        &scope,
                        cli_home.as_deref(),
                        scope_flags.binary.as_deref(),
                    );
                    item["resolution"] = json!(cmd);
                    if let Some(notes_arr) = item["notes"].as_array_mut() {
                        notes_arr.push(json!(format!(
                            "Batch connect is blocked by another client's conflict; run `{cmd}` to connect this client individually."
                        )));
                    }
                }
            }
        }
    }

    let report = json!({
        "action": "preview",
        "scope": scope.label(),
        "defaulted_to_cwd_project": defaulted_project,
        "batch_executable": batch_executable,
        "batch_conflicts": batch_conflicts,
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
    MigrateBindingState {
        state: BindingState,
    },
    Write {
        tmp: tempfile::NamedTempFile,
        target: PathBuf,
        written_bytes: Vec<u8>,
        next_binding_state: Option<BindingState>,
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
    previous_spec: Option<ServerSpec>,
    notes: Vec<String>,
    original_bytes: Option<Vec<u8>>,
    original_mode: Option<u32>,
    original_binding_state: Option<BindingState>,
    original_binding_from_legacy: bool,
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
    outcome: EditOutcome,
    previous_spec: Option<ServerSpec>,
    original_bytes: Option<Vec<u8>>,
    original_mode: Option<u32>,
    post_commit_mode: Option<u32>,
    original_binding_state: Option<BindingState>,
    original_binding_from_legacy: bool,
    written_bytes: Option<Vec<u8>>,
    migrated_legacy_state_only: bool,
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
    // Sort deepest paths first and deduplicate so nested `.config/opencode` then `.config`
    // are both removed cleanly once staged temp files have been dropped.
    let mut sorted = dirs.to_vec();
    sorted.sort_by(|a, b| {
        b.components()
            .count()
            .cmp(&a.components().count())
            .then_with(|| b.cmp(a))
    });
    sorted.dedup();
    for dir in sorted {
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
    staged: Vec<StagedPlan>,
    created_dirs: &[PathBuf],
) -> String {
    // Drop staged NamedTempFiles FIRST so newly created parent directories are empty
    // and can be removed cleanly!
    drop(staged);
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

    // Reuse the shared batch path-conflict detector before acquiring locks or staging files.
    let target_pairs: Vec<(ClientKind, PathBuf)> = resolved_targets
        .iter()
        .map(|(c, p, _)| (*c, p.clone()))
        .collect();
    let (batch_conflicts, _) = detect_batch_path_conflicts(
        &target_pairs,
        &scope,
        cli_home.as_deref(),
        scope_flags.binary.as_deref(),
    );
    if let Some(conflict) = batch_conflicts.first() {
        return Err(conflict.reason.clone());
    }
    for (client, path, _) in &resolved_targets {
        if let Some(reason) = detect_opencode_dot_config_conflict(*client, &scope, path)? {
            return Err(format!("conflict in {} config: {reason}", client.as_str()));
        }
    }

    let mut staged = Vec::new();
    let mut _locks = Vec::new();
    let mut created_dirs = Vec::new();

    // Phase 1: Validate locks, metadata, proxy markers, conflicts, AND stage every
    // temp file before committing ANY target file. Any failure here leaves ZERO files or empty dirs.
    for (client, path, mut notes) in resolved_targets {
        match lock_target_path(&scope, &path) {
            Ok(guard) => _locks.push(guard),
            Err(e) => {
                return Err(emit_stage_failure(
                    &batch_ctx,
                    client,
                    &path,
                    e,
                    staged,
                    &created_dirs,
                ));
            }
        }
        if let Some(marker) = match detect_proxy_marker(&scope, &path) {
            Ok(m) => m,
            Err(e) => {
                drop(staged);
                cleanup_empty_dirs(&created_dirs);
                return Err(e);
            }
        } {
            drop(staged);
            cleanup_empty_dirs(&created_dirs);
            return Err(proxy_conflict_message(client, &path, &marker));
        }
        let loaded_binding = match read_binding_state_with_source(&scope, &path) {
            Ok(st) => st,
            Err(e) => {
                return Err(emit_stage_failure(
                    &batch_ctx,
                    client,
                    &path,
                    e,
                    staged,
                    &created_dirs,
                ));
            }
        };
        let original_binding_from_legacy = loaded_binding
            .as_ref()
            .is_some_and(|b| b.source == BindingStateSource::LegacyTmp);
        let original_binding_state = loaded_binding.map(|b| b.state);
        let verified_origin = original_binding_state
            .as_ref()
            .and_then(BindingState::verified_origin);
        let existing = match read_existing_utf8(&scope, &path) {
            Ok(ex) => ex,
            Err(e) => {
                drop(staged);
                cleanup_empty_dirs(&created_dirs);
                return Err(e);
            }
        };
        let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
        let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
        let plan = match plan_connect(
            &spec,
            existing.as_ref().map(|(s, _)| s.as_str()),
            verified_origin.as_ref(),
        ) {
            Ok(p) => p,
            Err(e) => {
                drop(staged);
                cleanup_empty_dirs(&created_dirs);
                return Err(e);
            }
        };
        notes.extend(plan.notes);

        let action = if let Some(content) = plan.next_content {
            let written_bytes = content.into_bytes();
            let created_flag = match (&existing, &original_binding_state) {
                (None, _) => true,
                (Some((_, orig_bytes)), Some(prev))
                    if prev.created && sha256_hex(orig_bytes) == prev.installed_sha256 =>
                {
                    true
                }
                _ => false,
            };
            let (preserve_empty_container, preserve_empty_parent_mcp) =
                if plan.outcome == EditOutcome::Added {
                    existing_container_flags(client, existing.as_ref().map(|(s, _)| s.as_str()))
                } else {
                    original_binding_state
                        .as_ref()
                        .map(|prev| {
                            (
                                prev.preserve_empty_container,
                                prev.preserve_empty_parent_mcp,
                            )
                        })
                        .unwrap_or((false, false))
                };
            let next_binding_state = Some(BindingState {
                created: created_flag,
                installed_sha256: sha256_hex(&written_bytes),
                registered_command: Some(spec.binary.clone()),
                registered_args: Some(spec.args.clone()),
                preserve_empty_container,
                preserve_empty_parent_mcp,
            });
            let new_dirs = collect_missing_ancestors(&path);
            let (tmp, target) = match crate::paths::prepare_write(&path, &written_bytes, None) {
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
                        staged,
                        &created_dirs,
                    ));
                }
            };
            StagedAction::Write {
                tmp,
                target,
                written_bytes,
                next_binding_state,
            }
        } else if original_binding_from_legacy && let Some(st) = original_binding_state.clone() {
            notes.push(
                "Migrated project ownership record from legacy temporary directory to the stable user state directory."
                    .to_owned(),
            );
            StagedAction::MigrateBindingState { state: st }
        } else {
            StagedAction::NoOp
        };

        staged.push(StagedPlan {
            client,
            path,
            spec,
            outcome: plan.outcome,
            previous_spec: plan.previous_spec,
            notes,
            original_bytes: existing.map(|(_, b)| b),
            original_mode,
            original_binding_state,
            original_binding_from_legacy,
            action,
        });
    }

    // Phase 2: Commit staged files with safe rollback & structured partial-failure reporting.
    let results = commit_staged_plans(staged, &batch_ctx, |_| Ok(()))?;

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

    // Phase 1: Validate boundaries, locks, metadata, proxy markers, conflicts, AND stage every
    // edit/delete before committing ANY change.
    for (client, path, mut notes) in resolved_targets {
        let norm = normalize_for_lock(&path);
        if locked_paths.insert(norm.clone()) {
            match lock_target_path(&scope, &path) {
                Ok(guard) => _locks.push(guard),
                Err(e) => {
                    return Err(emit_stage_failure(
                        &batch_ctx,
                        client,
                        &path,
                        e,
                        staged,
                        &[],
                    ));
                }
            }
        }
        let shared = path_counts.get(&norm).copied().unwrap_or(0) > 1;
        let spec = ServerSpec::new(client, binary.clone(), home_arg.as_deref());
        if shared && handled_shared.contains(&norm) {
            staged.push(StagedPlan {
                client,
                path,
                spec,
                outcome: EditOutcome::AlreadyDisconnected,
                previous_spec: None,
                notes,
                original_bytes: None,
                original_mode: None,
                original_binding_state: None,
                original_binding_from_legacy: false,
                action: StagedAction::NoOp,
            });
            continue;
        }
        let loaded_binding = match read_binding_state_with_source(&scope, &path) {
            Ok(st) => st,
            Err(e) => {
                return Err(emit_stage_failure(
                    &batch_ctx,
                    client,
                    &path,
                    e,
                    staged,
                    &[],
                ));
            }
        };
        let original_binding_from_legacy = loaded_binding
            .as_ref()
            .is_some_and(|b| b.source == BindingStateSource::LegacyTmp);
        let original_binding_state = loaded_binding.map(|b| b.state);
        let verified_origin = original_binding_state
            .as_ref()
            .and_then(BindingState::verified_origin);
        let existing = read_existing_utf8(&scope, &path)?;
        let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
        let keep_empty = keep_empty_container_for(client, &scope)
            || original_binding_state
                .as_ref()
                .is_some_and(|st| st.preserve_empty_container);
        let keep_parent_mcp = original_binding_state
            .as_ref()
            .is_some_and(|st| st.preserve_empty_parent_mcp);
        let plan = match plan_disconnect(
            &spec,
            existing.as_ref().map(|(s, _)| s.as_str()),
            keep_empty,
            keep_parent_mcp,
            verified_origin.as_ref(),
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
                    inspect_entry_for_disconnect(
                        &sibling_spec,
                        existing.as_ref().map(|(s, _)| s.as_str()),
                        verified_origin.as_ref(),
                    ),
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
                        previous_spec: None,
                        notes,
                        original_bytes: existing.map(|(_, b)| b),
                        original_mode,
                        original_binding_state,
                        original_binding_from_legacy,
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
            let should_delete_created_file = original_binding_state.as_ref().is_some_and(|st| {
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
                            staged,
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
                            staged,
                            &[],
                        ));
                    }
                };
                StagedAction::Write {
                    tmp,
                    target,
                    written_bytes,
                    next_binding_state: None,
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
            previous_spec: None,
            notes,
            original_bytes: existing.map(|(_, b)| b),
            original_mode,
            original_binding_state,
            original_binding_from_legacy,
            action,
        });
    }

    // Phase 2: Commit staged operations with safe rollback & structured partial-failure reporting.
    let results = commit_staged_plans(staged, &batch_ctx, |_| Ok(()))?;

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
    ctx: &BatchCtx<'_>,
    mut before_commit: F,
) -> Result<Vec<Value>, String>
where
    F: FnMut(ClientKind) -> Result<(), String>,
{
    let mut committed: Vec<CommittedOp> = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    let mut legacy_cleanup_paths: Vec<PathBuf> = Vec::new();
    let mut iter = plans.into_iter();

    while let Some(plan) = iter.next() {
        let commit_res: Result<bool, String> = (|| match plan.action {
            StagedAction::NoOp => Ok(false),
            StagedAction::MigrateBindingState { state } => {
                ensure_within_boundary(ctx.scope, &plan.path)?;
                before_commit(plan.client)?;
                write_binding_state(ctx.scope, &plan.path, &state)?;
                committed.push(CommittedOp {
                    client: plan.client,
                    path: plan.path.clone(),
                    spec: plan.spec.clone(),
                    is_connect: ctx.is_connect,
                    outcome: plan.outcome,
                    previous_spec: None,
                    original_bytes: None,
                    original_mode: None,
                    post_commit_mode: None,
                    original_binding_state: plan.original_binding_state,
                    original_binding_from_legacy: true,
                    written_bytes: None,
                    migrated_legacy_state_only: true,
                });
                legacy_cleanup_paths.push(plan.path.clone());
                Ok(false)
            }
            StagedAction::Write {
                tmp,
                target,
                written_bytes,
                next_binding_state,
            } => {
                ensure_within_boundary(ctx.scope, &plan.path)?;
                before_commit(plan.client)?;
                persist_staged(tmp, &target)
                    .map_err(|e| format_path_err(plan.client, &plan.path, e))?;
                let post_commit_mode = read_unix_mode(&plan.path);
                let op = CommittedOp {
                    client: plan.client,
                    path: plan.path.clone(),
                    spec: plan.spec.clone(),
                    is_connect: ctx.is_connect,
                    outcome: plan.outcome,
                    previous_spec: plan.previous_spec,
                    original_bytes: plan.original_bytes,
                    original_mode: plan.original_mode,
                    post_commit_mode,
                    original_binding_state: plan.original_binding_state,
                    original_binding_from_legacy: plan.original_binding_from_legacy,
                    written_bytes: Some(written_bytes),
                    migrated_legacy_state_only: false,
                };
                let state_res = if ctx.is_connect {
                    if let Some(st) = &next_binding_state {
                        write_binding_state(ctx.scope, &plan.path, st)
                    } else {
                        remove_binding_state(ctx.scope, &plan.path)
                    }
                } else {
                    remove_binding_state(ctx.scope, &plan.path)
                };
                committed.push(op);
                state_res?;
                legacy_cleanup_paths.push(plan.path.clone());
                Ok(false)
            }
            StagedAction::DeleteFile { target } => {
                ensure_within_boundary(ctx.scope, &plan.path)?;
                before_commit(plan.client)?;
                fs::remove_file(&target)
                    .map_err(|e| format_path_err(plan.client, &plan.path, e))?;
                let op = CommittedOp {
                    client: plan.client,
                    path: plan.path.clone(),
                    spec: plan.spec.clone(),
                    is_connect: ctx.is_connect,
                    outcome: plan.outcome,
                    previous_spec: None,
                    original_bytes: plan.original_bytes,
                    original_mode: plan.original_mode,
                    post_commit_mode: None,
                    original_binding_state: plan.original_binding_state,
                    original_binding_from_legacy: plan.original_binding_from_legacy,
                    written_bytes: None,
                    migrated_legacy_state_only: false,
                };
                committed.push(op);
                remove_binding_state(ctx.scope, &plan.path)?;
                legacy_cleanup_paths.push(plan.path.clone());
                Ok(true)
            }
        })();

        match commit_res {
            Ok(file_removed) => {
                if ctx.is_connect {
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
                let (rolled_back, remaining_committed) = rollback_committed(committed, ctx.scope);
                let report = BatchFailureReport {
                    action: if ctx.is_connect {
                        "connect".to_owned()
                    } else {
                        "disconnect".to_owned()
                    },
                    scope: ctx.scope.label().to_owned(),
                    phase: "commit".to_owned(),
                    failed_client: plan.client.as_str().to_owned(),
                    failed_path: plan.path.display().to_string(),
                    error: err,
                    rolled_back,
                    remaining_committed,
                    not_attempted,
                    recovery_commands: ctx.recovery_commands.to_vec(),
                };
                if ctx.json_output {
                    println!("{}", serde_json::to_value(&report).expect("serializable"));
                }
                return Err(format_batch_failure_human(&report));
            }
        }
    }

    for path in legacy_cleanup_paths {
        remove_legacy_tmp_binding_state(ctx.scope, &path);
    }

    Ok(results)
}

fn restore_binding_state(
    scope: &Scope,
    path: &Path,
    state: &Option<BindingState>,
) -> Result<(), String> {
    if let Some(st) = state {
        write_binding_state(scope, path, st)
    } else {
        remove_binding_state(scope, path)
    }
}

fn restore_original_binding_state(
    scope: &Scope,
    path: &Path,
    state: &Option<BindingState>,
    from_legacy: bool,
) -> Result<(), String> {
    if from_legacy {
        // Legacy tmp record was not removed until after full batch commit, so removing
        // the newly written primary record restores exact pre-operation state.
        remove_binding_state(scope, path)
    } else {
        restore_binding_state(scope, path, state)
    }
}

fn rollback_committed(
    committed: Vec<CommittedOp>,
    scope: &Scope,
) -> (Vec<RollbackRecord>, Vec<RollbackRecord>) {
    let mut rolled_back = Vec::new();
    let mut remaining = Vec::new();

    for op in committed.into_iter().rev() {
        if op.migrated_legacy_state_only {
            match remove_binding_state(scope, &op.path) {
                Ok(()) => rolled_back.push(RollbackRecord {
                    client: op.client.as_str().to_owned(),
                    path: op.path.display().to_string(),
                    status: "rolled_back".to_owned(),
                    detail: "removed migrated metadata file (legacy record preserved)".to_owned(),
                }),
                Err(e) => remaining.push(RollbackRecord {
                    client: op.client.as_str().to_owned(),
                    path: op.path.display().to_string(),
                    status: "rollback_failed".to_owned(),
                    detail: e,
                }),
            }
            continue;
        }
        if let Err(err) = ensure_within_boundary(scope, &op.path) {
            remaining.push(RollbackRecord {
                client: op.client.as_str().to_owned(),
                path: op.path.display().to_string(),
                status: "rollback_blocked_boundary".to_owned(),
                detail: err,
            });
            continue;
        }

        match (&op.written_bytes, &op.original_bytes) {
            (Some(written), orig_opt) => {
                let current = fs::read(&op.path).ok();
                let current_mode = read_unix_mode(&op.path);
                let bytes_unchanged = current.as_deref() == Some(written.as_slice());
                let mode_unchanged = current_mode == op.post_commit_mode;

                if bytes_unchanged && mode_unchanged {
                    // Disk bytes and permissions match exactly what we committed -> safe exact rollback.
                    let rb_res: Result<(), String> = (|| {
                        match orig_opt {
                            Some(orig) => {
                                crate::paths::write_atomic(&op.path, orig, false, op.original_mode)
                                    .map_err(|e| format!("failed to restore original file: {e}"))?
                            }
                            None => fs::remove_file(&op.path)
                                .map_err(|e| format!("failed to remove newly created file: {e}"))?,
                        }
                        restore_original_binding_state(
                            scope,
                            &op.path,
                            &op.original_binding_state,
                            op.original_binding_from_legacy,
                        )
                    })();
                    match rb_res {
                        Ok(()) => rolled_back.push(RollbackRecord {
                            client: op.client.as_str().to_owned(),
                            path: op.path.display().to_string(),
                            status: "rolled_back".to_owned(),
                            detail: if orig_opt.is_some() {
                                "restored exact pre-operation bytes and permissions".to_owned()
                            } else {
                                "removed newly created file".to_owned()
                            },
                        }),
                        Err(e) => remaining.push(RollbackRecord {
                            client: op.client.as_str().to_owned(),
                            path: op.path.display().to_string(),
                            status: "rollback_failed".to_owned(),
                            detail: e,
                        }),
                    }
                } else if op.is_connect
                    && let Some(cur_bytes) = current
                    && let Ok(cur_text) = String::from_utf8(cur_bytes)
                {
                    // File bytes or permissions changed concurrently after commit:
                    // NEVER overwrite with original_bytes (would drop user edits or chmod).
                    // Distinguish FIRST-TIME ADD (`Added`) vs UPDATE OF EXISTING BINDING (`Updated`)!
                    match op.outcome {
                        EditOutcome::Added => {
                            let (orig_container, orig_parent_mcp) = existing_container_flags(
                                op.client,
                                op.original_bytes
                                    .as_deref()
                                    .and_then(|b| std::str::from_utf8(b).ok()),
                            );
                            let keep_empty =
                                keep_empty_container_for(op.client, scope) || orig_container;
                            let our_origin = VerifiedOrigin {
                                command: op.spec.binary.clone(),
                                args: op.spec.args.clone(),
                            };
                            let surgical = (|| -> Result<(), String> {
                                let plan = plan_disconnect(
                                    &op.spec,
                                    Some(&cur_text),
                                    keep_empty,
                                    orig_parent_mcp,
                                    Some(&our_origin),
                                )?;
                                let Some(next) = plan.next_content else {
                                    return Err("managed entry no longer present".to_owned());
                                };
                                // Preserve user's current permissions (mode = None).
                                crate::paths::write_atomic(&op.path, next.as_bytes(), false, None)
                                    .map_err(|e| format!("surgical rollback write failed: {e}"))?;
                                // Verify entry is actually absent after surgical rollback.
                                let verify = fs::read_to_string(&op.path)
                                    .map_err(|e| format!("post-rollback read failed: {e}"))?;
                                match inspect_entry(&op.spec, Some(&verify), Some(&our_origin))? {
                                    (EntryState::Absent, _) => {}
                                    _ => {
                                        return Err(
                                            "post-rollback verification found entry still present"
                                                .to_owned(),
                                        );
                                    }
                                }
                                restore_binding_state(scope, &op.path, &op.original_binding_state)
                            })();
                            match surgical {
                                Ok(()) => rolled_back.push(RollbackRecord {
                                    client: op.client.as_str().to_owned(),
                                    path: op.path.display().to_string(),
                                    status: "rolled_back_preserving_user_edit".to_owned(),
                                    detail: "removed newly added entry while preserving concurrent user edits and permissions".to_owned(),
                                }),
                                Err(e) => remaining.push(RollbackRecord {
                                    client: op.client.as_str().to_owned(),
                                    path: op.path.display().to_string(),
                                    status: "skipped_user_modified".to_owned(),
                                    detail: format!(
                                        "could not safely roll back newly added entry after concurrent edit ({e}); file preserved intact"
                                    ),
                                }),
                            }
                        }
                        EditOutcome::Updated => {
                            let surgical = (|| -> Result<(), String> {
                                let Some(prev_spec) = &op.previous_spec else {
                                    return Err("previous binding details unavailable".to_owned());
                                };
                                let restored =
                                    restore_updated_entry(&op.spec, prev_spec, &cur_text)?;
                                // Preserve user's current permissions (mode = None).
                                crate::paths::write_atomic(
                                    &op.path,
                                    restored.as_bytes(),
                                    false,
                                    None,
                                )
                                .map_err(|e| format!("surgical restore write failed: {e}"))?;
                                // Verify the previous binding is genuinely restored on disk!
                                let verify = fs::read_to_string(&op.path)
                                    .map_err(|e| format!("post-rollback read failed: {e}"))?;
                                let prev_origin = VerifiedOrigin {
                                    command: prev_spec.binary.clone(),
                                    args: prev_spec.args.clone(),
                                };
                                match inspect_entry(prev_spec, Some(&verify), Some(&prev_origin))? {
                                    (EntryState::ManagedExact, _) => {}
                                    _ => {
                                        return Err(
                                            "post-rollback verification did not match previous binding"
                                                .to_owned(),
                                        );
                                    }
                                }
                                // Keep binding state reflecting the restored previous binding
                                // (mark `created: false` since the user modified the file).
                                let (preserve_empty_container, preserve_empty_parent_mcp) = op
                                    .original_binding_state
                                    .as_ref()
                                    .map(|prev| {
                                        (
                                            prev.preserve_empty_container,
                                            prev.preserve_empty_parent_mcp,
                                        )
                                    })
                                    .unwrap_or((false, false));
                                let next_state = Some(BindingState {
                                    created: false,
                                    installed_sha256: sha256_hex(verify.as_bytes()),
                                    registered_command: Some(prev_spec.binary.clone()),
                                    registered_args: Some(prev_spec.args.clone()),
                                    preserve_empty_container,
                                    preserve_empty_parent_mcp,
                                });
                                restore_binding_state(scope, &op.path, &next_state)
                            })();
                            match surgical {
                                Ok(()) => rolled_back.push(RollbackRecord {
                                    client: op.client.as_str().to_owned(),
                                    path: op.path.display().to_string(),
                                    status: "rolled_back_preserving_user_edit".to_owned(),
                                    detail: "restored previous binding while preserving concurrent user edits and permissions".to_owned(),
                                }),
                                Err(e) => remaining.push(RollbackRecord {
                                    client: op.client.as_str().to_owned(),
                                    path: op.path.display().to_string(),
                                    status: "skipped_user_modified".to_owned(),
                                    detail: format!(
                                        "could not reliably restore previous binding after concurrent edit ({e}); file preserved intact"
                                    ),
                                }),
                            }
                        }
                        _ => remaining.push(RollbackRecord {
                            client: op.client.as_str().to_owned(),
                            path: op.path.display().to_string(),
                            status: "skipped_user_modified".to_owned(),
                            detail: "file changed concurrently after commit; skipped rollback to preserve user edits".to_owned(),
                        }),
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
            (None, Some(orig)) => {
                if op.path.symlink_metadata().is_err() {
                    let rb_res: Result<(), String> = (|| {
                        crate::paths::write_atomic(&op.path, orig, true, op.original_mode)
                            .map_err(|e| format!("failed to restore deleted file: {e}"))?;
                        restore_original_binding_state(
                            scope,
                            &op.path,
                            &op.original_binding_state,
                            op.original_binding_from_legacy,
                        )
                    })();
                    match rb_res {
                        Ok(()) => rolled_back.push(RollbackRecord {
                            client: op.client.as_str().to_owned(),
                            path: op.path.display().to_string(),
                            status: "rolled_back".to_owned(),
                            detail: "restored deleted file".to_owned(),
                        }),
                        Err(e) => remaining.push(RollbackRecord {
                            client: op.client.as_str().to_owned(),
                            path: op.path.display().to_string(),
                            status: "rollback_failed".to_owned(),
                            detail: e,
                        }),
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

    let visibility = std::cell::LazyCell::new(crate::mcp::configured_visibility);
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
                let dot_opencode_conflict =
                    match detect_opencode_dot_config_conflict(client, &scope, &path) {
                        Ok(conflict) => conflict,
                        Err(err) => {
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
                    };
                let loaded_binding = match read_binding_state_with_source(&scope, &path) {
                    Ok(st) => st,
                    Err(err) => {
                        if client_arg != ClientArg::All {
                            return Err(err);
                        }
                        items.push(json!({
                            "client": client.as_str(),
                            "display_name": client.display_name(),
                            "path": path.display().to_string(),
                            "connected": false,
                            "status": "metadata_error",
                            "error": err,
                        }));
                        continue;
                    }
                };
                if loaded_binding
                    .as_ref()
                    .is_some_and(|b| b.source == BindingStateSource::LegacyTmp)
                {
                    notes.push(LEGACY_TMP_NOTE.to_owned());
                }
                let verified_origin = loaded_binding
                    .as_ref()
                    .and_then(|b| b.state.verified_origin());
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
                if let Some(reason) = dot_opencode_conflict {
                    entry["exists"] = json!(read_res.as_ref().ok().is_some_and(Option::is_some));
                    entry["connected"] = json!(false);
                    entry["status"] = json!("conflict");
                    entry["error"] = json!(reason);
                } else {
                    match read_res {
                        Err(err) => {
                            entry["exists"] = json!(true);
                            entry["connected"] = json!(false);
                            entry["status"] = json!("error");
                            entry["error"] = json!(err);
                        }
                        Ok(existing) => {
                            entry["exists"] = json!(existing.is_some());
                            match inspect_entry(
                                &spec,
                                existing.as_ref().map(|(s, _)| s.as_str()),
                                verified_origin.as_ref(),
                            ) {
                                Ok((EntryState::Absent, extra)) => {
                                    notes.extend(extra);
                                    entry["connected"] = json!(false);
                                    entry["status"] = json!("not_connected");
                                }
                                Ok((EntryState::ManagedExact, extra)) => {
                                    notes.extend(extra);
                                    entry["connected"] = json!(true);
                                    entry["status"] = json!("connected");
                                    entry["visible_servers"] = json!(
                                        visibility.as_ref().map(|count| count(client.as_str()))
                                    );
                                    entry["command"] = json!(spec.binary);
                                    entry["args"] = json!(spec.args);
                                }
                                Ok((
                                    EntryState::ManagedUpdateable {
                                        existing_command, ..
                                    },
                                    extra,
                                )) => {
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
                }
                entry["notes"] = json!(notes);
                items.push(entry);
            }
        }
    }

    for item in &mut items {
        item["runtime_checked"] = json!(false);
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
        print!("{}", format_status_human(&report, home_arg.is_some()));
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
    if report["batch_executable"] == false {
        out.push_str("  ! Batch connect CANNOT execute as a single command (0 files would be written until conflicts are resolved).\n");
    }
    if let Some(conflicts) = report["batch_conflicts"].as_array() {
        for conflict in conflicts {
            let clients: Vec<&str> = conflict["clients"]
                .as_array()
                .map(|arr| arr.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let path = conflict["path"].as_str().unwrap_or("-");
            out.push_str(&format!(
                "\nBatch conflict [{}] -> {path}\n",
                clients.join(", ")
            ));
            if let Some(reason) = conflict["reason"].as_str() {
                out.push_str(&format!("  ! {reason}\n"));
            }
            if let Some(resolutions) = conflict["resolutions"].as_array() {
                out.push_str("  Resolution:\n");
                for step in resolutions.iter().filter_map(Value::as_str) {
                    out.push_str(&format!("    - {step}\n"));
                }
            }
        }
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
            if let Some(resolution) = item["resolution"].as_str() {
                out.push_str(&format!("  Resolution: {resolution}\n"));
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

fn format_status_human(report: &Value, explicit_home: bool) -> String {
    let cli = if explicit_home {
        "magpie-rust --home DIR"
    } else {
        "magpie-rust"
    };
    let mut out = String::new();
    let scope = report["scope"].as_str().unwrap_or("project");
    out.push_str(&format!("Magpie-Rust MCP Client Status (scope: {scope})\n"));
    if let Some(clients) = report["clients"].as_array() {
        for item in clients {
            let name = item["client"].as_str().unwrap_or("?");
            let status = item["status"].as_str().unwrap_or("?");
            let path = item["path"].as_str().unwrap_or("-");
            let mark = match status {
                "connected" if item["visible_servers"].as_u64().unwrap_or_default() == 0 => "!",
                "connected" => "·",
                "connected_outdated" | "conflict" | "error" | "invalid_config"
                | "boundary_error" | "metadata_error" => "!",
                _ => "·",
            };
            let label = if status == "connected" {
                "configured"
            } else {
                status
            };
            out.push_str(&format!("  {mark} {name:<10} {label:<20} {path}\n"));
            if status == "connected_outdated" {
                out.push_str("    The registered command or home differs. Review the new command with mcp-client preview before reconnecting.\n");
            }
            if status == "connected" {
                match item["visible_servers"].as_u64() {
                    Some(0) => out.push_str(&format!("    No enabled MCP servers visible to this client. Check `{cli} mcp list` and client scope.\n")),
                    Some(n) => out.push_str(&format!("    Visible servers: {n}. Tool availability not checked.\n")),
                    None => out.push_str(&format!("    Server visibility unknown. Check the local registry with `{cli} mcp list`.\n")),
                }
            }
            if item["connected"] == true && scope == "project" {
                if item["notes"]
                    .as_array()
                    .is_some_and(|notes| notes.iter().any(|n| n == LEGACY_TMP_NOTE))
                {
                    out.push_str(&format!("    Temporary registration record. Before clearing temporary files, review the preview and run `{cli} mcp-client connect {name} --project PROJECT` with the original home and project. Status alone does not migrate it.\n"));
                }
                match name {
                    "claude" => out.push_str("    Check project approval in Claude Code with `claude mcp list`.\n"),
                    "codex" => out.push_str("    Codex loads the project configuration only after you trust this project.\n"),
                    "openwork" => out.push_str("    Reload the OpenWork engine after changing the workspace configuration.\n"),
                    _ => {}
                }
            }
            if let Some(err) = item["error"].as_str().or_else(|| item["reason"].as_str()) {
                out.push_str(&format!("    {err}\n"));
            }
            if item["proxy_managed"] == true {
                out.push_str("    proxy-managed file (.magpie-rust.json active)\n");
            }
        }
        if clients
            .iter()
            .any(|row| row["visible_servers"].as_u64().is_some_and(|n| n > 0))
        {
            out.push_str(&format!("To start a reviewed server and list its tools, run `{cli} mcp doctor --probe NAME --json --strict`.\n"));
        }
        if explicit_home && clients.iter().any(|row| row["connected"] == true) {
            out.push_str("Replace DIR with the same --home directory.\n");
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
        home_arg: Option<&Path>,
    ) -> StagedPlan {
        let existing = read_existing_utf8(scope, &path).unwrap();
        let original_mode = existing.as_ref().and_then(|_| read_unix_mode(&path));
        let original_binding_state = read_binding_state(scope, &path).unwrap();
        let verified_origin = original_binding_state
            .as_ref()
            .and_then(BindingState::verified_origin);
        let spec = ServerSpec::new(client, binary.to_owned(), home_arg);
        let plan = plan_connect(
            &spec,
            existing.as_ref().map(|(s, _)| s.as_str()),
            verified_origin.as_ref(),
        )
        .unwrap();
        let written_bytes = plan.next_content.unwrap().into_bytes();
        let (preserve_empty_container, preserve_empty_parent_mcp) =
            if plan.outcome == EditOutcome::Added {
                existing_container_flags(client, existing.as_ref().map(|(s, _)| s.as_str()))
            } else {
                original_binding_state
                    .as_ref()
                    .map(|prev| {
                        (
                            prev.preserve_empty_container,
                            prev.preserve_empty_parent_mcp,
                        )
                    })
                    .unwrap_or((false, false))
            };
        let next_binding_state = Some(BindingState {
            created: existing.is_none(),
            installed_sha256: sha256_hex(&written_bytes),
            registered_command: Some(spec.binary.clone()),
            registered_args: Some(spec.args.clone()),
            preserve_empty_container,
            preserve_empty_parent_mcp,
        });
        let (tmp, target) = crate::paths::prepare_write(&path, &written_bytes, None).unwrap();
        StagedPlan {
            client,
            path,
            spec,
            outcome: plan.outcome,
            previous_spec: plan.previous_spec,
            notes: Vec::new(),
            original_bytes: existing.map(|(_, b)| b),
            original_mode,
            original_binding_state,
            original_binding_from_legacy: false,
            action: StagedAction::Write {
                tmp,
                target,
                written_bytes,
                next_binding_state,
            },
        }
    }

    #[test]
    fn mid_commit_failure_on_first_add_rolls_back_and_preserves_concurrent_user_edit() {
        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";

        let claude_path = root.join(".claude.json");
        let orig_claude = "{\n  \"theme\": \"dark\",\n  \"mcpServers\": {}\n}\n";
        fs::write(&claude_path, orig_claude).unwrap();

        let gemini_path = root.join(".gemini").join("settings.json");
        fs::create_dir_all(gemini_path.parent().unwrap()).unwrap();
        fs::write(&gemini_path, "{\n  \"theme\": \"light\"\n}\n").unwrap();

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
        let ctx = BatchCtx {
            is_connect: true,
            scope: &scope,
            json_output: false,
            recovery_commands: &recovery,
        };
        let gemini_for_hook = gemini_path.clone();

        let err = commit_staged_plans(plans, &ctx, move |c| {
            if c == ClientKind::Cursor {
                let cur = fs::read_to_string(&gemini_for_hook).unwrap();
                let edited = cur.replace("\"theme\": \"light\"", "\"theme\": \"solarized\"");
                fs::write(&gemini_for_hook, edited).unwrap();
                return Err("injected commit failure on cursor".to_owned());
            }
            Ok(())
        })
        .unwrap_err();

        assert!(err.contains("injected commit failure on cursor"), "{err}");
        assert!(err.contains("Rolled back:"), "{err}");
        assert!(!err.contains("Still committed"), "{err}");
        assert_eq!(fs::read_to_string(&claude_path).unwrap(), orig_claude);
        let gemini_after = fs::read_to_string(&gemini_path).unwrap();
        assert!(gemini_after.contains("\"solarized\""), "{gemini_after}");
        assert!(!gemini_after.contains("magpie-rust"), "{gemini_after}");
        assert!(!cursor_path.exists());
    }

    #[test]
    fn mid_commit_failure_on_update_restores_previous_binding_and_preserves_user_edit_and_mode() {
        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let old_home = root.join("old-home");
        let new_home = root.join("new-home");
        fs::create_dir_all(&old_home).unwrap();
        fs::create_dir_all(&new_home).unwrap();

        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";
        let codex_path = root.join(".codex").join("config.toml");
        let cursor_path = root.join(".cursor").join("mcp.json");
        fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
        fs::create_dir_all(cursor_path.parent().unwrap()).unwrap();

        // Pre-populate existing Codex binding pointing to old_home (with real BindingState)!
        let old_spec = ServerSpec::new(ClientKind::Codex, binary.to_owned(), Some(&old_home));
        let initial_codex = plan_connect(&old_spec, None, None)
            .unwrap()
            .next_content
            .unwrap();
        fs::write(&codex_path, &initial_codex).unwrap();
        write_binding_state(
            &scope,
            &codex_path,
            &BindingState {
                created: true,
                installed_sha256: sha256_hex(initial_codex.as_bytes()),
                registered_command: Some(old_spec.binary.clone()),
                registered_args: Some(old_spec.args.clone()),
                preserve_empty_container: false,
                preserve_empty_parent_mcp: false,
            },
        )
        .unwrap();

        let plans = vec![
            build_stage_for_test(
                ClientKind::Codex,
                codex_path.clone(),
                binary,
                &scope,
                Some(&new_home),
            ),
            build_stage_for_test(
                ClientKind::Cursor,
                cursor_path.clone(),
                binary,
                &scope,
                Some(&new_home),
            ),
        ];
        assert_eq!(plans[0].outcome, EditOutcome::Updated);

        let recovery = build_recovery_commands(true, ClientArg::All, &scope, Some(&new_home), None);
        let ctx = BatchCtx {
            is_connect: true,
            scope: &scope,
            json_output: false,
            recovery_commands: &recovery,
        };
        let codex_for_hook = codex_path.clone();

        let err = commit_staged_plans(plans, &ctx, move |c| {
            if c == ClientKind::Cursor {
                // Concurrently add a comment INSIDE `args = [...]`, append a trailing comment,
                // AND change mode to 0o600 on Codex!
                let cur = fs::read_to_string(&codex_for_hook).unwrap();
                let mut edited =
                    cur.replacen("args = [", "args = [\n  # concurrent-array-note\n  ", 1);
                edited.push_str("# later user edit\n");
                fs::write(&codex_for_hook, edited).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&codex_for_hook, fs::Permissions::from_mode(0o600))
                        .unwrap();
                }
                return Err("injected EACCES on cursor".to_owned());
            }
            Ok(())
        })
        .unwrap_err();

        assert!(err.contains("rolled_back_preserving_user_edit"), "{err}");
        assert!(!err.contains("Still committed"), "{err}");

        // Codex MUST still have its OLD binding (`old_home`), keep BOTH `# concurrent-array-note`
        // and `# later user edit`, AND keep 0600!
        let codex_after = fs::read_to_string(&codex_path).unwrap();
        assert!(
            codex_after.contains("# concurrent-array-note"),
            "{codex_after}"
        );
        assert!(codex_after.contains("# later user edit"), "{codex_after}");
        let old_origin = VerifiedOrigin {
            command: old_spec.binary.clone(),
            args: old_spec.args.clone(),
        };
        let (state, _) = inspect_entry(&old_spec, Some(&codex_after), Some(&old_origin)).unwrap();
        assert_eq!(state, EntryState::ManagedExact, "{codex_after}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&codex_path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn mid_commit_update_rollback_reports_remaining_committed_when_user_edited_managed_entry() {
        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let old_home = root.join("old-home");
        let new_home = root.join("new-home");
        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";
        let codex_path = root.join(".codex").join("config.toml");
        let cursor_path = root.join(".cursor").join("mcp.json");
        fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
        fs::create_dir_all(cursor_path.parent().unwrap()).unwrap();

        let old_spec = ServerSpec::new(ClientKind::Codex, binary.to_owned(), Some(&old_home));
        let initial_codex = plan_connect(&old_spec, None, None)
            .unwrap()
            .next_content
            .unwrap();
        fs::write(&codex_path, &initial_codex).unwrap();
        write_binding_state(
            &scope,
            &codex_path,
            &BindingState {
                created: true,
                installed_sha256: sha256_hex(initial_codex.as_bytes()),
                registered_command: Some(old_spec.binary.clone()),
                registered_args: Some(old_spec.args.clone()),
                preserve_empty_container: false,
                preserve_empty_parent_mcp: false,
            },
        )
        .unwrap();

        let plans = vec![
            build_stage_for_test(
                ClientKind::Codex,
                codex_path.clone(),
                binary,
                &scope,
                Some(&new_home),
            ),
            build_stage_for_test(
                ClientKind::Cursor,
                cursor_path.clone(),
                binary,
                &scope,
                Some(&new_home),
            ),
        ];
        let recovery = build_recovery_commands(true, ClientArg::All, &scope, Some(&new_home), None);
        let ctx = BatchCtx {
            is_connect: true,
            scope: &scope,
            json_output: false,
            recovery_commands: &recovery,
        };
        let codex_for_hook = codex_path.clone();

        let err = commit_staged_plans(plans, &ctx, move |c| {
            if c == ClientKind::Cursor {
                // Concurrently edit INSIDE the managed entry so rollback cannot safely restore.
                let mut cur = fs::read_to_string(&codex_for_hook).unwrap();
                cur.push_str("startup_timeout_sec = 42\n");
                fs::write(&codex_for_hook, cur).unwrap();
                return Err("injected EACCES on cursor".to_owned());
            }
            Ok(())
        })
        .unwrap_err();

        assert!(
            err.contains("Still committed (could not safely roll back):"),
            "{err}"
        );
        assert!(err.contains("skipped_user_modified"), "{err}");
        assert!(!err.contains("Rolled back:"), "{err}");
        // User's edit to the managed entry is preserved untouched.
        assert!(
            fs::read_to_string(&codex_path)
                .unwrap()
                .contains("startup_timeout_sec = 42")
        );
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
        let ctx = BatchCtx {
            is_connect: true,
            scope: &scope,
            json_output: false,
            recovery_commands: &recovery,
        };
        let root_for_hook = root.clone();

        let err = commit_staged_plans(plans, &ctx, move |c| {
            if c == ClientKind::Cursor {
                fs::set_permissions(&root_for_hook, fs::Permissions::from_mode(0o555)).unwrap();
                return Err("injected commit failure on cursor".to_owned());
            }
            Ok(())
        })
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

    #[test]
    fn binding_state_deserializes_legacy_json_without_empty_container_flags() {
        let legacy = r#"{"created":false,"installed_sha256":"abc123","registered_command":"/opt/bin/magpie-rust","registered_args":["mcp","serve","--client","openwork"]}"#;
        let parsed: BindingState = serde_json::from_str(legacy).unwrap();
        assert!(!parsed.created);
        assert!(!parsed.preserve_empty_container);
        assert!(!parsed.preserve_empty_parent_mcp);
        let origin = parsed.verified_origin().unwrap();
        assert_eq!(origin.command, "/opt/bin/magpie-rust");
        assert_eq!(origin.args, vec!["mcp", "serve", "--client", "openwork"]);
    }

    #[test]
    fn resolve_user_project_state_dir_respects_priority_and_rejects_unsafe_paths() {
        let dir = tempfile::tempdir().unwrap();
        let xdg = absolutize_path(&dir.path().join("xdg")).unwrap();
        let home = absolutize_path(&dir.path().join("home")).unwrap();
        let profile = absolutize_path(&dir.path().join("profile")).unwrap();
        let regular_file = dir.path().join("not-a-dir");
        fs::write(&regular_file, b"file").unwrap();
        let regular_file = absolutize_path(&regular_file).unwrap();

        // XDG_CONFIG_HOME takes precedence over HOME and USERPROFILE.
        let got = resolve_user_project_state_dir(|k| match k {
            "XDG_CONFIG_HOME" => Some(xdg.clone()),
            "HOME" => Some(home.clone()),
            "USERPROFILE" => Some(profile.clone()),
            _ => None,
        })
        .unwrap();
        assert_eq!(got, xdg.join("magpie-rust").join("locks"));

        // Falls back to HOME/.config/magpie-rust/locks when XDG_CONFIG_HOME is unset.
        let got_home = resolve_user_project_state_dir(|k| match k {
            "HOME" => Some(home.clone()),
            "USERPROFILE" => Some(profile.clone()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            got_home,
            home.join(".config").join("magpie-rust").join("locks")
        );

        // Falls back to USERPROFILE/.config/magpie-rust/locks.
        let got_profile = resolve_user_project_state_dir(|k| match k {
            "USERPROFILE" => Some(profile.clone()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            got_profile,
            profile.join(".config").join("magpie-rust").join("locks")
        );

        // Missing all user base env vars errors instead of falling back to temp_dir.
        let err_missing = resolve_user_project_state_dir(|_| None).unwrap_err();
        assert!(
            err_missing.contains("HOME or XDG_CONFIG_HOME"),
            "{err_missing}"
        );

        // Rejects relative paths, `..`, and non-directory files.
        let err_rel = resolve_user_project_state_dir(|k| match k {
            "XDG_CONFIG_HOME" => Some(PathBuf::from("relative/xdg")),
            "HOME" => Some(home.clone()),
            _ => None,
        })
        .unwrap_err();
        assert!(err_rel.contains("must be an absolute path"), "{err_rel}");

        let err_parent = resolve_user_project_state_dir(|k| match k {
            "HOME" => Some(home.join("..").join("escape")),
            _ => None,
        })
        .unwrap_err();
        assert!(err_parent.contains("must not contain `..`"), "{err_parent}");

        let err_file = resolve_user_project_state_dir(|k| match k {
            "XDG_CONFIG_HOME" => Some(regular_file.clone()),
            _ => None,
        })
        .unwrap_err();
        assert!(err_file.contains("non-directory"), "{err_file}");
    }

    #[test]
    fn mid_commit_failure_after_legacy_state_migration_rolls_back_primary_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let root = absolutize_path(dir.path()).unwrap();
        let scope = Scope::IsolatedHome(root.clone());
        let binary = "/opt/bin/magpie-rust";

        let claude_path = root.join(".claude.json");
        let cursor_path = root.join(".cursor").join("mcp.json");
        let claude_spec = ServerSpec::new(ClientKind::Claude, binary.to_owned(), Some(&root));
        let claude_content = plan_connect(&claude_spec, None, None)
            .unwrap()
            .next_content
            .unwrap();
        fs::write(&claude_path, &claude_content).unwrap();

        let migrated_state = BindingState {
            created: true,
            installed_sha256: sha256_hex(claude_content.as_bytes()),
            registered_command: Some(claude_spec.binary.clone()),
            registered_args: Some(claude_spec.args.clone()),
            preserve_empty_container: false,
            preserve_empty_parent_mcp: false,
        };
        let plans = vec![
            StagedPlan {
                client: ClientKind::Claude,
                path: claude_path.clone(),
                spec: claude_spec,
                outcome: EditOutcome::AlreadyConnected,
                previous_spec: None,
                notes: Vec::new(),
                original_bytes: Some(claude_content.into_bytes()),
                original_mode: read_unix_mode(&claude_path),
                original_binding_state: Some(migrated_state.clone()),
                original_binding_from_legacy: true,
                action: StagedAction::MigrateBindingState {
                    state: migrated_state,
                },
            },
            build_stage_for_test(
                ClientKind::Cursor,
                cursor_path.clone(),
                binary,
                &scope,
                Some(&root),
            ),
        ];

        let recovery = build_recovery_commands(true, ClientArg::All, &scope, Some(&root), None);
        let ctx = BatchCtx {
            is_connect: true,
            scope: &scope,
            json_output: false,
            recovery_commands: &recovery,
        };

        let err = commit_staged_plans(plans, &ctx, |c| {
            if c == ClientKind::Cursor {
                return Err("injected commit failure on cursor".to_owned());
            }
            Ok(())
        })
        .unwrap_err();

        assert!(err.contains("Rolled back:"), "{err}");
        assert!(err.contains("legacy record preserved"), "{err}");
        assert!(!err.contains("Still committed"), "{err}");
        let primary_meta = binding_state_path(&scope, &claude_path).unwrap();
        assert!(
            !primary_meta.exists(),
            "migrated primary metadata must be removed on rollback"
        );
        assert!(!cursor_path.exists());
    }
}
