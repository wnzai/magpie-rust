# MCP Client Binding Guide (`magpie-rust mcp-client`)

`magpie-rust mcp-client` previews, connects, inspects, and disconnects the dedicated `"magpie-rust"` MCP stdio server entry across six supported clients:

- `openwork` (OpenWork workspace)
- `opencode` (OpenCode)
- `claude` (Claude Code)
- `codex` (Codex CLI)
- `gemini` (Gemini CLI)
- `cursor` (Cursor)

Each client entry launches Magpie-Rust's built-in MCP stdio router (see [docs/mcp.md](mcp.md)):

```text
magpie-rust [--home /abs/path] mcp serve --client <openwork|opencode|claude|codex|gemini|cursor>
```

Relative `--home`, `--project`, and `--binary` arguments are normalized to stable absolute paths before saving so client launches work identically regardless of the client's working directory. Verified symlink entrypoints (such as Homebrew's `/opt/homebrew/bin/magpie-rust -> ../Cellar/magpie-rust/<version>/bin/magpie-rust`) are preserved as stable paths so package upgrades keep client bindings working.

---

## Commands

```bash
# Preview the exact planned config without writing any file
magpie-rust mcp-client preview <client|all> [--project DIR | --home DIR | --global] [--binary PATH] [--json]

# Register only the `"magpie-rust"` MCP entry (refuses real global writes by default)
magpie-rust mcp-client connect <client|all> (--project DIR | --home DIR | --global) [--binary PATH] [--json]

# Inspect registration state, paths, conflicts, and proxy markers
magpie-rust mcp-client status [client|all] [--project DIR | --home DIR | --global] [--binary PATH] [--json]

# Surgically remove only the managed `"magpie-rust"` entry without losing subsequent user edits
magpie-rust mcp-client disconnect <client|all> (--project DIR | --home DIR | --global) [--binary PATH] [--json]

# Print optional read-only DeskDive v0.5.2 / OpenWork v0.18.83 MCP connection snippets
magpie-rust mcp-client deskdive-guide [client|all] [--json]
```

### What does status verify?

`configured` means the project or user file contains the expected command. For compatibility, JSON keeps `status: "connected"` and `connected: true`. The offline check reports `runtime_checked: false` and does not start a server or grant client approval.

For an exact registration, `visible_servers` counts enabled servers available to that client in the current CLI configuration. A zero means you should check `magpie-rust mcp list` and each server's client scope. A null means the registry is busy or could not be read or verified. A positive count does not guarantee any tools. Use the same home as the client, and check project approval in Claude Code using `claude mcp list`. To start a reviewed server and inspect the per-client tool counts, run `magpie-rust mcp doctor --probe NAME --json --strict`.

**中文**　`configured` 只表示配置已写好。状态查询不会启动后端，也不会替你批准工具。可见服务数为零时，请用 `magpie-rust mcp list` 核对服务是否启用、是否分配给当前客户端。服务可见也可能没有可用工具。Claude Code 项目还需在客户端里确认授权，可用 `claude mcp list` 查看。

### Integrated MCP Router Workflow

1. **Register upstream MCP backends** (stored in `mcp.json` adjacent to `paths::config_path()`):
   ```bash
   magpie-rust --home ./demo mcp add alpha -- /abs/path/to/server --stdio
   magpie-rust --home ./demo mcp add remote --url http://127.0.0.1:9000/mcp
   magpie-rust --home ./demo mcp policy alpha --client claude --allow search --limit 10
   ```
2. **Attach a standalone plugin tool host** (when enabled) as a stdio MCP backend:
   ```bash
   magpie-rust --home ./demo mcp add my-plugin -- magpie-rust --home /abs/path/demo plugin host mcp --name my-plugin
   ```
3. **Bind a client to Magpie-Rust's MCP stdio server**:
   ```bash
   magpie-rust --home ./demo mcp-client connect claude --project ./my-project
   ```

---

## Scope & Isolation Boundaries (`--project` vs `--home` vs `--global`)

Global client configuration is changed only with explicit `--global`. Project connections keep a lock and an ownership record in the current OS user's Magpie-Rust state directory. This also applies when you pass `--home` alongside `--project`. In the table below, “ignored” describes how client files are selected. See [project state storage](#project-state-storage-legacy-migration--recovery) for record locations.

| Scope flag(s) | Config files touched | Command registered | Host env overrides (`CODEX_HOME`, `XDG_CONFIG_HOME`, etc.) |
| --- | --- | --- | --- |
| *(none)* | Read-only `preview`/`status` inspect `--project .`; **`connect`/`disconnect` refuse** | — | Ignored |
| `--project <DIR>` | Project/workspace files strictly inside `<DIR>` | `/abs/magpie-rust mcp serve --client <NAME>` | Ignored |
| `--project <DIR> --home <HOME>` | Project/workspace files strictly inside `<DIR>` | `/abs/magpie-rust --home /abs/<HOME> mcp serve --client <NAME>` | Ignored |
| `--home <HOME>` | Isolated user-level files strictly inside `<HOME>` | `/abs/magpie-rust --home /abs/<HOME> mcp serve --client <NAME>` | Ignored |
| `--global` *(explicit opt-in)* | Real user-global files under `$HOME` | `/abs/magpie-rust mcp serve --client <NAME>` | Respected per upstream client |

- `--global` is mutually exclusive with both `--project` and `--home`.
- **Symlink & state-path boundary enforcement:** In `--project` and `--home` modes, `mcp-client` inspects every existing parent directory, symlink, and final target path — including `.magpie-rust.json` proxy markers, lock files (`mcp-client-*.lock`), and binding-state metadata (`mcp-created-*.json`). Metadata directories (`magpie-rust`, `locks`) and metadata files never follow symlinks, unsafe environment paths (relative paths, `..`, non-directories, or missing `HOME`/`XDG_CONFIG_HOME` in `--project` mode) are rejected, and any symlink resolving outside an isolated root — or any dangling symlink — is rejected on both reads (`preview`/`status`) and writes (`connect`/`disconnect`).

---

## Client Matrix & Approval Boundaries

No client configuration ever sets tool auto-approval (`trust: true`, `permission: "allow"`, `approval_policy`, `sandbox_mode`, `enableAllProjectMcpServers`, etc.).

| Client (`NAME`) | `--project <DIR>` path | `--home <DIR>` / `--global` path | Config key & format | Approval & runtime notes |
| --- | --- | --- | --- | --- |
| `openwork` | `<DIR>/opencode.jsonc` *(or existing `opencode.json`, `.opencode/opencode.jsonc`, `.opencode/opencode.json`)* | Unsupported (requires `--project <WORKSPACE>`) | Flat `mcp["magpie-rust"]`: `{ "type": "local", "command": [...] }` | See [OpenWork vs OpenCode](#openwork-vs-opencode-upstream-path--format-differences) below. |
| `opencode` | `<DIR>/opencode.jsonc` *(or existing `opencode.json`)* | `<HOME>/.config/opencode/opencode.jsonc` *(or existing `opencode.json`)* | OpenCode v2 `mcp.servers["magpie-rust"]`: `{ "type": "local", "command": [...] }` | Matches `opencode.ai/config.json` v2 and OpenCode `v2.4.6`. |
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

3. **UTF-8 BOM incompatibility in OpenWork `v0.18.83`:**
   - Upstream OpenWork `v0.18.83` (`apps/server/src/jsonc.ts` `readJsoncFile`) passes raw file text directly to `jsonc-parser` without stripping a leading UTF-8 BOM (`EF BB BF`), causing BOM-prefixed `opencode.json(c)` files to be marked `invalid` with an empty MCP inventory.
   - `mcp-client` **explicitly refuses** UTF-8 BOM OpenWork workspace configs in `connect`, `disconnect`, `preview`, and `status` (never false-reporting `connected`), and prints a lossless BOM-removal command so you can fix the file safely without losing comments or formatting.

4. **Flat `mcp.<name>` (OpenWork) vs nested `mcp.servers.<name>` (OpenCode v2) and `.opencode/opencode.json(c)` protection:**
   - In `different-ai/openwork` `v0.18.83` (`apps/server/src/mcp.ts`), `getMcpConfig()` enumerates every object-valued key directly under `config.mcp` without unpacking `mcp.servers`, while `validateMcpConfig()` validates entries on write/toggle paths (`addMcp`, `setMcpEnabled`). Pre-`v0.18` OpenWork (`1e74bee9`) used the same flat layout.
   - In OpenCode v2 (`opencode.ai/docs/mcp-servers`, `opencode.ai/config.json`, OpenCode `v2.4.6`), servers live under `mcp.servers.<name>`. Verified against real `opencode-ai@1.19.6`, OpenCode also reads flat `mcp.<name>` entries (unpacking `mcp.servers` into flat entries at load time) and loads both root `<project>/opencode.json(c)` and `<project>/.opencode/opencode.json(c)`, merging them with `.opencode/opencode.json(c)` taking precedence over root on same-name servers.
   - **Symmetric flat/nested layout guard:** `mcp-client` rejects flat/nested layout mixing in **both** directions across `--project`, `--home`, and `--global` — `openwork` rejects files containing a nested `mcp.servers` map, and `opencode` rejects files containing any flat `mcp.<name>` entry (including other user servers such as `mcp.user-local` or a flat server literally named `mcp.servers`), never mutating the file on refusal.
   - **Single-client and batch `.opencode/opencode.json(c)` shadowing guard:** When `<DIR>/.opencode/opencode.jsonc` or `<DIR>/.opencode/opencode.json` exists, both single-client (`preview`/`connect`/`status opencode --project <DIR>`) and batch (`preview`/`connect all --project <DIR>`) refuse to create or update root `<DIR>/opencode.json(c)` so OpenWork's `.opencode` workspace config is never shadowed and OpenCode's multi-file precedence is never made ambiguous. Unrelated metadata such as `.opencode/openwork.json` does not trigger this guard. Use `connect openwork --project <DIR>`, bind `opencode` under `--home <DIR>`, or use a separate project directory.
   - **Safe undo of pre-existing wrong wiring:** If an earlier version already wrote a verified Magpie-Rust-managed `mcp.servers.magpie-rust` entry into a flat `opencode.json(c)` or created a shadowing root `opencode.json(c)` alongside `.opencode/opencode.json(c)`, `disconnect opencode` (and `disconnect all`) still allows surgically removing only the managed `mcp.servers.magpie-rust` entry (pruning empty `"servers"`, or removing an untouched shadowing root file) while preserving existing flat servers, comments, and `.opencode/opencode.json(c)`. Unmanaged entries remain strictly protected.

5. **Known OpenWork `v0.18.83` operational limits:**
   - In static inventory inspection (`listMcpFromRuntimeSnapshot` / `inspectMcpLayersFromRuntimeSnapshot`), when a same-name entry exists in both `runtime.sqlite` (`config.remote`) and the static workspace file (`config.project`), `listMcpFromRuntimeSnapshot` returns `config.remote` and `inspectMcpLayersFromRuntimeSnapshot` reports a `config.remote`/`config.project` collision. (Full OpenWork runtime engine precedence when org policies like `isolateProjectConfig` are active depends on deployment configuration.)
   - After editing workspace `opencode.json(c)`, trigger **Reload engine** in OpenWork so the engine picks up the static config change.
   - OpenWork UI's per-server enable/disable toggle (`setMcpEnabled`) only toggles entries in `runtime.sqlite`, not static workspace file entries.
   - OpenWork's global fallback (`resolveGlobalOpencodeConfigPath`) shares OpenCode's `~/.config/opencode/opencode.json(c)`. Use `--project <WORKSPACE>` for an OpenWork workspace, or bind `opencode` for the shared global layer.

---

## Safety, Preservation & Batch Guarantees

- **JSONC and TOML editing:** Preserves `//` and `/* ... */` JSONC comments (including comments added inside the managed entry), existing trailing commas, TOML `#` comments (including comments inside Codex `args = [...]` arrays across updates, rollbacks, and disconnects), unknown fields, key ordering, user-owned MCP servers, CRLF (`\r\n`) line endings, and Unix file permissions (e.g. `0o640`).
  - An immediate connect and disconnect restores the tested inline JSONC layouts, including empty objects. If a client or editor changes the file in between, disconnect keeps the new data. OpenWork may add `$schema`. Mixed line endings can normalize to CRLF and adjacent services can move to a new line. Keep a separate copy if you need an exact snapshot for comparison.
- **Two-phase batch `all` preview, commits & safe rollback:**
  - `preview` reuses the exact same target-path conflict detection as `connect` (never writing any files): when a batch `all` run cannot execute as a single command (for example, `openwork` and `opencode` colliding on `<project>/opencode.jsonc`, OpenWork candidate shadowing, or any client conflict/BOM/proxy blocker), `preview --json` sets `"batch_executable": false`, lists structured `"batch_conflicts"` with individual resolution commands, marks colliding clients `"status": "conflict"` / `"would_write": false`, and sets `"would_write": false` (with `"would_write_individually": true`) on other clients so it never misrepresents the batch as executable.
  - `connect all` and `disconnect all` pre-check every target and **stage all temporary files before committing any target**. If any target fails staging (for example, a read-only `.cursor` directory), staged temp files are dropped first, newly created empty parent directories are cleaned up, and zero target files are modified.
  - If a failure occurs mid-commit, already-committed targets are rolled back automatically when safe, distinguishing **first-time additions** (removes the newly added entry) from **updates to an existing binding** (restores the previous binding). If a file was modified or chmod'd concurrently by the user after commit, rollback preserves the user's edits and permissions; if reliable restoration is not possible, the file is left untouched and explicitly listed in `remaining_committed` (never falsely reported as rolled back) alongside secret-free `status` and retry recovery commands.
- **Newly created vs pre-existing/user-modified files on `disconnect`:**
  - If `connect` created a brand-new config file and you have not modified it since, `disconnect` removes that file cleanly (no leftover empty `{}` or empty container).
  - If the file already existed before `connect`, or if you added comments, keys, or other MCP servers after `connect`, `disconnect` keeps the file, surgically removes only `"magpie-rust"`, preserves all subsequent edits (including comments added inside the managed entry in JSONC and Codex TOML), and retains `"mcpServers": {}` in dedicated MCP files (`.mcp.json` / `.cursor/mcp.json`) so strict client schemas (such as Claude Code) remain valid.
- **Exact binary ownership, `--home` disconnect protection & package upgrade resilience:**
  - Invoking via a stable symlink (such as Homebrew `bin/magpie-rust`) records the stable symlink path rather than a versioned Cellar path.
  - When a previously registered versioned path (recorded in Magpie-Rust's verified binding metadata) is replaced by an upgrade, `status` reports `connected_outdated`, `connect` migrates it cleanly, and `disconnect` still removes it when the `--home` matches.
  - **Switching `--home` vs accidental `disconnect`:** For the same OS user, `connect` explicitly migrates a project binding from `--home A` to `--home B` (or between default home and `--home`). By contrast, `disconnect` (both single-client and `all`) refuses to remove a project binding if the requested `--home` does not match the bound `--home`, leaving all files untouched and printing the exact `--home` flag needed to switch back to the original home (or migrate via `connect` first).
  - Any pre-existing `"magpie-rust"` entry without a matching Magpie-Rust binding record — including a hand-written entry with the exact binary and arguments, or a different binary sharing the `magpie-rust` basename — is always reported as `conflict` and never auto-claimed, overwritten, or deleted.
- **Coexistence with v0.13.4 HTTP proxy wiring (`src/clients.rs`):**
  - Project-scoped MCP wiring (`--project <DIR>`) and Claude/Cursor home MCP files (`~/.claude.json`, `~/.cursor/mcp.json`) are separate from `src/clients.rs` proxy files and coexist with zero conflict.
  - If a home/global file (`~/.codex/config.toml`, `~/.gemini/settings.json`, `~/.config/opencode/opencode.json`) has an active `src/clients.rs` proxy marker (`<file>.magpie-rust.json`), `mcp-client` detects it and refuses in-place edits so `magpie-rust doctor` and `magpie-rust disconnect` remain 100% intact. Use `--project <DIR>` or disconnect the proxy before wiring global MCP.
  - Manual/unmanaged proxy fields (without a `.magpie-rust.json` marker) are preserved losslessly.

---

## Project State Storage, Legacy Migration & Recovery

### Where Project Locks & Ownership Records Live

Project-scoped (`--project <DIR>`) lock files (`mcp-client-<sha256>.lock`) and secret-free ownership records (`mcp-created-<sha256>.json`) are **never stored inside the project directory and never stored in `$TMPDIR`**. Instead, they live in the current OS user's stable state directory (with `0700` directory and `0600` file permissions on Unix):

1. `$XDG_CONFIG_HOME/magpie-rust/locks/` (when `XDG_CONFIG_HOME` is set to an absolute, `..`-free path)
2. `$HOME/.config/magpie-rust/locks/` (default on macOS and Linux)
3. `%APPDATA%\magpie-rust\locks\` or `%USERPROFILE%\.config\magpie-rust\locks\` (Windows)

Because this directory belongs to the current OS user rather than `--home` or `$TMPDIR`:
- Rebooting, opening a new shell session, or clearing `$TMPDIR` no longer breaks `status`, binary-upgrade migration (`connect`), or `disconnect`.
- Running commands for the same project with different `--home` flags (or without `--home`) shares the exact same cross-command file lock and ownership record, allowing explicit `connect` migration (`--home A` -> `--home B`) while blocking accidental `disconnect` from a mismatched `--home`.
- Standalone `--home <DIR>` (without `--project`) continues storing its metadata strictly inside `<DIR>/.config/magpie-rust/locks/`.

### Automatic Migration from Legacy `$TMPDIR` Records (`v0.14.1`)

Earlier `v0.14.1` builds stored `--project` ownership records under `$TMPDIR/magpie-rust-mcp-locks/`. When no primary record exists yet in the stable user state directory:

- **Read-only commands (`status`, `preview`)** inspect a valid, current-user-owned, non-symlink, non-world-writable legacy record in `$TMPDIR/magpie-rust-mcp-locks/` **without writing or migrating any files** and note that the record is still in the legacy temporary directory.
- **`connect`** migrates the verified ownership record into the stable user state directory (including when the project file is already up to date) and cleans up the legacy temporary file once the commit succeeds.
- **`disconnect`** removes the managed entry, removes the primary record (if present), and cleans up the legacy temporary record after commit so stale metadata cannot resurface.
- Symlinked, non-regular, world-writable, corrupt, or incomplete legacy files (missing `registered_command` / `registered_args`) are never trusted or followed and never claim hand-written entries.

### Recovery If Legacy `$TMPDIR` Records Were Already Lost

If a project was connected with an earlier build and `$TMPDIR` was cleared (for example, after a reboot or temp cleanup) before upgrading, Magpie-Rust will report `status: "conflict"` and refuse to overwrite or delete the entry because no verified ownership record exists and Magpie-Rust never auto-claims unrecorded `"magpie-rust"` entries.

To recover safely:

1. Inspect the reported client config file (`status <client> --project <DIR>`) and verify that the `"magpie-rust"` entry is your own previous Magpie-Rust binding.
2. Remove **only** the `"magpie-rust"` entry from that config file (leaving all other MCP servers, comments, and settings intact):
   - Claude Code / Gemini CLI / Cursor: remove `"magpie-rust"` under `"mcpServers"`.
   - Codex: remove the `[mcp_servers.magpie-rust]` table in `.codex/config.toml`.
   - OpenCode v2: remove `"magpie-rust"` under `"mcp"."servers"`.
   - OpenWork: remove `"magpie-rust"` under flat `"mcp"`.
3. Re-run `magpie-rust [--home <HOME>] mcp-client connect <client> --project <DIR>` to re-register the entry and create a persistent ownership record in your stable user state directory.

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

### Option A: Register DeskDive Behind Magpie-Rust MCP Router

```bash
magpie-rust mcp add deskdive -- deskdive mcp
```

### Option B: Direct Official Snippets (Read-Only Reference)

DeskDive `v0.5.2` ships automatic descriptors for `claude-code`, `codex`, `opencode`, `cursor`, `antigravity`, and `github-copilot`; the `gemini` and `openwork` snippets below are manual examples.

- **Claude Code / Cursor / Gemini CLI** (`mcpServers`; omit `trust` in Gemini CLI):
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
  *(On Linux, DeskDive `v0.5.2`'s automatic registration also forwards desktop session variable names via `env_vars` without storing values.)*
- **OpenCode v2** (`opencode.jsonc` / `opencode.json`):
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
  *(DeskDive `v0.5.2`'s own `deskdive connect opencode` additionally sets `"pool": true` and `"cwd"` when given an absolute binary path.)*
- **OpenWork `v0.18.83` workspace** (`<workspace>/opencode.jsonc`, manual flat `mcp.<name>` example, UTF-8 without BOM):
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

## Isolated Headless Verification (Single Binary, No Model Spend, No Desktop UI)

```bash
TMP_HOME="$(mktemp -d)"
TMP_PROJ="$(mktemp -d)"

# 1. Register a harmless local stdio backend in the isolated home
magpie-rust --home "$TMP_HOME" mcp add alpha -- python3 /path/to/local-echo-mcp.py alpha

# 2. Connect Claude Code directly to the integrated magpie-rust binary
magpie-rust --home "$TMP_HOME" mcp-client connect claude --project "$TMP_PROJ"

# 3. Verify real Claude Code reads .mcp.json and keeps it Pending approval (no auto-approve)
(cd "$TMP_PROJ" && env -i PATH="$PATH" HOME="$TMP_HOME" claude mcp get magpie-rust)

# 4. Verify real Claude Code spawns magpie-rust mcp serve in isolated user scope (zero model calls)
magpie-rust --home "$TMP_HOME" mcp-client disconnect claude --project "$TMP_PROJ"
magpie-rust --home "$TMP_HOME" mcp-client connect claude
(cd "$TMP_PROJ" && env -i PATH="$PATH" HOME="$TMP_HOME" claude mcp get magpie-rust)
```
