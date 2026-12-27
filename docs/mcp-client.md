# MCP Client Binding Guide (`magpie-rust mcp-client`)

`magpie-rust mcp-client` previews, connects, inspects, and disconnects the dedicated `"magpie-rust"` MCP stdio server entry across six supported clients:

- `openwork` (OpenWork workspace)
- `opencode` (OpenCode)
- `claude` (Claude Code)
- `codex` (Codex CLI)
- `gemini` (Gemini CLI)
- `cursor` (Cursor)

Each client entry launches the shared Magpie-Rust MCP stdio command:

```text
magpie-rust [--home DIR] mcp serve --client <openwork|opencode|claude|codex|gemini|cursor>
```

> **Pending MCP core integration note:** This module ships independently of the `mcp` core server branch. Before `magpie-rust mcp serve` is merged into the same binary, `mcp-client preview` and `mcp-client status` work normally (reporting `mcp_core_ready: false`), while `mcp-client connect` **blocks writing an unrunnable configuration by default**. You can test end-to-end against a local stdio MCP fixture via `--binary <PATH>`, or stage a config explicitly with `--allow-pending-core`. Once `magpie-rust mcp serve` is merged into `main`, `mcp-client connect` automatically detects it with no extra flag.

---

## Commands

```bash
# Preview the exact planned config without writing any file
magpie-rust mcp-client preview <client|all> [--project DIR | --home DIR | --global] [--binary PATH] [--json]

# Register only the `"magpie-rust"` MCP entry (refuses real global writes by default)
magpie-rust mcp-client connect <client|all> (--project DIR | --home DIR | --global) [--binary PATH] [--allow-pending-core] [--json]

# Inspect registration state, paths, conflicts, and proxy markers
magpie-rust mcp-client status [client|all] [--project DIR | --home DIR | --global] [--binary PATH] [--json]

# Surgically remove only the managed `"magpie-rust"` entry without losing subsequent user edits
magpie-rust mcp-client disconnect <client|all> (--project DIR | --home DIR | --global) [--binary PATH] [--json]

# Print optional read-only DeskDive v0.5.2 / OpenWork v0.18.83 snippets
magpie-rust mcp-client deskdive-guide [client|all] [--json]
```

### Shared Interface Ecosystem

Once the companion branches merge, the full workflow connects together via the shared CLI contract:

- **Configure upstream MCP backends** (stored in `mcp.json` adjacent to `paths::config_path()`):
  ```bash
  magpie-rust mcp add <NAME> -- <COMMAND> [ARG...]
  magpie-rust mcp add <NAME> --url <URL>
  ```
- **Attach a standalone plugin tool host** as a stdio MCP backend:
  ```bash
  magpie-rust plugin host mcp --name <NAME>
  ```
- **Bind a client to Magpie-Rust's MCP stdio server**:
  ```bash
  magpie-rust mcp-client connect <NAME> --project <DIR>
  ```

---

## Scope Boundaries (`--project` vs `--home` vs `--global`)

`magpie-rust mcp-client` **never writes to your real global home directory by default**.

| Scope flag(s) | Config files touched | Command registered | Host env overrides (`CODEX_HOME`, `XDG_CONFIG_HOME`, etc.) |
| --- | --- | --- | --- |
| *(none)* | Read-only `preview`/`status` inspect `--project .`; **`connect`/`disconnect` refuse** | — | Ignored |
| `--project <DIR>` | Project/workspace files inside `<DIR>` | `magpie-rust mcp serve --client <NAME>` | Ignored |
| `--project <DIR> --home <HOME>` | Project/workspace files inside `<DIR>` | `magpie-rust --home <HOME> mcp serve --client <NAME>` | Ignored |
| `--home <HOME>` | Isolated user-level files strictly inside `<HOME>` | `magpie-rust --home <HOME> mcp serve --client <NAME>` | Ignored |
| `--global` *(explicit opt-in)* | Real user-global files under `$HOME` | `magpie-rust mcp serve --client <NAME>` | Respected per upstream client |

`--global` is mutually exclusive with both `--project` and `--home`.

---

## Client Matrix & Approval Boundaries

No client configuration ever sets tool auto-approval (`trust: true`, `permission: "allow"`, `approval_policy`, `sandbox_mode`, `enableAllProjectMcpServers`, etc.).

| Client (`NAME`) | `--project <DIR>` path | `--home <DIR>` / `--global` path | Config key & format | Approval & runtime notes |
| --- | --- | --- | --- | --- |
| `openwork` | `<DIR>/opencode.jsonc` *(or existing `opencode.json`, `.opencode/opencode.jsonc`, `.opencode/opencode.json`)* | Unsupported (requires `--project <WORKSPACE>`) | Flat `mcp["magpie-rust"]`: `{ "type": "local", "command": [...] }` | See [OpenWork vs OpenCode](#openwork-vs-opencode-upstream-path--format-differences) below. |
| `opencode` | `<DIR>/opencode.jsonc` *(or existing `opencode.json`)* | `<HOME>/.config/opencode/opencode.jsonc` *(or existing `opencode.json`)* | OpenCode v2 `mcp.servers["magpie-rust"]`: `{ "type": "local", "command": [...] }` | Matches `opencode.ai/config.json` v2 and DeskDive v0.5.2. |
| `claude` | `<DIR>/.mcp.json` | `<HOME>/.claude.json` | `mcpServers["magpie-rust"]`: `{ "command": ..., "args": [...] }` | Separate from `~/.claude/settings.json`; project `.mcp.json` entries stay `Pending approval` until approved in Claude Code. |
| `codex` | `<DIR>/.codex/config.toml` | `<HOME>/.codex/config.toml` | `[mcp_servers.magpie-rust]` (`command`, `args`) | Project `.codex/config.toml` loads only after you mark the project trusted in Codex. |
| `gemini` | `<DIR>/.gemini/settings.json` | `<HOME>/.gemini/settings.json` | `mcpServers["magpie-rust"]`: `{ "command": ..., "args": [...] }` | `trust` is intentionally omitted; server alias `magpie-rust` uses a hyphen (no `_`), matching Gemini CLI policy parsing. |
| `cursor` | `<DIR>/.cursor/mcp.json` | `<HOME>/.cursor/mcp.json` | `mcpServers["magpie-rust"]`: `{ "command": ..., "args": [...] }` | Preserves Cursor approval defaults. |

---

## OpenWork vs OpenCode: Upstream Path & Format Differences

Verified directly against upstream `different-ai/openwork` (`v0.18.83` and pre-PR `#2066` commit `1e74bee9`) and `opencode.ai/config.json`:

1. **Workspace file discovery order (`@openwork/paths` `workspaceOpencodeConfigCandidates`):**
   OpenWork resolves workspace MCP config in exact priority order (first existing file wins; defaults to `<workspace>/opencode.jsonc`):
   1. `<workspace>/opencode.jsonc`
   2. `<workspace>/opencode.json`
   3. `<workspace>/.opencode/opencode.jsonc`
   4. `<workspace>/.opencode/opencode.json`

2. **Files OpenWork does *not* use for static MCP definitions:**
   - `<workspace>/.opencode/openwork.json` stores OpenWork workspace metadata (not MCP servers).
   - `~/.config/openwork/server.json` stores `openwork-server` host/workspace settings (not MCP servers).
   - `~/.config/openwork/runtime.sqlite` (`$XDG_CONFIG_HOME/openwork/runtime.sqlite` or `$APPDATA/openwork/runtime.sqlite`) is OpenWork `v0.18.83`'s private SQLite database for UI-added MCP entries (`addMcp`/`removeMcp`/`setMcpEnabled`, introduced in PR `#2066`). **Magpie-Rust intentionally does not mutate `runtime.sqlite`** to avoid locking or corrupting live OpenWork state.

3. **Flat `mcp.<name>` (OpenWork) vs nested `mcp.servers.<name>` (OpenCode v2):**
   - In `different-ai/openwork` `v0.18.83` (`apps/server/src/mcp.ts`), `getMcpConfig()` reads `config.mcp.<name>` directly and validates `type: "local"` + `command: [...]`. The same flat layout was used by pre-`v0.18` OpenWork (`1e74bee9`).
   - In OpenCode v2 (`opencode.ai/docs/mcp-servers`, `opencode.ai/config.json`, and `lymvista/DeskDive` `v0.5.2`), servers live under `mcp.servers.<name>`.
   - Because writing `mcp.servers` into an OpenWork workspace `opencode.jsonc` would cause OpenWork `v0.18.83` to treat `"servers"` as a malformed MCP server entry, `mcp-client` keeps `openwork` flat (`mcp.magpie-rust`) and `opencode` v2 (`mcp.servers.magpie-rust`), and blocks cross-schema collisions in the same file.

4. **Known OpenWork `v0.18.83` operational limits:**
   - Static workspace `opencode.json(c)` entries merge at highest precedence (`config.project` > `runtime.sqlite` `config.remote` > `config.global`), **unless** an organization/cloud managed policy enables `isolateProjectConfig` (`projectConfigDisabled`).
   - After editing workspace `opencode.json(c)`, trigger **Reload engine** in OpenWork so the engine picks up the static config change.
   - OpenWork UI's per-server enable/disable toggle (`setMcpEnabled`) only toggles entries in `runtime.sqlite`, not static workspace file entries.
   - OpenWork's global fallback (`resolveGlobalOpencodeConfigPath`) shares OpenCode's `~/.config/opencode/opencode.json(c)`. Use `--project <WORKSPACE>` for an OpenWork workspace, or bind `opencode` for the shared global layer.

---

## Safety, Preservation & Coexistence Guarantees

- **Lossless JSONC & TOML editing:** Preserves `//` and `/* ... */` JSONC comments, trailing commas, TOML `#` comments, unknown fields, key ordering, user-owned MCP servers, UTF-8 BOM, and CRLF (`\r\n`) line endings.
- **Atomic writes & file locking:** Uses `tempfile` staging + `sync_all` + atomic rename (`paths::write_atomic`) with exclusive advisory locks stored outside `--project` (never leaves stray files in your repository or leaks temp paths on permission errors).
- **Non-destructive disconnect:** `disconnect` surgically removes only the managed `"magpie-rust"` entry instead of rolling back a whole-file backup, so any edits you make to other fields, comments, or MCP servers after `connect` are preserved.
- **Same-name conflict protection:** If `"magpie-rust"` already exists with a custom command, wrapper script, remote URL, extra user fields (such as custom `env`), or a different `--client`, both `connect` and `disconnect` refuse to touch it.
- **Coexistence with v0.13.4 HTTP proxy wiring (`src/clients.rs`):**
  - Project-scoped MCP wiring (`--project <DIR>`) and Claude/Cursor home MCP files (`~/.claude.json`, `~/.cursor/mcp.json`) are completely separate from `src/clients.rs` proxy files and coexist with zero conflict.
  - If a home/global file (`~/.codex/config.toml`, `~/.gemini/settings.json`, `~/.config/opencode/opencode.json`) has an active `src/clients.rs` proxy marker (`<file>.magpie-rust.json`), `mcp-client` detects it and refuses in-place edits so `magpie-rust doctor` and `magpie-rust disconnect` remain 100% intact. Use `--project <DIR>` or disconnect the proxy before wiring global MCP.
  - Manual/unmanaged proxy fields in `config.toml`, `opencode.json`, or `settings.json` (without a `.magpie-rust.json` marker) are preserved losslessly.

---

## Optional DeskDive Connection Guide

Reference versions verified from upstream:
- `lymvista/DeskDive` `v0.5.2` (`deskdive mcp`, `deskdive mcp --print-config`, `src/connect/descriptor.rs`, `src/connect/mod.rs`)
- `different-ai/openwork` `v0.18.83` (`apps/server/src/mcp.ts`)

Run the built-in read-only guide at any time:

```bash
magpie-rust mcp-client deskdive-guide
```

### Local Confirmation Boundary (Non-Negotiable)

- DeskDive defaults to **`Standard` mode**: risky desktop actions require a **local HUD `Confirm` click** by the user on the machine.
- MCP tool calls **cannot** approve `Confirm`, override physical mouse takeover, or bypass the emergency stop.
- Magpie-Rust **never** automatically connects DeskDive, **never** passes unattended/auto-approve flags, and **never** observes or clicks the host desktop.

### Option A: Register DeskDive Behind Magpie-Rust MCP Router (Once MCP Core Merges)

```bash
magpie-rust mcp add deskdive -- deskdive mcp
```

### Option B: Direct Official Snippets (Read-Only Reference)

- **Claude Code / Cursor / Gemini CLI** (`mcpServers`, omit `trust` in Gemini CLI):
  ```json
  {
    "mcpServers": {
      "deskdive": {
        "command": "deskdive",
        "args": ["mcp"]
      }
    }
  }
  ```
- **Codex** (`.codex/config.toml` or `~/.codex/config.toml`):
  ```toml
  [mcp_servers.deskdive]
  command = "deskdive"
  args = ["mcp"]
  ```
  *(On Linux, DeskDive `v0.5.2` also forwards desktop session variable names via `env_vars` without storing values.)*
- **OpenCode v2** (`opencode.jsonc` / `opencode.json`, matching DeskDive `v0.5.2`):
  ```json
  {
    "mcp": {
      "servers": {
        "deskdive": {
          "type": "local",
          "command": ["deskdive", "mcp"]
        }
      }
    }
  }
  ```
- **OpenWork `v0.18.83` workspace** (`<workspace>/opencode.jsonc`, flat `mcp.<name>`):
  ```jsonc
  {
    "mcp": {
      "deskdive": {
        "type": "local",
        "command": ["deskdive", "mcp"]
      }
    }
  }
  ```

---

## Isolated Headless Verification (No Model Spend, No Desktop UI)

To verify a real client reads a `magpie-rust mcp-client` config without touching your real `$HOME` or spending model tokens:

```bash
TMP_HOME="$(mktemp -d)"
TMP_PROJ="$(mktemp -d)"

# 1. Connect Claude Code to a harmless local stdio MCP fixture
magpie-rust --home "$TMP_HOME" mcp-client connect claude \
  --project "$TMP_PROJ" \
  --binary /path/to/harmless-stdio-fixture

# 2. Verify real Claude Code reads .mcp.json and keeps it Pending approval (no auto-approve)
(cd "$TMP_PROJ" && HOME="$TMP_HOME" claude mcp get magpie-rust)

# 3. Verify real Claude Code spawns the stdio fixture in isolated user scope (no model calls)
magpie-rust --home "$TMP_HOME" mcp-client connect claude --binary /path/to/harmless-stdio-fixture
(cd "$TMP_PROJ" && HOME="$TMP_HOME" claude mcp get magpie-rust)
```
