//! Client-specific MCP configuration formats, path resolution, and conflict-safe editing.
//!
//! Supported clients:
//! - `openwork`: OpenWork workspace `opencode.jsonc` / `opencode.json` / `.opencode/opencode.json(c)`
//!   (flat `mcp["magpie-rust"]`, verified against `different-ai/openwork` v0.18.83 and pre-v0.18)
//! - `opencode`: OpenCode `opencode.jsonc` / `opencode.json`
//!   (v2 `mcp.servers["magpie-rust"]`, verified against `opencode.ai/config.json` & `lymvista/DeskDive` v0.5.2)
//! - `claude`: Claude Code `.mcp.json` (project) / `~/.claude.json` (user)
//! - `codex`: Codex CLI `.codex/config.toml` (project) / `~/.codex/config.toml` (user)
//! - `gemini`: Gemini CLI `.gemini/settings.json` (project) / `~/.gemini/settings.json` (user)
//! - `cursor`: Cursor `.cursor/mcp.json` (project) / `~/.cursor/mcp.json` (user)
//!
//! Safety invariant: NO client configuration ever enables tool auto-approval,
//! `trust: true`, `permission: "allow"`, or sandbox bypasses.

use std::{
    env,
    path::{Path, PathBuf},
};

use serde::Serialize;
use serde_json::{Value, json};
use toml_edit::{Array, DocumentMut, Item, Table};

use super::jsonc;

pub(crate) const SERVER_ENTRY_KEY: &str = "magpie-rust";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ClientKind {
    Openwork,
    Opencode,
    Claude,
    Codex,
    Gemini,
    Cursor,
}

impl ClientKind {
    pub(crate) const ALL: [ClientKind; 6] = [
        ClientKind::Openwork,
        ClientKind::Opencode,
        ClientKind::Claude,
        ClientKind::Codex,
        ClientKind::Gemini,
        ClientKind::Cursor,
    ];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            ClientKind::Openwork => "openwork",
            ClientKind::Opencode => "opencode",
            ClientKind::Claude => "claude",
            ClientKind::Codex => "codex",
            ClientKind::Gemini => "gemini",
            ClientKind::Cursor => "cursor",
        }
    }

    pub(crate) fn display_name(self) -> &'static str {
        match self {
            ClientKind::Openwork => "OpenWork",
            ClientKind::Opencode => "OpenCode",
            ClientKind::Claude => "Claude Code",
            ClientKind::Codex => "Codex",
            ClientKind::Gemini => "Gemini CLI",
            ClientKind::Cursor => "Cursor",
        }
    }

    pub(crate) fn format_label(self) -> &'static str {
        match self {
            ClientKind::Openwork => "jsonc (flat mcp.<name>)",
            ClientKind::Opencode => "jsonc (v2 mcp.servers.<name>)",
            ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
                "json (mcpServers.<name>)"
            }
            ClientKind::Codex => "toml ([mcp_servers.<name>])",
        }
    }

    pub(crate) fn approval_note(self) -> &'static str {
        match self {
            ClientKind::Openwork => {
                "Tool permissions are left untouched; reload the OpenWork engine after editing workspace opencode.json(c)."
            }
            ClientKind::Opencode => {
                "Tool permissions are left untouched (no `permission` or `tools` overrides written)."
            }
            ClientKind::Claude => {
                "Project `.mcp.json` entries remain pending user approval in Claude Code; no auto-approval keys are written."
            }
            ClientKind::Codex => {
                "Codex approval_policy and sandbox_mode are left untouched; project `.codex/config.toml` loads only for trusted projects."
            }
            ClientKind::Gemini => {
                "Gemini CLI `trust` is intentionally omitted so MCP tool calls continue requiring user confirmation."
            }
            ClientKind::Cursor => "Cursor tool approval settings are left untouched.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Project(PathBuf),
    IsolatedHome(PathBuf),
    RealGlobal(PathBuf),
}

impl Scope {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Scope::Project(_) => "project",
            Scope::IsolatedHome(_) => "home",
            Scope::RealGlobal(_) => "global",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerSpec {
    pub(crate) client: ClientKind,
    pub(crate) binary: String,
    pub(crate) args: Vec<String>,
}

impl ServerSpec {
    pub(crate) fn new(client: ClientKind, binary: String, home_arg: Option<&Path>) -> Self {
        let mut args = Vec::with_capacity(6);
        if let Some(home) = home_arg {
            args.push("--home".to_owned());
            args.push(home.to_string_lossy().into_owned());
        }
        args.push("mcp".to_owned());
        args.push("serve".to_owned());
        args.push("--client".to_owned());
        args.push(client.as_str().to_owned());
        Self {
            client,
            binary,
            args,
        }
    }

    pub(crate) fn argv(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(1 + self.args.len());
        out.push(self.binary.clone());
        out.extend(self.args.iter().cloned());
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PathResolution {
    Target { path: PathBuf, notes: Vec<String> },
    UnsupportedInScope { reason: String },
}

/// Returns `<project>/.opencode/opencode.jsonc` and `<project>/.opencode/opencode.json`
/// when targeting `opencode` in `--project` scope, so callers can guard against shadowing
/// OpenWork `.opencode` configs or creating ambiguous multi-file OpenCode precedence.
pub(crate) fn opencode_dot_opencode_candidates(client: ClientKind, scope: &Scope) -> Vec<PathBuf> {
    if client != ClientKind::Opencode {
        return Vec::new();
    }
    let Scope::Project(project_dir) = scope else {
        return Vec::new();
    };
    vec![
        project_dir.join(".opencode").join("opencode.jsonc"),
        project_dir.join(".opencode").join("opencode.json"),
    ]
}

/// Resolve the target configuration file for `client` within `scope`.
pub(crate) fn resolve_target_path(client: ClientKind, scope: &Scope) -> PathResolution {
    match scope {
        Scope::Project(project_dir) => match client {
            ClientKind::Openwork => {
                let candidates = [
                    project_dir.join("opencode.jsonc"),
                    project_dir.join("opencode.json"),
                    project_dir.join(".opencode").join("opencode.jsonc"),
                    project_dir.join(".opencode").join("opencode.json"),
                ];
                let path = candidates
                    .iter()
                    .find(|p| p.exists())
                    .cloned()
                    .unwrap_or_else(|| candidates[0].clone());
                let notes = vec![
                    "OpenWork workspace MCP config uses opencode.jsonc / opencode.json / .opencode/opencode.json(c) (not .opencode/openwork.json or runtime.sqlite).".to_owned(),
                    "In OpenWork v0.18.83 inventory inspection, same-name runtime.sqlite entries (config.remote) shadow static config.project and report a collision; reload the engine after editing static workspace config.".to_owned(),
                ];
                PathResolution::Target { path, notes }
            }
            ClientKind::Opencode => {
                let jsonc_path = project_dir.join("opencode.jsonc");
                let json_path = project_dir.join("opencode.json");
                let path = if jsonc_path.exists() {
                    jsonc_path
                } else if json_path.exists() {
                    json_path
                } else {
                    jsonc_path
                };
                PathResolution::Target {
                    path,
                    notes: vec![
                        "OpenCode v2 registers project MCP servers under mcp.servers.<name> in opencode.jsonc/opencode.json.".to_owned(),
                    ],
                }
            }
            ClientKind::Claude => PathResolution::Target {
                path: project_dir.join(".mcp.json"),
                notes: vec![
                    "Claude Code project MCP config (.mcp.json) keeps new servers pending user approval.".to_owned(),
                ],
            },
            ClientKind::Codex => PathResolution::Target {
                path: project_dir.join(".codex").join("config.toml"),
                notes: vec![
                    "Codex loads project .codex/config.toml only after you trust the project in Codex.".to_owned(),
                ],
            },
            ClientKind::Gemini => PathResolution::Target {
                path: project_dir.join(".gemini").join("settings.json"),
                notes: vec![
                    "Gemini CLI project MCP config (.gemini/settings.json); `trust` is omitted to preserve tool confirmation.".to_owned(),
                ],
            },
            ClientKind::Cursor => PathResolution::Target {
                path: project_dir.join(".cursor").join("mcp.json"),
                notes: vec!["Cursor project MCP config (.cursor/mcp.json).".to_owned()],
            },
        },
        Scope::IsolatedHome(home_dir) => match client {
            ClientKind::Openwork => PathResolution::UnsupportedInScope {
                reason: "OpenWork workspace MCP config is per-workspace (<workspace>/opencode.jsonc, opencode.json, or .opencode/opencode.json(c)) and requires `--project <WORKSPACE_DIR>`. OpenWork does not store MCP entries in server.json or .opencode/openwork.json, and Magpie-Rust does not mutate OpenWork v0.18.83's private runtime.sqlite. For the shared global layer that OpenWork reads as fallback, target `opencode`.".to_owned(),
            },
            ClientKind::Opencode => {
                let dir = home_dir.join(".config").join("opencode");
                let jsonc_path = dir.join("opencode.jsonc");
                let json_path = dir.join("opencode.json");
                let path = if jsonc_path.exists() {
                    jsonc_path
                } else if json_path.exists() {
                    json_path
                } else {
                    jsonc_path
                };
                PathResolution::Target {
                    path,
                    notes: vec![
                        "Isolated under --home (host OPENCODE_CONFIG / XDG_CONFIG_HOME ignored).".to_owned(),
                    ],
                }
            }
            ClientKind::Claude => PathResolution::Target {
                path: home_dir.join(".claude.json"),
                notes: vec![
                    "Claude Code user-scope MCP config lives in <home>/.claude.json (separate from .claude/settings.json).".to_owned(),
                ],
            },
            ClientKind::Codex => PathResolution::Target {
                path: home_dir.join(".codex").join("config.toml"),
                notes: vec!["Isolated under --home (host CODEX_HOME ignored).".to_owned()],
            },
            ClientKind::Gemini => PathResolution::Target {
                path: home_dir.join(".gemini").join("settings.json"),
                notes: vec!["Isolated under --home (host GEMINI_CONFIG_DIR ignored).".to_owned()],
            },
            ClientKind::Cursor => PathResolution::Target {
                path: home_dir.join(".cursor").join("mcp.json"),
                notes: vec!["Isolated under --home.".to_owned()],
            },
        },
        Scope::RealGlobal(home_dir) => {
            let var = |key: &str| {
                env::var_os(key)
                    .filter(|v| !v.is_empty())
                    .map(PathBuf::from)
            };
            match client {
                ClientKind::Openwork => PathResolution::UnsupportedInScope {
                    reason: "OpenWork has no separate global MCP file (server.json holds server settings, and runtime.sqlite is OpenWork v0.18.83's internal database). Pass `--project <WORKSPACE_DIR>` to wire an OpenWork workspace, or use `opencode --global` for the shared global ~/.config/opencode/opencode.json(c) fallback.".to_owned(),
                },
                ClientKind::Opencode => {
                    let path = if let Some(explicit) = var("OPENCODE_CONFIG") {
                        explicit
                    } else {
                        let dir = var("OPENCODE_CONFIG_DIR").unwrap_or_else(|| {
                            var("XDG_CONFIG_HOME")
                                .unwrap_or_else(|| home_dir.join(".config"))
                                .join("opencode")
                        });
                        let jsonc_path = dir.join("opencode.jsonc");
                        let json_path = dir.join("opencode.json");
                        if jsonc_path.exists() {
                            jsonc_path
                        } else if json_path.exists() {
                            json_path
                        } else {
                            jsonc_path
                        }
                    };
                    PathResolution::Target {
                        path,
                        notes: vec![
                            "Explicit --global target for OpenCode user config.".to_owned(),
                        ],
                    }
                }
                ClientKind::Claude => PathResolution::Target {
                    path: home_dir.join(".claude.json"),
                    notes: vec![
                        "Explicit --global target for Claude Code user config (~/.claude.json).".to_owned(),
                    ],
                },
                ClientKind::Codex => PathResolution::Target {
                    path: var("CODEX_HOME")
                        .unwrap_or_else(|| home_dir.join(".codex"))
                        .join("config.toml"),
                    notes: vec!["Explicit --global target for Codex user config.".to_owned()],
                },
                ClientKind::Gemini => PathResolution::Target {
                    path: var("GEMINI_CONFIG_DIR")
                        .unwrap_or_else(|| home_dir.join(".gemini"))
                        .join("settings.json"),
                    notes: vec!["Explicit --global target for Gemini CLI user config.".to_owned()],
                },
                ClientKind::Cursor => PathResolution::Target {
                    path: home_dir.join(".cursor").join("mcp.json"),
                    notes: vec!["Explicit --global target for Cursor user config.".to_owned()],
                },
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VerifiedOrigin {
    pub(crate) command: String,
    pub(crate) args: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EntryState {
    Absent,
    ManagedExact,
    ManagedUpdateable {
        existing_command: String,
        existing_args: Vec<String>,
    },
    Conflict {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EditOutcome {
    Added,
    Updated,
    AlreadyConnected,
    Removed,
    AlreadyDisconnected,
}

#[derive(Clone, Debug)]
pub(crate) struct PlannedEdit {
    pub(crate) outcome: EditOutcome,
    pub(crate) next_content: Option<String>,
    pub(crate) previous_spec: Option<ServerSpec>,
    pub(crate) notes: Vec<String>,
}

/// Inspect the current state of the `magpie-rust` MCP entry in `raw` (if the file exists).
pub(crate) fn inspect_entry(
    spec: &ServerSpec,
    raw: Option<&str>,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let Some(raw) = raw else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    if spec.client == ClientKind::Openwork && raw.starts_with('\u{feff}') {
        return Err(openwork_bom_error());
    }
    if raw.trim().is_empty() {
        return Ok((EntryState::Absent, Vec::new()));
    }
    match spec.client {
        ClientKind::Codex => inspect_codex_toml(spec, raw, verified_origin),
        ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
            inspect_standard_json(spec, raw, verified_origin)
        }
        ClientKind::Opencode => inspect_opencode_json(spec, raw, verified_origin),
        ClientKind::Openwork => inspect_openwork_json(spec, raw, verified_origin),
    }
}

pub(crate) fn openwork_bom_error() -> String {
    "UTF-8 BOM (EF BB BF) detected in OpenWork workspace config: upstream OpenWork v0.18.83 `readJsoncFile` does not strip UTF-8 BOM and marks the file `invalid` (ignoring all MCP servers). Remove the BOM losslessly before connecting, e.g. `python3 -c 'import pathlib, sys; p = pathlib.Path(sys.argv[1]); p.write_bytes(p.read_bytes().removeprefix(b\"\\xef\\xbb\\xbf\"))' <path>` (or save as UTF-8 without BOM in your editor).".to_owned()
}

/// Returns `true` when `raw` has no remaining user keys, servers, or comments.
pub(crate) fn has_no_user_content(client: ClientKind, raw: &str) -> bool {
    match client {
        ClientKind::Codex => {
            let body = raw.strip_prefix('\u{feff}').unwrap_or(raw);
            if body.contains('#') {
                return false;
            }
            body.trim().is_empty()
                || body
                    .parse::<DocumentMut>()
                    .ok()
                    .is_some_and(|doc| doc.is_empty())
        }
        _ => jsonc::has_no_user_content(raw),
    }
}

/// Plan a `connect` edit without writing to disk.
pub(crate) fn plan_connect(
    spec: &ServerSpec,
    raw: Option<&str>,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<PlannedEdit, String> {
    let (state, notes) = inspect_entry(spec, raw, verified_origin)?;
    match state {
        EntryState::Conflict { reason } => Err(format!(
            "conflict in {} config: {reason}",
            spec.client.as_str()
        )),
        EntryState::ManagedExact => Ok(PlannedEdit {
            outcome: EditOutcome::AlreadyConnected,
            next_content: None,
            previous_spec: None,
            notes,
        }),
        EntryState::Absent => {
            let next = apply_connect(spec, raw.unwrap_or(""))?;
            Ok(PlannedEdit {
                outcome: EditOutcome::Added,
                next_content: Some(next),
                previous_spec: None,
                notes,
            })
        }
        EntryState::ManagedUpdateable {
            existing_command,
            existing_args,
        } => {
            let next = apply_connect(spec, raw.unwrap_or(""))?;
            Ok(PlannedEdit {
                outcome: EditOutcome::Updated,
                next_content: Some(next),
                previous_spec: Some(ServerSpec {
                    client: spec.client,
                    binary: existing_command,
                    args: existing_args,
                }),
                notes,
            })
        }
    }
}

/// Surgically restore a previously updated binding back to `previous_spec` while preserving
/// concurrent user edits. Verifies first that `raw` still holds `current_spec` verbatim so we
/// never clobber a concurrent user edit made to the managed entry itself.
pub(crate) fn restore_updated_entry(
    current_spec: &ServerSpec,
    previous_spec: &ServerSpec,
    raw: &str,
) -> Result<String, String> {
    let current_origin = VerifiedOrigin {
        command: current_spec.binary.clone(),
        args: current_spec.args.clone(),
    };
    let (state, _) = inspect_entry(current_spec, Some(raw), Some(&current_origin))?;
    if state != EntryState::ManagedExact {
        return Err(
            "managed entry was modified concurrently; cannot safely restore previous binding"
                .to_owned(),
        );
    }
    apply_connect(previous_spec, raw)
}

/// Inspect the `magpie-rust` entry specifically for `disconnect`, allowing safe surgical undo
/// of a verified Magpie-Rust-managed entry even in a previously mixed flat/nested file, while
/// continuing to refuse removal of any unmanaged entry or UTF-8 BOM OpenWork config.
pub(crate) fn inspect_entry_for_disconnect(
    spec: &ServerSpec,
    raw: Option<&str>,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let Some(raw) = raw else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    if spec.client == ClientKind::Openwork && raw.starts_with('\u{feff}') {
        return Err(openwork_bom_error());
    }
    if raw.trim().is_empty() {
        return Ok((EntryState::Absent, Vec::new()));
    }
    match spec.client {
        ClientKind::Opencode => inspect_opencode_for_disconnect(spec, raw, verified_origin),
        ClientKind::Openwork => inspect_openwork_for_disconnect(spec, raw, verified_origin),
        _ => inspect_entry(spec, Some(raw), verified_origin),
    }
}

/// Plan a `disconnect` edit without writing to disk.
pub(crate) fn plan_disconnect(
    spec: &ServerSpec,
    raw: Option<&str>,
    keep_empty_container: bool,
    keep_empty_parent_mcp: bool,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<PlannedEdit, String> {
    let Some(raw) = raw else {
        return Ok(PlannedEdit {
            outcome: EditOutcome::AlreadyDisconnected,
            next_content: None,
            previous_spec: None,
            notes: Vec::new(),
        });
    };
    if raw.trim().is_empty() {
        return Ok(PlannedEdit {
            outcome: EditOutcome::AlreadyDisconnected,
            next_content: None,
            previous_spec: None,
            notes: Vec::new(),
        });
    }
    let (state, notes) = inspect_entry_for_disconnect(spec, Some(raw), verified_origin)?;
    match state {
        EntryState::Absent => Ok(PlannedEdit {
            outcome: EditOutcome::AlreadyDisconnected,
            next_content: None,
            previous_spec: None,
            notes,
        }),
        EntryState::Conflict { reason } => Err(format!(
            "refusing to remove unmanaged '{}' entry in {} config: {reason}",
            SERVER_ENTRY_KEY,
            spec.client.as_str()
        )),
        EntryState::ManagedExact => {
            let next = apply_disconnect(spec, raw, keep_empty_container, keep_empty_parent_mcp)?;
            Ok(PlannedEdit {
                outcome: EditOutcome::Removed,
                next_content: next,
                previous_spec: None,
                notes,
            })
        }
        EntryState::ManagedUpdateable { existing_args, .. } => {
            let existing_home = extract_home_arg(&existing_args);
            let requested_home = extract_home_arg(&spec.args);
            if existing_home != requested_home {
                return Err(home_mismatch_disconnect_error(
                    spec.client,
                    existing_home,
                    requested_home,
                ));
            }
            let next = apply_disconnect(spec, raw, keep_empty_container, keep_empty_parent_mcp)?;
            Ok(PlannedEdit {
                outcome: EditOutcome::Removed,
                next_content: next,
                previous_spec: None,
                notes,
            })
        }
    }
}

/// Inspects whether the client's parent MCP container already existed as a JSON object in `raw`
/// before our entry was added, returning `(container_existed, parent_mcp_existed)`.
pub(crate) fn existing_container_flags(client: ClientKind, raw: Option<&str>) -> (bool, bool) {
    let Some(raw) = raw else {
        return (false, false);
    };
    if client == ClientKind::Codex || raw.trim().is_empty() {
        return (false, false);
    }
    let Ok(val) = jsonc::parse_value(raw) else {
        return (false, false);
    };
    match client {
        ClientKind::Openwork => (val.get("mcp").is_some_and(Value::is_object), false),
        ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
            (val.get("mcpServers").is_some_and(Value::is_object), false)
        }
        ClientKind::Opencode => {
            let has_mcp = val.get("mcp").is_some_and(Value::is_object);
            let has_servers = val
                .get("mcp")
                .and_then(|m| m.get("servers"))
                .is_some_and(Value::is_object);
            (has_servers, has_mcp)
        }
        ClientKind::Codex => (false, false),
    }
}

/// Dedicated MCP-only files (Claude `.mcp.json` and Cursor `mcp.json`) require the
/// top-level `"mcpServers"` object to remain present even when empty (e.g., Claude Code's
/// `.mcp.json` schema rejects `{}` without `mcpServers`).
pub(crate) fn keep_empty_container_for(client: ClientKind, scope: &Scope) -> bool {
    matches!(
        (client, scope),
        (ClientKind::Claude, Scope::Project(_)) | (ClientKind::Cursor, _)
    )
}

fn extract_home_arg(args: &[String]) -> Option<&str> {
    match args {
        [flag, dir, ..] if flag == "--home" && !dir.is_empty() => Some(dir.as_str()),
        _ => None,
    }
}

fn home_mismatch_disconnect_error(
    client: ClientKind,
    existing_home: Option<&str>,
    requested_home: Option<&str>,
) -> String {
    match (existing_home, requested_home) {
        (Some(orig), Some(req)) => format!(
            "refusing to disconnect '{}' entry in {} config: it is bound to `--home {}`, not `--home {}`. Switch back to the original home by running disconnect with `--home {}` (or run `connect` with `--home {}` first to migrate this project).",
            SERVER_ENTRY_KEY,
            client.as_str(),
            orig,
            req,
            super::shell_quote(orig),
            super::shell_quote(req),
        ),
        (Some(orig), None) => format!(
            "refusing to disconnect '{}' entry in {} config: it is bound to `--home {}`, not the default home (no `--home`). Switch back to the original home by running disconnect with `--home {}` (or run `connect` without `--home` first to migrate this project).",
            SERVER_ENTRY_KEY,
            client.as_str(),
            orig,
            super::shell_quote(orig),
        ),
        (None, Some(req)) => format!(
            "refusing to disconnect '{}' entry in {} config: it is bound to the default home (no `--home`), not `--home {}`. Switch back by running disconnect without `--home` (or run `connect` with `--home {}` first to migrate this project).",
            SERVER_ENTRY_KEY,
            client.as_str(),
            req,
            super::shell_quote(req),
        ),
        (None, None) => unreachable!("called only when existing_home != requested_home"),
    }
}

fn matches_managed_args(args: &[String], client: ClientKind) -> bool {
    let expected = client.as_str();
    match args {
        [a, b, c, d] => a == "mcp" && b == "serve" && c == "--client" && d == expected,
        [h, dir, a, b, c, d] => {
            h == "--home"
                && !dir.is_empty()
                && a == "mcp"
                && b == "serve"
                && c == "--client"
                && d == expected
        }
        _ => false,
    }
}

fn classify_command_and_args(
    spec: &ServerSpec,
    command: &str,
    args: &[String],
    verified_origin: Option<&VerifiedOrigin>,
) -> EntryState {
    let verified_matches =
        verified_origin.is_some_and(|origin| origin.command == command && origin.args == args);
    if verified_matches {
        if command == spec.binary && args == spec.args {
            return EntryState::ManagedExact;
        }
        if matches_managed_args(args, spec.client) {
            return EntryState::ManagedUpdateable {
                existing_command: command.to_owned(),
                existing_args: args.to_vec(),
            };
        }
    }
    let hint = if command == spec.binary && args == spec.args {
        " (no Magpie-Rust binding record exists for this file; refusing to auto-claim or remove a manually written entry)"
            .to_owned()
    } else if matches_managed_args(args, spec.client) {
        format!(
            " (no matching Magpie-Rust binding record exists for this entry; refusing to auto-claim, overwrite, or remove an unmanaged entry for client '{}')",
            spec.client.as_str()
        )
    } else {
        String::new()
    };
    EntryState::Conflict {
        reason: format!(
            "existing '{}' entry points to `{command}` with args {args:?}, which does not match a Magpie-Rust-managed binding for `{}` ({}){}",
            SERVER_ENTRY_KEY,
            spec.binary,
            spec.client.as_str(),
            hint
        ),
    }
}

fn inspect_standard_json(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let root = jsonc::parse_value(raw)?;
    let Some(obj) = root.as_object() else {
        return Err("expected top-level JSON object".to_owned());
    };
    let Some(servers_val) = obj.get("mcpServers") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(servers) = servers_val.as_object() else {
        return Err("expected `mcpServers` to be a JSON object".to_owned());
    };
    let Some(entry) = servers.get(SERVER_ENTRY_KEY) else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    Ok((
        classify_standard_json_entry(spec, entry, verified_origin),
        Vec::new(),
    ))
}

fn classify_standard_json_entry(
    spec: &ServerSpec,
    entry: &Value,
    verified_origin: Option<&VerifiedOrigin>,
) -> EntryState {
    let Some(map) = entry.as_object() else {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry is not a JSON object"),
        };
    };
    if map.len() != 2 || !map.contains_key("command") || !map.contains_key("args") {
        return EntryState::Conflict {
            reason: format!(
                "existing '{SERVER_ENTRY_KEY}' entry contains custom or unexpected keys (refusing to overwrite)"
            ),
        };
    }
    let Some(command) = map.get("command").and_then(Value::as_str) else {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry has non-string `command`"),
        };
    };
    let Some(args_val) = map.get("args").and_then(Value::as_array) else {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry has non-array `args`"),
        };
    };
    let mut args = Vec::with_capacity(args_val.len());
    for item in args_val {
        let Some(s) = item.as_str() else {
            return EntryState::Conflict {
                reason: format!("existing '{SERVER_ENTRY_KEY}' entry has non-string arg"),
            };
        };
        args.push(s.to_owned());
    }
    classify_command_and_args(spec, command, &args, verified_origin)
}

fn classify_opencode_entry(
    spec: &ServerSpec,
    entry: &Value,
    verified_origin: Option<&VerifiedOrigin>,
) -> EntryState {
    let Some(map) = entry.as_object() else {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry is not a JSON object"),
        };
    };
    if map.len() != 2 || map.get("type").and_then(Value::as_str) != Some("local") {
        return EntryState::Conflict {
            reason: format!(
                "existing '{SERVER_ENTRY_KEY}' entry has custom keys or non-local type (refusing to overwrite)"
            ),
        };
    }
    let Some(cmd_arr) = map.get("command").and_then(Value::as_array) else {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry has non-array `command`"),
        };
    };
    if cmd_arr.is_empty() {
        return EntryState::Conflict {
            reason: format!("existing '{SERVER_ENTRY_KEY}' entry has empty `command`"),
        };
    }
    let mut parts = Vec::with_capacity(cmd_arr.len());
    for item in cmd_arr {
        let Some(s) = item.as_str() else {
            return EntryState::Conflict {
                reason: format!("existing '{SERVER_ENTRY_KEY}' entry has non-string command part"),
            };
        };
        parts.push(s.to_owned());
    }
    classify_command_and_args(spec, &parts[0], &parts[1..], verified_origin)
}

fn is_nested_servers_map(value: &Value) -> bool {
    value.as_object().is_some_and(|obj| {
        // In a nested map even "type" or "url" may name a server.
        // A flat server instead has a scalar type/url or array command.
        ["type", "command", "url", "enabled"]
            .iter()
            .all(|field| obj.get(*field).is_none_or(Value::is_object))
    })
}

fn inspect_opencode_json(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let root = jsonc::parse_value(raw)?;
    let Some(obj) = root.as_object() else {
        return Err("expected top-level JSON object".to_owned());
    };
    let Some(mcp_val) = obj.get("mcp") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(mcp) = mcp_val.as_object() else {
        return Err("expected `mcp` to be a JSON object".to_owned());
    };
    if let Some(flat_entry) = mcp.get(SERVER_ENTRY_KEY) {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "found flat `mcp.{SERVER_ENTRY_KEY}` (OpenWork / legacy OpenCode v1 layout: {flat_entry}); refusing to duplicate under `mcp.servers.{SERVER_ENTRY_KEY}`"
                ),
            },
            Vec::new(),
        ));
    }
    let flat_keys: Vec<&str> = mcp
        .keys()
        .filter(|k| k.as_str() != "servers")
        .map(String::as_str)
        .collect();
    if !flat_keys.is_empty() {
        let listed = flat_keys
            .iter()
            .map(|k| format!("`mcp.{k}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let has_managed_nested = mcp
            .get("servers")
            .filter(|v| is_nested_servers_map(v))
            .and_then(Value::as_object)
            .and_then(|servers| servers.get(SERVER_ENTRY_KEY))
            .is_some_and(|entry| {
                matches!(
                    classify_opencode_entry(spec, entry, verified_origin),
                    EntryState::ManagedExact | EntryState::ManagedUpdateable { .. }
                )
            });
        let reason = if has_managed_nested {
            format!(
                "found flat {listed} alongside nested `mcp.servers.{SERVER_ENTRY_KEY}` (mixed flat/nested layout breaks OpenWork v0.18.83); refusing to write or update in this mixed file. Run `magpie-rust mcp-client disconnect opencode` for this scope to safely remove only the managed `mcp.servers.{SERVER_ENTRY_KEY}` entry and restore the flat config."
            )
        } else {
            format!(
                "found flat {listed} (OpenWork / OpenCode flat `mcp.<name>` layout); refusing to mix OpenCode v2 nested `mcp.servers.{SERVER_ENTRY_KEY}` into the same file because upstream OpenWork v0.18.83 treats `servers` as a bogus MCP entry and mixing flat/nested layouts is ambiguous. Use `openwork --project <DIR>`, a dedicated OpenCode v2 config file, or `opencode --home <DIR>`."
            )
        };
        return Ok((EntryState::Conflict { reason }, Vec::new()));
    }
    let Some(servers_val) = mcp.get("servers") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    if !servers_val.is_object() {
        return Err("expected `mcp.servers` to be a JSON object map of servers".to_owned());
    }
    if !is_nested_servers_map(servers_val) {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "found flat `mcp.servers` server entry (OpenWork / OpenCode flat `mcp.<name>` layout); refusing to mix OpenCode v2 nested `mcp.servers.{SERVER_ENTRY_KEY}` into the same file."
                ),
            },
            Vec::new(),
        ));
    }
    let servers = servers_val.as_object().expect("checked above");
    let Some(entry) = servers.get(SERVER_ENTRY_KEY) else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    Ok((
        classify_opencode_entry(spec, entry, verified_origin),
        Vec::new(),
    ))
}

fn inspect_opencode_for_disconnect(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let root = jsonc::parse_value(raw)?;
    let Some(obj) = root.as_object() else {
        return Err("expected top-level JSON object".to_owned());
    };
    let Some(mcp_val) = obj.get("mcp") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(mcp) = mcp_val.as_object() else {
        return Err("expected `mcp` to be a JSON object".to_owned());
    };
    if let Some(servers_val) = mcp.get("servers") {
        if !servers_val.is_object() {
            return Err("expected `mcp.servers` to be a JSON object map of servers".to_owned());
        }
        if is_nested_servers_map(servers_val) {
            let servers = servers_val.as_object().expect("checked above");
            if let Some(entry) = servers.get(SERVER_ENTRY_KEY) {
                return Ok((
                    classify_opencode_entry(spec, entry, verified_origin),
                    Vec::new(),
                ));
            }
        }
    }
    if let Some(flat_entry) = mcp.get(SERVER_ENTRY_KEY) {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "found flat `mcp.{SERVER_ENTRY_KEY}` (OpenWork / legacy OpenCode v1 layout: {flat_entry}); refusing to remove flat OpenWork entry via `opencode`"
                ),
            },
            Vec::new(),
        ));
    }
    Ok((EntryState::Absent, Vec::new()))
}

fn inspect_openwork_for_disconnect(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    if raw.starts_with('\u{feff}') {
        return Err(openwork_bom_error());
    }
    let root = jsonc::parse_value(raw)?;
    let Some(obj) = root.as_object() else {
        return Err("expected top-level JSON object".to_owned());
    };
    let Some(mcp_val) = obj.get("mcp") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(mcp) = mcp_val.as_object() else {
        return Err("expected `mcp` to be a JSON object".to_owned());
    };
    if let Some(entry) = mcp.get(SERVER_ENTRY_KEY) {
        return Ok((
            classify_opencode_entry(spec, entry, verified_origin),
            Vec::new(),
        ));
    }
    if let Some(servers_val) = mcp.get("servers")
        && is_nested_servers_map(servers_val)
        && servers_val
            .as_object()
            .is_some_and(|servers| servers.contains_key(SERVER_ENTRY_KEY))
    {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "found OpenCode v2 nested `mcp.servers.{SERVER_ENTRY_KEY}` in this workspace config; run `disconnect opencode` to remove the OpenCode entry"
                ),
            },
            Vec::new(),
        ));
    }
    Ok((EntryState::Absent, Vec::new()))
}

fn inspect_openwork_json(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    if raw.starts_with('\u{feff}') {
        return Err(openwork_bom_error());
    }
    let root = jsonc::parse_value(raw)?;
    let Some(obj) = root.as_object() else {
        return Err("expected top-level JSON object".to_owned());
    };
    let Some(mcp_val) = obj.get("mcp") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(mcp) = mcp_val.as_object() else {
        return Err("expected `mcp` to be a JSON object".to_owned());
    };
    if let Some(servers_val) = mcp.get("servers")
        && is_nested_servers_map(servers_val)
    {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "found OpenCode v2 nested `mcp.servers` map in this workspace config; upstream OpenWork v0.18.83 `getMcpConfig` enumerates object keys directly under `mcp` without unpacking `mcp.servers` (mixing flat `mcp.{SERVER_ENTRY_KEY}` here would expose `servers` as a bogus MCP entry). Use a flat OpenWork workspace file or bind `opencode` instead."
                ),
            },
            Vec::new(),
        ));
    }
    let Some(entry) = mcp.get(SERVER_ENTRY_KEY) else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    Ok((
        classify_opencode_entry(spec, entry, verified_origin),
        Vec::new(),
    ))
}

fn inspect_codex_toml(
    spec: &ServerSpec,
    raw: &str,
    verified_origin: Option<&VerifiedOrigin>,
) -> Result<(EntryState, Vec<String>), String> {
    let body = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let doc = body
        .parse::<DocumentMut>()
        .map_err(|e| format!("invalid Codex TOML: {e}"))?;
    let Some(servers_item) = doc.get("mcp_servers") else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(servers) = servers_item.as_table_like() else {
        return Err("expected `[mcp_servers]` to be a TOML table".to_owned());
    };
    let Some(entry) = servers.get(SERVER_ENTRY_KEY) else {
        return Ok((EntryState::Absent, Vec::new()));
    };
    let Some(table) = entry.as_table_like() else {
        return Ok((
            EntryState::Conflict {
                reason: format!("existing `mcp_servers.{SERVER_ENTRY_KEY}` is not a TOML table"),
            },
            Vec::new(),
        ));
    };
    if table.len() != 2 || !table.contains_key("command") || !table.contains_key("args") {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "existing `mcp_servers.{SERVER_ENTRY_KEY}` contains custom or unexpected keys (refusing to overwrite)"
                ),
            },
            Vec::new(),
        ));
    }
    let Some(command) = table.get("command").and_then(Item::as_str) else {
        return Ok((
            EntryState::Conflict {
                reason: format!(
                    "existing `mcp_servers.{SERVER_ENTRY_KEY}` has non-string `command`"
                ),
            },
            Vec::new(),
        ));
    };
    let Some(arr) = table
        .get("args")
        .and_then(Item::as_value)
        .and_then(toml_edit::Value::as_array)
    else {
        return Ok((
            EntryState::Conflict {
                reason: format!("existing `mcp_servers.{SERVER_ENTRY_KEY}` has non-array `args`"),
            },
            Vec::new(),
        ));
    };
    let mut args = Vec::with_capacity(arr.len());
    for item in arr.iter() {
        let Some(s) = item.as_str() else {
            return Ok((
                EntryState::Conflict {
                    reason: format!("existing `mcp_servers.{SERVER_ENTRY_KEY}` has non-string arg"),
                },
                Vec::new(),
            ));
        };
        args.push(s.to_owned());
    }
    Ok((
        classify_command_and_args(spec, command, &args, verified_origin),
        Vec::new(),
    ))
}

fn apply_connect(spec: &ServerSpec, raw: &str) -> Result<String, String> {
    match spec.client {
        ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
            let entry = json!({
                "command": spec.binary,
                "args": spec.args,
            });
            jsonc::set_path(raw, &["mcpServers", SERVER_ENTRY_KEY], &entry)
        }
        ClientKind::Opencode => {
            let entry = json!({
                "type": "local",
                "command": spec.argv(),
            });
            jsonc::set_path(raw, &["mcp", "servers", SERVER_ENTRY_KEY], &entry)
        }
        ClientKind::Openwork => {
            let entry = json!({
                "type": "local",
                "command": spec.argv(),
            });
            jsonc::set_path(raw, &["mcp", SERVER_ENTRY_KEY], &entry)
        }
        ClientKind::Codex => apply_codex_connect(spec, raw),
    }
}

fn apply_disconnect(
    spec: &ServerSpec,
    raw: &str,
    keep_empty_container: bool,
    keep_empty_parent_mcp: bool,
) -> Result<Option<String>, String> {
    match spec.client {
        ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
            let min_kept = usize::from(keep_empty_container);
            jsonc::remove_path_keeping_depth(raw, &["mcpServers", SERVER_ENTRY_KEY], min_kept)
        }
        ClientKind::Opencode => {
            let min_kept = if keep_empty_container {
                2
            } else if keep_empty_parent_mcp {
                1
            } else {
                0
            };
            jsonc::remove_path_keeping_depth(raw, &["mcp", "servers", SERVER_ENTRY_KEY], min_kept)
        }
        ClientKind::Openwork => {
            let min_kept = usize::from(keep_empty_container);
            jsonc::remove_path_keeping_depth(raw, &["mcp", SERVER_ENTRY_KEY], min_kept)
        }
        ClientKind::Codex => apply_codex_disconnect(raw),
    }
}

fn apply_codex_connect(spec: &ServerSpec, raw: &str) -> Result<String, String> {
    let (has_bom, body) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let crlf = body.contains("\r\n");
    let normalized = if crlf {
        body.replace("\r\n", "\n")
    } else {
        body.to_owned()
    };
    let mut doc = normalized
        .parse::<DocumentMut>()
        .map_err(|e| format!("invalid Codex TOML: {e}"))?;

    if !doc.contains_key("mcp_servers") {
        let mut servers = Table::new();
        servers.set_implicit(true);
        doc["mcp_servers"] = Item::Table(servers);
    }
    let servers = doc["mcp_servers"]
        .as_table_like_mut()
        .ok_or_else(|| "expected `[mcp_servers]` to be a TOML table".to_owned())?;

    let args_array: Array = spec.args.iter().map(String::as_str).collect();
    if let Some(existing) = servers
        .get_mut(SERVER_ENTRY_KEY)
        .and_then(Item::as_table_like_mut)
    {
        // Update in place so comments and formatting inside `[mcp_servers.magpie-rust]` survive.
        set_toml_value_preserving_decor(
            existing,
            "command",
            toml_edit::Value::from(spec.binary.as_str()),
        );
        set_toml_value_preserving_decor(existing, "args", toml_edit::Value::Array(args_array));
    } else {
        let mut entry = Table::new();
        entry["command"] = toml_edit::value(spec.binary.as_str());
        entry["args"] = toml_edit::value(args_array);
        servers.insert(SERVER_ENTRY_KEY, Item::Table(entry));
    }

    let mut rendered = doc.to_string();
    if !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    // Verify round-trip parse.
    rendered
        .parse::<DocumentMut>()
        .map_err(|e| format!("internal Codex TOML verification failed: {e}"))?;

    if crlf {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if has_bom {
        rendered.insert(0, '\u{feff}');
    }
    Ok(rendered)
}

fn set_toml_value_preserving_decor(
    table: &mut dyn toml_edit::TableLike,
    key: &str,
    mut next_val: toml_edit::Value,
) {
    if let Some(slot) = table.get_mut(key) {
        if let Some(existing_val) = slot.as_value() {
            *next_val.decor_mut() = existing_val.decor().clone();
            if let Some(old_arr) = existing_val.as_array()
                && let Some(new_arr) = next_val.as_array_mut()
            {
                let mut inner_comments = Vec::new();
                extract_toml_array_comments(old_arr, &mut inner_comments);
                if !inner_comments.is_empty() {
                    if let Some(first) = new_arr.get_mut(0) {
                        let mut prefix = String::from("\n");
                        for c in &inner_comments {
                            prefix.push_str("  ");
                            prefix.push_str(c);
                            prefix.push('\n');
                        }
                        prefix.push_str("  ");
                        first.decor_mut().set_prefix(prefix);
                        for idx in 1..new_arr.len() {
                            if let Some(elem) = new_arr.get_mut(idx) {
                                elem.decor_mut().set_prefix("\n  ");
                            }
                        }
                        new_arr.set_trailing_comma(true);
                        new_arr.set_trailing("\n");
                    } else {
                        let mut trailing = String::from("\n");
                        for c in &inner_comments {
                            trailing.push_str("  ");
                            trailing.push_str(c);
                            trailing.push('\n');
                        }
                        new_arr.set_trailing(trailing);
                    }
                }
            }
        }
        *slot = Item::Value(next_val);
    } else {
        table.insert(key, Item::Value(next_val));
    }
}

fn collect_toml_comment_lines(decor_str: Option<&str>, out: &mut Vec<String>) {
    let Some(s) = decor_str else {
        return;
    };
    for line in s.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            out.push(trimmed.to_owned());
        }
    }
}

fn extract_toml_array_comments(arr: &Array, out: &mut Vec<String>) {
    for elem in arr.iter() {
        collect_toml_comment_lines(elem.decor().prefix().and_then(|r| r.as_str()), out);
        collect_toml_comment_lines(elem.decor().suffix().and_then(|r| r.as_str()), out);
    }
    collect_toml_comment_lines(arr.trailing().as_str(), out);
}

fn extract_toml_item_comments(item: &Item) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(table) = item.as_table() {
        collect_toml_comment_lines(table.decor().prefix().and_then(|r| r.as_str()), &mut out);
        collect_toml_comment_lines(table.decor().suffix().and_then(|r| r.as_str()), &mut out);
        for (k, v) in table.iter() {
            if let Some(key) = table.key(k) {
                collect_toml_comment_lines(
                    key.leaf_decor().prefix().and_then(|r| r.as_str()),
                    &mut out,
                );
                collect_toml_comment_lines(
                    key.leaf_decor().suffix().and_then(|r| r.as_str()),
                    &mut out,
                );
            }
            if let Some(val) = v.as_value() {
                collect_toml_comment_lines(val.decor().prefix().and_then(|r| r.as_str()), &mut out);
                collect_toml_comment_lines(val.decor().suffix().and_then(|r| r.as_str()), &mut out);
                if let Some(arr) = val.as_array() {
                    extract_toml_array_comments(arr, &mut out);
                }
            }
        }
    } else if let Some(val) = item.as_value() {
        collect_toml_comment_lines(val.decor().prefix().and_then(|r| r.as_str()), &mut out);
        collect_toml_comment_lines(val.decor().suffix().and_then(|r| r.as_str()), &mut out);
        if let Some(arr) = val.as_array() {
            extract_toml_array_comments(arr, &mut out);
        }
        if let Some(inline) = val.as_inline_table() {
            for (k, v) in inline.iter() {
                if let Some(key) = inline.key(k) {
                    collect_toml_comment_lines(
                        key.leaf_decor().prefix().and_then(|r| r.as_str()),
                        &mut out,
                    );
                    collect_toml_comment_lines(
                        key.leaf_decor().suffix().and_then(|r| r.as_str()),
                        &mut out,
                    );
                }
                collect_toml_comment_lines(v.decor().prefix().and_then(|r| r.as_str()), &mut out);
                collect_toml_comment_lines(v.decor().suffix().and_then(|r| r.as_str()), &mut out);
                if let Some(arr) = v.as_array() {
                    extract_toml_array_comments(arr, &mut out);
                }
            }
        }
    }
    out
}

fn apply_codex_disconnect(raw: &str) -> Result<Option<String>, String> {
    let (has_bom, body) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let crlf = body.contains("\r\n");
    let normalized = if crlf {
        body.replace("\r\n", "\n")
    } else {
        body.to_owned()
    };
    let mut doc = normalized
        .parse::<DocumentMut>()
        .map_err(|e| format!("invalid Codex TOML: {e}"))?;
    let Some(servers) = doc.get_mut("mcp_servers").and_then(Item::as_table_like_mut) else {
        return Ok(None);
    };
    let Some(removed_item) = servers.remove(SERVER_ENTRY_KEY) else {
        return Ok(None);
    };
    let preserved_comments = extract_toml_item_comments(&removed_item);
    let prune_parent = doc
        .get("mcp_servers")
        .and_then(Item::as_table)
        .is_some_and(|t| {
            t.is_empty()
                && t.decor()
                    .prefix()
                    .and_then(|p| p.as_str())
                    .is_none_or(|s| !s.contains('#'))
                && t.decor()
                    .suffix()
                    .and_then(|s| s.as_str())
                    .is_none_or(|s| !s.contains('#'))
        });
    if prune_parent {
        doc.remove("mcp_servers");
    }

    let mut rendered = doc.to_string();
    if !preserved_comments.is_empty() {
        if !rendered.is_empty() && !rendered.ends_with('\n') {
            rendered.push('\n');
        }
        for comment in preserved_comments {
            rendered.push_str(&comment);
            rendered.push('\n');
        }
    }
    if !rendered.is_empty() && !rendered.ends_with('\n') {
        rendered.push('\n');
    }
    rendered
        .parse::<DocumentMut>()
        .map_err(|e| format!("internal Codex TOML verification failed: {e}"))?;

    if crlf {
        rendered = rendered.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if has_bom {
        rendered.insert(0, '\u{feff}');
    }
    Ok(Some(rendered))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(client: ClientKind) -> ServerSpec {
        ServerSpec::new(client, "/opt/bin/magpie-rust".to_owned(), None)
    }

    fn origin_for(spec: &ServerSpec) -> VerifiedOrigin {
        VerifiedOrigin {
            command: spec.binary.clone(),
            args: spec.args.clone(),
        }
    }

    #[test]
    fn codex_preserves_comments_proxy_fields_crlf_and_subsequent_edits() {
        let raw = "# user header\r\nmodel = \"o3\"\r\nmodel_provider = \"magpie-rust\"\r\n\r\n[model_providers.magpie-rust]\r\nname = \"Magpie-Rust\"\r\nbase_url = \"http://127.0.0.1:8787/v1\"\r\n\r\n[mcp_servers.own]\r\ncommand = \"my-mcp\"\r\nargs = [\"serve\"]\r\n";
        let s = spec(ClientKind::Codex);
        let orig_s = origin_for(&s);
        let plan = plan_connect(&s, Some(raw), None).unwrap();
        assert_eq!(plan.outcome, EditOutcome::Added);
        let connected = plan.next_content.unwrap();
        assert!(connected.contains("\r\n"));
        assert!(!connected.replace("\r\n", "").contains('\n'));
        assert!(connected.contains("# user header"));
        assert!(connected.contains("[model_providers.magpie-rust]"));
        assert!(connected.contains("[mcp_servers.own]"));
        assert!(connected.contains("[mcp_servers.magpie-rust]"));
        assert!(!connected.contains("approval_policy"));

        // Second connect is idempotent when verified provenance matches.
        let second = plan_connect(&s, Some(&connected), Some(&orig_s)).unwrap();
        assert_eq!(second.outcome, EditOutcome::AlreadyConnected);
        assert!(second.next_content.is_none());

        // Subsequent user edit + table-level comment + comments INSIDE `args = [...]`
        // survive update, rollback, AND disconnect!
        let with_inner_comment = connected
            .replace("model = \"o3\"", "model = \"gpt-5\"")
            .replace(
                "[mcp_servers.magpie-rust]\r\n",
                "[mcp_servers.magpie-rust]\r\n# added inside managed table\r\n",
            )
            .replace(
                "args = [\"mcp\", \"serve\", \"--client\", \"codex\"]",
                "args = [\r\n  # inner-array-note\r\n  \"mcp\", # inline-arg-note\r\n  \"serve\",\r\n  \"--client\",\r\n  \"codex\",\r\n  # trailing-array-note\r\n]",
            );
        let s_new = ServerSpec::new(
            ClientKind::Codex,
            "/opt/bin/magpie-rust".to_owned(),
            Some(Path::new("/tmp/new-home")),
        );
        let orig_new = origin_for(&s_new);
        let updated = plan_connect(&s_new, Some(&with_inner_comment), Some(&orig_s))
            .unwrap()
            .next_content
            .unwrap();
        assert!(
            updated.contains("# added inside managed table"),
            "{updated}"
        );
        assert!(updated.contains("# inner-array-note"), "{updated}");
        assert!(updated.contains("# inline-arg-note"), "{updated}");
        assert!(updated.contains("# trailing-array-note"), "{updated}");
        assert!(updated.contains("/tmp/new-home"), "{updated}");

        // Surgical rollback back to `s` also preserves every comment inside `args`!
        let rolled_back = restore_updated_entry(&s_new, &s, &updated).unwrap();
        assert!(
            rolled_back.contains("# added inside managed table"),
            "{rolled_back}"
        );
        assert!(rolled_back.contains("# inner-array-note"), "{rolled_back}");
        assert!(rolled_back.contains("# inline-arg-note"), "{rolled_back}");
        assert!(
            rolled_back.contains("# trailing-array-note"),
            "{rolled_back}"
        );
        assert!(!rolled_back.contains("/tmp/new-home"), "{rolled_back}");

        let disc = plan_disconnect(&s_new, Some(&updated), false, false, Some(&orig_new)).unwrap();
        assert_eq!(disc.outcome, EditOutcome::Removed);
        let disconnected = disc.next_content.unwrap();
        assert!(disconnected.contains("model = \"gpt-5\""));
        assert!(disconnected.contains("# user header"));
        assert!(
            disconnected.contains("# added inside managed table"),
            "{disconnected}"
        );
        assert!(
            disconnected.contains("# inner-array-note"),
            "{disconnected}"
        );
        assert!(disconnected.contains("# inline-arg-note"), "{disconnected}");
        assert!(
            disconnected.contains("# trailing-array-note"),
            "{disconnected}"
        );
        assert!(disconnected.contains("[model_providers.magpie-rust]"));
        assert!(disconnected.contains("[mcp_servers.own]"));
        assert!(!disconnected.contains("mcp_servers.magpie-rust"));
        assert!(disconnected.contains("\r\n"));
    }

    #[test]
    fn handwritten_exact_match_without_binding_record_is_never_claimed_or_removed() {
        for client in ClientKind::ALL {
            let s = spec(client);
            let handwritten = plan_connect(&s, None, None).unwrap().next_content.unwrap();
            let (state, _) = inspect_entry(&s, Some(&handwritten), None).unwrap();
            assert!(
                matches!(state, EntryState::Conflict { .. }),
                "{client:?}: expected Conflict without binding record, got {state:?}"
            );
            assert!(
                plan_connect(&s, Some(&handwritten), None).is_err(),
                "{client:?}: connect must not auto-claim hand-written entry"
            );
            assert!(
                plan_disconnect(&s, Some(&handwritten), false, false, None).is_err(),
                "{client:?}: disconnect must not remove hand-written entry"
            );
        }
    }

    #[test]
    fn gemini_omits_trust_auto_approval() {
        let s = spec(ClientKind::Gemini);
        let plan = plan_connect(&s, None, None).unwrap();
        let text = plan.next_content.unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        let entry = &parsed["mcpServers"]["magpie-rust"];
        assert_eq!(entry["command"], "/opt/bin/magpie-rust");
        assert_eq!(entry["args"], json!(["mcp", "serve", "--client", "gemini"]));
        assert!(entry.get("trust").is_none());
    }

    #[test]
    fn rejects_same_name_conflict_without_overwriting() {
        let raw = r#"{"mcpServers":{"magpie-rust":{"command":"user-custom","args":["--run"]}}}"#;
        let s = spec(ClientKind::Claude);
        let err = plan_connect(&s, Some(raw), None).unwrap_err();
        assert!(err.contains("conflict"));
        let disc_err = plan_disconnect(&s, Some(raw), false, false, None).unwrap_err();
        assert!(disc_err.contains("unmanaged"));
    }

    #[test]
    fn openwork_uses_flat_mcp_and_opencode_uses_v2_servers() {
        let ow = plan_connect(&spec(ClientKind::Openwork), None, None)
            .unwrap()
            .next_content
            .unwrap();
        let ow_val = jsonc::parse_value(&ow).unwrap();
        assert_eq!(ow_val["mcp"]["magpie-rust"]["type"], "local");
        assert!(ow_val["mcp"].get("servers").is_none());

        let oc = plan_connect(&spec(ClientKind::Opencode), None, None)
            .unwrap()
            .next_content
            .unwrap();
        let oc_val = jsonc::parse_value(&oc).unwrap();
        assert_eq!(oc_val["mcp"]["servers"]["magpie-rust"]["type"], "local");
        assert!(oc_val["mcp"].get("magpie-rust").is_none());
    }

    #[test]
    fn rejects_different_binary_with_same_basename_but_allows_verified_origin_migration() {
        let raw = r#"{"mcpServers":{"magpie-rust":{"command":"/different/magpie-rust","args":["mcp","serve","--client","claude"]}}}"#;
        let s = spec(ClientKind::Claude);
        let (state, _) = inspect_entry(&s, Some(raw), None).unwrap();
        assert!(
            matches!(state, EntryState::Conflict { .. }),
            "state: {state:?}"
        );
        assert!(plan_connect(&s, Some(raw), None).is_err());
        assert!(plan_disconnect(&s, Some(raw), false, false, None).is_err());

        // With verified binding provenance (e.g. upgraded Homebrew Cellar path), migration succeeds!
        let verified = VerifiedOrigin {
            command: "/different/magpie-rust".to_owned(),
            args: vec![
                "mcp".to_owned(),
                "serve".to_owned(),
                "--client".to_owned(),
                "claude".to_owned(),
            ],
        };
        let plan = plan_connect(&s, Some(raw), Some(&verified)).unwrap();
        assert_eq!(plan.outcome, EditOutcome::Updated);
        assert_eq!(
            plan.previous_spec.as_ref().map(|p| p.binary.as_str()),
            Some("/different/magpie-rust")
        );
    }

    #[test]
    fn openwork_rejects_utf8_bom_and_nested_mcp_servers() {
        let s = spec(ClientKind::Openwork);
        let bom_raw = "\u{feff}{\n  \"mcp\": {\n    \"magpie-rust\": {\n      \"type\": \"local\",\n      \"command\": [\"/opt/bin/magpie-rust\", \"mcp\", \"serve\", \"--client\", \"openwork\"]\n    }\n  }\n}\n";
        let err = inspect_entry(&s, Some(bom_raw), None).unwrap_err();
        assert!(err.contains("UTF-8 BOM"), "err: {err}");
        assert!(plan_connect(&s, Some(bom_raw), None).is_err());
        assert!(plan_disconnect(&s, Some(bom_raw), false, false, None).is_err());

        let nested_raw = "{\n  \"mcp\": {\n    \"servers\": {\n      \"existing\": {\n        \"type\": \"local\",\n        \"command\": [\"other\"]\n      }\n    }\n  }\n}\n";
        let (state, _) = inspect_entry(&s, Some(nested_raw), None).unwrap();
        assert!(matches!(state, EntryState::Conflict { .. }));
        assert!(plan_connect(&s, Some(nested_raw), None).is_err());
    }

    #[test]
    fn opencode_rejects_flat_mcp_entries_and_allows_verified_mixed_disconnect() {
        let s = spec(ClientKind::Opencode);
        let orig_s = origin_for(&s);

        // 1. Flat local, remote, disabled, and literal `"servers"` flat entries must all be
        //    rejected on inspect/connect while returning AlreadyDisconnected when magpie-rust is absent.
        for flat_raw in [
            "{\n  // flat local\n  \"mcp\": {\n    \"user-local\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"]\n    }\n  }\n}\n",
            "{\n  \"mcp\": {\n    \"remote-srv\": {\n      \"type\": \"remote\",\n      \"url\": \"http://127.0.0.1:9999/mcp\"\n    }\n  }\n}\n",
            "{\n  \"mcp\": {\n    \"disabled-srv\": {\n      \"enabled\": false\n    }\n  }\n}\n",
            "{\n  \"mcp\": {\n    \"servers\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"literal-servers\"]\n    }\n  }\n}\n",
            "{\n  \"mcp\": {\n    \"servers\": {\n      \"enabled\": false\n    }\n  }\n}\n",
        ] {
            let (state, _) = inspect_entry(&s, Some(flat_raw), None).unwrap();
            assert!(
                matches!(state, EntryState::Conflict { .. }),
                "expected Conflict for flat layout: {flat_raw}\ngot: {state:?}"
            );
            assert!(
                plan_connect(&s, Some(flat_raw), None).is_err(),
                "connect must refuse flat layout: {flat_raw}"
            );
            let disc = plan_disconnect(&s, Some(flat_raw), false, false, None).unwrap();
            assert_eq!(
                disc.outcome,
                EditOutcome::AlreadyDisconnected,
                "disconnect without magpie-rust must be no-op: {flat_raw}"
            );
            assert!(disc.next_content.is_none());
        }

        // 2. Pre-existing mixed flat + managed nested `mcp.servers.magpie-rust`:
        //    - inspect/connect MUST report Conflict and refuse writes/updates.
        //    - disconnect WITH verified origin (exact OR outdated binary) MUST safely remove
        //      only `mcp.servers.magpie-rust` and prune empty `servers`, preserving flat entries!
        //    - disconnect WITHOUT verified origin MUST still refuse!
        let mixed_raw = "{\n  // Existing flat OpenWork server\n  \"mcp\": {\n    \"user-local\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"]\n    },\n    \"servers\": {\n      \"magpie-rust\": {\n        \"type\": \"local\",\n        \"command\": [\"/opt/bin/magpie-rust\", \"mcp\", \"serve\", \"--client\", \"opencode\"]\n      }\n    }\n  }\n}\n";
        let (state, _) = inspect_entry(&s, Some(mixed_raw), Some(&orig_s)).unwrap();
        match state {
            EntryState::Conflict { reason } => {
                assert!(reason.contains("user-local"), "{reason}");
                assert!(reason.contains("disconnect opencode"), "{reason}");
            }
            other => panic!("expected Conflict on mixed file, got {other:?}"),
        }
        assert!(plan_connect(&s, Some(mixed_raw), Some(&orig_s)).is_err());
        let s_upgraded = ServerSpec::new(
            ClientKind::Opencode,
            "/opt/bin/magpie-rust-new".to_owned(),
            None,
        );
        assert!(plan_connect(&s_upgraded, Some(mixed_raw), Some(&orig_s)).is_err());
        assert!(
            plan_disconnect(&s, Some(mixed_raw), false, true, None).is_err(),
            "unmanaged mixed entry must never be deleted"
        );

        let disc_exact = plan_disconnect(&s, Some(mixed_raw), false, true, Some(&orig_s)).unwrap();
        assert_eq!(disc_exact.outcome, EditOutcome::Removed);
        let cleaned = disc_exact.next_content.unwrap();
        let cleaned_val = jsonc::parse_value(&cleaned).unwrap();
        assert!(
            cleaned.contains("// Existing flat OpenWork server"),
            "{cleaned}"
        );
        assert_eq!(cleaned_val["mcp"]["user-local"]["type"], "local");
        assert!(cleaned_val["mcp"].get("servers").is_none(), "{cleaned}");

        // Upgraded binary with matching verified origin can also safely undo the mixed wiring.
        let disc_upgraded =
            plan_disconnect(&s_upgraded, Some(mixed_raw), false, true, Some(&orig_s)).unwrap();
        assert_eq!(disc_upgraded.outcome, EditOutcome::Removed);

        // 3. Mixed file containing BOTH flat `user-local` and nested `other-v2` + managed `magpie-rust`:
        //    disconnect removes ONLY `magpie-rust` and keeps both `user-local` and `other-v2`.
        let mixed_with_v2 = "{\n  \"mcp\": {\n    \"user-local\": {\"type\": \"local\", \"command\": [\"echo\", \"flat\"]},\n    \"servers\": {\n      \"other-v2\": {\"type\": \"local\", \"command\": [\"echo\", \"v2\"]},\n      \"magpie-rust\": {\"type\": \"local\", \"command\": [\"/opt/bin/magpie-rust\", \"mcp\", \"serve\", \"--client\", \"opencode\"]}\n    }\n  }\n}\n";
        let disc_keep_v2 =
            plan_disconnect(&s, Some(mixed_with_v2), false, true, Some(&orig_s)).unwrap();
        assert_eq!(disc_keep_v2.outcome, EditOutcome::Removed);
        let cleaned_v2 = jsonc::parse_value(&disc_keep_v2.next_content.unwrap()).unwrap();
        assert_eq!(cleaned_v2["mcp"]["user-local"]["type"], "local");
        assert_eq!(cleaned_v2["mcp"]["servers"]["other-v2"]["type"], "local");
        assert!(cleaned_v2["mcp"]["servers"].get("magpie-rust").is_none());

        // 4. Clean OpenCode v2 files (`mcp: {}`, `mcp: { servers: {} }`, `mcp.servers.user-v2`) still connect cleanly.
        for clean_raw in [
            "{\"mcp\":{}}\n",
            "{\"mcp\":{\"servers\":{}}}\n",
            "{\"mcp\":{\"servers\":{\"user-v2\":{\"type\":\"local\",\"command\":[\"echo\",\"ok\"]}}}}\n",
        ] {
            let (st, _) = inspect_entry(&s, Some(clean_raw), None).unwrap();
            assert_eq!(st, EntryState::Absent, "{clean_raw}");
            let plan = plan_connect(&s, Some(clean_raw), None).unwrap();
            assert_eq!(plan.outcome, EditOutcome::Added, "{clean_raw}");
        }
    }

    #[test]
    fn windows_backslash_paths_roundtrip_and_update_across_all_clients() {
        let win_bin = r"C:\Users\Alice Smith\AppData\Local\Magpie Rust\magpie-rust.exe";
        let win_home_a = Path::new(r"C:\Users\Alice Smith\.magpie-home-a");
        let win_home_b = Path::new(r"C:\Users\Alice Smith\Profiles\home b");

        for client in ClientKind::ALL {
            let spec_a = ServerSpec::new(client, win_bin.to_owned(), Some(win_home_a));
            let spec_b = ServerSpec::new(client, win_bin.to_owned(), Some(win_home_b));
            let origin_a = origin_for(&spec_a);
            let origin_b = origin_for(&spec_b);

            let first = plan_connect(&spec_a, None, None).unwrap();
            assert_eq!(first.outcome, EditOutcome::Added, "{client:?}");
            let content_a = first.next_content.unwrap();

            // Repeated connect with identical Windows backslash paths is idempotent.
            let repeat = plan_connect(&spec_a, Some(&content_a), Some(&origin_a)).unwrap();
            assert_eq!(repeat.outcome, EditOutcome::AlreadyConnected, "{client:?}");
            assert!(repeat.next_content.is_none());

            // Update --home to a second Windows backslash path and verify decoded values match.
            let updated = plan_connect(&spec_b, Some(&content_a), Some(&origin_a)).unwrap();
            assert_eq!(updated.outcome, EditOutcome::Updated, "{client:?}");
            let content_b = updated.next_content.unwrap();

            let (parsed_cmd, parsed_args) = match client {
                ClientKind::Codex => {
                    let doc: DocumentMut = content_b.parse().unwrap();
                    let tbl = doc["mcp_servers"]["magpie-rust"].as_table().unwrap();
                    let cmd = tbl["command"].as_str().unwrap().to_owned();
                    let args: Vec<String> = tbl["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_str().unwrap().to_owned())
                        .collect();
                    (cmd, args)
                }
                ClientKind::Openwork => {
                    let v = jsonc::parse_value(&content_b).unwrap();
                    let arr: Vec<String> = v["mcp"]["magpie-rust"]["command"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_str().unwrap().to_owned())
                        .collect();
                    (arr[0].clone(), arr[1..].to_vec())
                }
                ClientKind::Opencode => {
                    let v = jsonc::parse_value(&content_b).unwrap();
                    let arr: Vec<String> = v["mcp"]["servers"]["magpie-rust"]["command"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_str().unwrap().to_owned())
                        .collect();
                    (arr[0].clone(), arr[1..].to_vec())
                }
                ClientKind::Claude | ClientKind::Gemini | ClientKind::Cursor => {
                    let v = jsonc::parse_value(&content_b).unwrap();
                    let entry = &v["mcpServers"]["magpie-rust"];
                    let cmd = entry["command"].as_str().unwrap().to_owned();
                    let args: Vec<String> = entry["args"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_str().unwrap().to_owned())
                        .collect();
                    (cmd, args)
                }
            };

            assert_eq!(parsed_cmd, win_bin, "{client:?}");
            assert_eq!(
                parsed_args,
                vec![
                    "--home",
                    win_home_b.to_str().unwrap(),
                    "mcp",
                    "serve",
                    "--client",
                    client.as_str(),
                ],
                "{client:?}"
            );

            // Disconnect cleanly removes the Windows-path entry.
            let disc =
                plan_disconnect(&spec_b, Some(&content_b), false, false, Some(&origin_b)).unwrap();
            assert_eq!(disc.outcome, EditOutcome::Removed, "{client:?}");
        }
    }

    #[test]
    fn plan_disconnect_blocks_wrong_home_but_allows_same_home_binary_upgrade() {
        let home_a = PathBuf::from("/tmp/home A");
        let home_b = PathBuf::from("/tmp/home B");
        let old_bin = "/opt/v1/magpie-rust".to_owned();
        let new_bin = "/opt/v2/magpie-rust".to_owned();

        let spec_a_old = ServerSpec::new(ClientKind::Claude, old_bin.clone(), Some(&home_a));
        let spec_a_new = ServerSpec::new(ClientKind::Claude, new_bin.clone(), Some(&home_a));
        let spec_b_new = ServerSpec::new(ClientKind::Claude, new_bin.clone(), Some(&home_b));
        let spec_default_new = ServerSpec::new(ClientKind::Claude, new_bin.clone(), None);

        let content_a = plan_connect(&spec_a_old, None, None)
            .unwrap()
            .next_content
            .unwrap();
        let origin_a = origin_for(&spec_a_old);

        // 1. Wrong --home B must be blocked and explain how to switch back to --home A.
        let err_b = plan_disconnect(&spec_b_new, Some(&content_a), false, false, Some(&origin_a))
            .unwrap_err();
        assert!(err_b.contains("bound to `--home /tmp/home A`"), "{err_b}");
        assert!(err_b.contains("--home '/tmp/home A'"), "{err_b}");

        // 2. Omitting --home on a --home A binding must be blocked and explain how to pass --home A.
        let err_none = plan_disconnect(
            &spec_default_new,
            Some(&content_a),
            false,
            false,
            Some(&origin_a),
        )
        .unwrap_err();
        assert!(
            err_none.contains("bound to `--home /tmp/home A`"),
            "{err_none}"
        );
        assert!(err_none.contains("--home '/tmp/home A'"), "{err_none}");

        // 3. Same --home A with upgraded binary path MUST still succeed.
        let ok_same_home =
            plan_disconnect(&spec_a_new, Some(&content_a), false, false, Some(&origin_a)).unwrap();
        assert_eq!(ok_same_home.outcome, EditOutcome::Removed);

        // 4. Default (no --home) binding must refuse --home B disconnect, and allow default binary upgrade.
        let spec_default_old = ServerSpec::new(ClientKind::Claude, old_bin, None);
        let content_default = plan_connect(&spec_default_old, None, None)
            .unwrap()
            .next_content
            .unwrap();
        let origin_default = origin_for(&spec_default_old);

        let err_default_with_b = plan_disconnect(
            &spec_b_new,
            Some(&content_default),
            false,
            false,
            Some(&origin_default),
        )
        .unwrap_err();
        assert!(
            err_default_with_b.contains("without `--home`"),
            "{err_default_with_b}"
        );

        let ok_default_upgrade = plan_disconnect(
            &spec_default_new,
            Some(&content_default),
            false,
            false,
            Some(&origin_default),
        )
        .unwrap();
        assert_eq!(ok_default_upgrade.outcome, EditOutcome::Removed);
    }
}
