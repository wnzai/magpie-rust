//! Optional read-only DeskDive v0.5.2 & OpenWork v0.18.83 connection guide.
//!
//! Never installs, launches, clicks, observes the desktop, or weakens DeskDive's
//! local `Confirm` gate.

use serde::Serialize;
use serde_json::{Value, json};

use super::formats::ClientKind;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DeskDiveClientSnippet {
    pub(crate) client: String,
    pub(crate) config_path_hint: String,
    pub(crate) format: String,
    pub(crate) snippet: String,
    pub(crate) notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct DeskDiveGuide {
    pub(crate) deskdive_reference_version: &'static str,
    pub(crate) openwork_reference_version: &'static str,
    pub(crate) upstream_mcp_command: &'static str,
    pub(crate) magpie_add_command: &'static str,
    pub(crate) local_confirmation_boundary: Vec<&'static str>,
    pub(crate) clients: Vec<DeskDiveClientSnippet>,
}

pub(crate) fn build_guide(clients: &[ClientKind]) -> DeskDiveGuide {
    let entries = clients.iter().map(|c| snippet_for(*c)).collect();
    DeskDiveGuide {
        deskdive_reference_version: "lymvista/DeskDive v0.5.2",
        openwork_reference_version: "different-ai/openwork v0.18.83",
        upstream_mcp_command: "deskdive mcp",
        magpie_add_command: "magpie-rust mcp add deskdive -- deskdive mcp",
        local_confirmation_boundary: vec![
            "DeskDive defaults to `Standard` mode: risky desktop actions require a local HUD `Confirm` click on the machine.",
            "MCP tool calls cannot approve `Confirm`, override physical mouse takeover, or bypass the emergency stop.",
            "Magpie-Rust never auto-connects DeskDive, never passes unattended/auto-approve flags, and never observes or clicks the host desktop.",
        ],
        clients: entries,
    }
}

fn snippet_for(client: ClientKind) -> DeskDiveClientSnippet {
    match client {
        ClientKind::Openwork => DeskDiveClientSnippet {
            client: "openwork".to_owned(),
            config_path_hint: "<workspace>/opencode.jsonc (or opencode.json / .opencode/opencode.json(c))"
                .to_owned(),
            format: "jsonc (OpenWork v0.18.83 flat mcp.<name>; manual example)".to_owned(),
            snippet: serde_json::to_string_pretty(&json!({
                "mcp": {
                    "deskdive": {
                        "type": "local",
                        "command": ["deskdive", "mcp"]
                    }
                }
            }))
            .expect("valid json"),
            notes: vec![
                "Manual snippet aligned with different-ai/openwork v0.18.83 `apps/server/src/mcp.ts` (`getMcpConfig` enumerates flat `mcp.<name>` objects; DeskDive v0.5.2 does not ship a dedicated `openwork` descriptor).".to_owned(),
                "Save without UTF-8 BOM (OpenWork v0.18.83 `readJsoncFile` marks BOM-prefixed files invalid) and reload the OpenWork engine after edits.".to_owned(),
                "Keep OpenWork tool permissions at default/ask; never set `permission: \"allow\"` for desktop actions.".to_owned(),
            ],
        },
        ClientKind::Opencode => DeskDiveClientSnippet {
            client: "opencode".to_owned(),
            config_path_hint: "<project>/opencode.jsonc or ~/.config/opencode/opencode.json(c)"
                .to_owned(),
            format: "jsonc (OpenCode v2 mcp.servers.<name>, aligned with DeskDive v0.5.2)"
                .to_owned(),
            snippet: serde_json::to_string_pretty(&json!({
                "mcp": {
                    "servers": {
                        "deskdive": {
                            "type": "local",
                            "command": ["deskdive", "mcp"]
                        }
                    }
                }
            }))
            .expect("valid json"),
            notes: vec![
                "Minimal portable snippet valid against opencode.ai/config.json v2; DeskDive v0.5.2's own `deskdive connect opencode` (`edit_opencode_json`) also adds `\"pool\": true` (and `\"cwd\"` when given an absolute binary path).".to_owned(),
                "You can also run `deskdive mcp --print-config` locally to print DeskDive's own official snippet.".to_owned(),
            ],
        },
        ClientKind::Claude => DeskDiveClientSnippet {
            client: "claude".to_owned(),
            config_path_hint: "<project>/.mcp.json or ~/.claude.json".to_owned(),
            format: "json (mcpServers.<name>, matching DeskDive v0.5.2)".to_owned(),
            snippet: serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "deskdive": {
                        "command": "deskdive",
                        "args": ["mcp"]
                    }
                }
            }))
            .expect("valid json"),
            notes: vec![
                "Project `.mcp.json` entries stay pending approval until you approve them in Claude Code.".to_owned(),
                "DeskDive's local HUD `Confirm` gate still applies even after the MCP server is enabled.".to_owned(),
            ],
        },
        ClientKind::Codex => DeskDiveClientSnippet {
            client: "codex".to_owned(),
            config_path_hint: "<project>/.codex/config.toml or ~/.codex/config.toml".to_owned(),
            format: "toml ([mcp_servers.<name>], matching DeskDive v0.5.2)".to_owned(),
            snippet: "[mcp_servers.deskdive]\ncommand = \"deskdive\"\nargs = [\"mcp\"]\n".to_owned(),
            notes: vec![
                "On Linux, DeskDive v0.5.2 also lists desktop session `env_vars` names (e.g. WAYLAND_DISPLAY, DISPLAY, XDG_RUNTIME_DIR) so Codex forwards them without storing values.".to_owned(),
                "Keep Codex approval_policy intact; DeskDive's local `Confirm` gate remains enforced.".to_owned(),
            ],
        },
        ClientKind::Gemini => DeskDiveClientSnippet {
            client: "gemini".to_owned(),
            config_path_hint: "<project>/.gemini/settings.json or ~/.gemini/settings.json"
                .to_owned(),
            format: "json (mcpServers.<name>; manual example)".to_owned(),
            snippet: serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "deskdive": {
                        "command": "deskdive",
                        "args": ["mcp"]
                    }
                }
            }))
            .expect("valid json"),
            notes: vec![
                "Manual snippet (DeskDive v0.5.2 ships descriptors for claude-code, codex, opencode, cursor, antigravity, and github-copilot, not gemini).".to_owned(),
                "Leave `trust` unset (never set `\"trust\": true`) so Gemini CLI prompts before tool calls.".to_owned(),
                "DeskDive's local HUD `Confirm` gate remains enforced on the host.".to_owned(),
            ],
        },
        ClientKind::Cursor => DeskDiveClientSnippet {
            client: "cursor".to_owned(),
            config_path_hint: "<project>/.cursor/mcp.json or ~/.cursor/mcp.json".to_owned(),
            format: "json (mcpServers.<name>, matching DeskDive v0.5.2)".to_owned(),
            snippet: serde_json::to_string_pretty(&json!({
                "mcpServers": {
                    "deskdive": {
                        "command": "deskdive",
                        "args": ["mcp"]
                    }
                }
            }))
            .expect("valid json"),
            notes: vec![
                "Keep Cursor tool confirmation enabled; DeskDive's local HUD `Confirm` gate remains enforced.".to_owned(),
            ],
        },
    }
}

pub(crate) fn format_human(guide: &DeskDiveGuide) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "Optional DeskDive MCP Connection Guide ({} / {})\n",
        guide.deskdive_reference_version, guide.openwork_reference_version
    ));
    out.push_str("\nSafety & Local Confirmation Boundary:\n");
    for line in &guide.local_confirmation_boundary {
        out.push_str(&format!("  - {line}\n"));
    }
    out.push_str("\nOption A — Register DeskDive behind Magpie-Rust MCP router:\n");
    out.push_str(&format!("  {}\n", guide.magpie_add_command));
    out.push_str(
        "\nOption B — Direct host snippets (read-only reference; not written automatically):\n",
    );
    for item in &guide.clients {
        out.push_str(&format!(
            "\n[{}] {} ({})\n",
            item.client, item.config_path_hint, item.format
        ));
        for line in item.snippet.lines() {
            out.push_str(&format!("  {line}\n"));
        }
        for note in &item.notes {
            out.push_str(&format!("  Note: {note}\n"));
        }
    }
    out
}

pub(crate) fn to_json_value(guide: &DeskDiveGuide) -> Value {
    serde_json::to_value(guide).expect("serializable DeskDiveGuide")
}
