# Moving one client from Magpie to Magpie-Rust

This comparison covers **[Magpie-Rust v0.14.6](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.6)**
and **[yetone/magpie v0.1.7847](https://github.com/yetone/magpie/blob/v0.1.7847/README.md)**
(commit `ac8cbed42a9537d38486bcfb0d8495394f7ecb28`).
Magpie-Rust is an independent open-source Rust project with no affiliation with
or endorsement from `yetone/magpie`.

The tables compare workflows. Check provider, MCP, and plugin boundaries before
routing live traffic. For upgrade, ledger verification, and downgrade steps,
see the [v0.14.6 notes](releases/v0.14.6.md).

## Try it locally

Run these tests from the repository root. They launch the real `magpie-rust`
binary against temporary `--home` directories, dummy keys, and local loopback
HTTP mock servers—no provider account or paid API call is needed.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
cargo test --locked --test import_magpie
cargo test --locked --test oauth_subscription
cargo test --locked --test provider_edit
cargo test --locked --test gateway block_patterns
cargo test --locked --test plugin_bridge
cargo test --locked --test mcp
cargo test --locked --test mcp_client
cargo test --locked --test plugin_host --test plugin_upgrade --test plugin_provider
```

Set `MAGPIE_TEST_BUN=/absolute/path/to/bun` to include Bun child-process
execution in `plugin_host` and `plugin_provider`; without it, Bun-specific
process tests skip cleanly while archive unpacking, digest approval, version
switching, and routing checks still run.

The [group failover test](../tests/magpie_pool.rs) creates two local Anthropic
mock providers (`p1/m1` and `p2/m2`) in `group/safe-g` (`routing=failover`) and
sends `POST /v1/messages` with `--duplicate-window-ms 0` so identical payloads
can repeat:

- **Default gateway (`500`/`502`/`503`/`504`)**: when `p1/m1` returns `500`,
  `502`, `503`, or `504`, the caller receives the same status code with
  `x-magpie-failover-skipped` (containing
  `requires_idempotency_or_failover_on_5xx`), and the test asserts `p2`
  received **zero** requests.
- **Default gateway (`429`)**: when `p1/m1` returns `429`, the gateway fails
  over to `p2/m2`, which receives **one** request and answers `200` with
  `x-magpie-provider: p2`.
- **Opt-in 5xx policies**: the same test separately checks
  `--shared-idempotency` (503 without `Idempotency-Key` stays blocked; 503 with
  a non-empty `Idempotency-Key` fails over to `p2`) and explicit
  `--failover-on-5xx` (unkeyed 503 fails over to `p2`).

The [import tests](../tests/import_magpie.rs) cover dry-run preview, provider
name collisions, multi-key pools, `quotaGroups`, and byte-for-byte restoration
of Claude Code and Codex settings. The [OAuth tests](../tests/oauth_subscription.rs)
use synthetic credentials against local mock token endpoints.

By contrast, the website's interactive demo and desktop screenshots are
client-side simulated/mock previews: they run purely in the browser or headless
capture harness and do not touch your local files or send gateway requests.

## Runtime modes, approval boundaries, and use cases

Magpie-Rust separates three distinct runtime layers so you only opt in to what
you need:

1. **Native Rust / Tauri gateway and MCP layer (default, zero Bun/Node required)**
   - **What works:** HTTP model gateway, native [`block-patterns`](block-patterns.md)
     guard, built-in [`mcp serve`](mcp.md) stdio router (starts with an empty
     registry and needs no gateway, model, or account), optional loopback
     [`mcp hub`](mcp-hub.md) (Streamable HTTP on `127.0.0.1` only, per-client
     bearer token files, `--idle` reaping, and opt-in `--share-stateless` for
     reviewed stateless stdio backends), opt-in [`--on-demand`](mcp-on-demand.md)
     tool discovery (`find_tools` + `tools/list` refresh), per-client
     `mcp policy` (`--allow` allowlists and per-process `--limit` caps),
     read-only `mcp doctor --probe`, `mcp pin` tool-definition digest pinning
     and drift blocking, conflict-safe [`mcp-client`](mcp-client.md) wiring for
     six clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`),
     optional read-only `mcp-client deskdive-guide`, and the Desktop
     **Extensions** tab ([`desktop-extensions.md`](desktop-extensions.md)).
   - **Limits:** No MCP OAuth, SSE transport, progress forwarding, event replay,
     resource subscriptions/templates, remote/LAN MCP sharing, or Magpie Library
     client-plugin/skill sync. OpenWork wiring requires `--project <WORKSPACE>`
     (flat `mcp` map, no `--home`/`--global`), does not mutate OpenWork's
     private `runtime.sqlite`, refuses UTF-8 BOM or mixed flat/nested OpenCode v2
     layouts, and requires **Reload engine** in OpenWork after static edits.
   - **Best for:** Lightweight pure-Rust gateway + MCP routing with strict
     per-client tool allowlists, call caps, pin drift protection, and reversible
     multi-client wiring (including OpenWork).

2. **Optional local Bun plugin host (`plugin host`, off by default)**
   - Requires a separately installed Bun executable on an absolute `PATH`.
     Magpie-Rust never auto-downloads Bun or plugins and has no online
     marketplace. **Bun runs with your OS privileges** (not a sandbox).
   - **Plugin tools ([`plugin-host.md`](plugin-host.md)):** Exposes reviewed
     local OpenCode `tool` plugins (JSON Schema or common Zod v3/v4) over MCP
     stdio (`plugin host mcp --name NAME`), attachable behind `mcp add`. Uses a
     fresh Bun process per call by default (opt-in `--reuse-idle-ms 1..1000` for
     trusted stateless tools, see [`plugin-reuse-experiment.md`](plugin-reuse-experiment.md)).
     *Limits:* tools only; empty `ctx` identity; no shared JS session, agent
     client API or media attachment conversion. `skills:read` requires an explicit
     `plugin host skills import` grant. Built-in agent adapters and offline pages
     are package/platform-specific and reported by `plugin check` (run `plugin check --help` first); custom agent
     adapters and runtime extensions remain unsupported.
   - **Provider plugins ([`plugin-provider-host.md`](plugin-provider-host.md)):**
     Foreground loopback Chat/Responses/SSE daemon (`plugin host serve --provider`) for
     reviewed OpenAI-compatible, OpenAI, or no-SDK catalogs. Use an explicit API key (`--api-key-env`) or
     `--oauth` after local plugin login. Set a separate `--gateway-key-env`
     and connect via `plugin discover` and `plugin add`. *Limits:* account selection,
     provider migration, usage, check-ins, model catalog downloads, SDK protocol conversion, and
     `chat.headers`.
   - **Gateway middleware ([`plugin-host.md#gateway-middleware`](plugin-host.md#gateway-middleware),
     [中文说明](plugin-host.zh-CN.md)):** Offline `cases.json` verification
     (`plugin host check-middleware`) and per-process foreground opt-in
     (`serve --middleware ... --middleware-hook request|response|both|event`)
     matching exact `POST /v1/chat/completions` and one exact model on a direct
     loopback upstream. *Limits:* plain-text `messages` and
     `choices[].delta.content` only; excludes model/provider context, reasoning
     fields (`think-tags` `to_content`), tool-argument rewrites
     (`fix-tool-args`), other protocols, combined request+stream hooks,
     `magpie.hooks`, and `moejs`.
   - **Best for:** Running specific reviewed local OpenCode tool packages, a
     Chat/Responses/SSE provider plugin with an API key or compatible OAuth, or audited Chat middleware
     without keeping original Magpie running.

3. **Original Magpie loopback bridge (`plugin list/discover/add/routes/remove`)**
   - Keep original Magpie running on loopback and register selected models as
     `plugin/<provider>/<model>` ([`plugin-bridge.md`](plugin-bridge.md), LAN
     sharing off, Chat Completions and SSE only).
   - **Best for:** Workflows that still depend on original Magpie for plugin
     sign-in flows the local host cannot handle, managed plugin accounts/auto-updates, full `moejs`
     middleware or `magpie.hooks`, GUI plugin pages, Library sync, or
     non-Chat/unsupported provider plugins.

### Opt-in switches, approvals, independent rollback, and Desktop UI

- **On-demand / opt-in switches:** `mcp serve` starts with an empty registry;
  `mcp hub`, `--on-demand`, `--share-stateless`, `--middleware`, and
  `plugin host enable` are all off until explicitly enabled. Toggle individual
  entries with `mcp enable|disable` and `plugin host enable|disable`.
- **Approval boundaries:** Local plugins require `plugin host inspect` →
  `plugin host trust --sha256` (registered disabled) → explicit `enable`; any
  file change invalidates trust. `mcp.json` is guarded by `mcp.approved`
  (SHA-256) and optional `mcp pin` tool-definition digests. `mcp-client` never
  writes client auto-approval flags (`trust: true`, `permission: "allow"`,
  `approval_policy`, `enableAllProjectMcpServers`): Claude `.mcp.json` stays
  `Pending approval`, Codex requires a trusted project, Gemini omits `trust`,
  and optional `mcp-client deskdive-guide` keeps DeskDive's local HUD `Confirm`
  boundary intact.
- **Independent plugin version switching & rollback:** Verify local npm
  tarballs without running scripts (`plugin host unpack --integrity sha512-...`),
  then switch or roll back plugin directories without updating Magpie-Rust via
  `plugin host update --name NAME /abs/v2 --json` → `--accept DIGEST` →
  `enable` and `plugin host rollback --name NAME --json` → `--accept DIGEST` →
  `enable` ([details](plugin-host.md#switch-versions-without-updating-magpie-rust--单独更新与回退)).
  An update saves one previous approval. Accepting a rollback uses that
  approval and clears the history. Both actions disable the plugin and
  invalidate prior MCP sessions and switch previews. Enable the plugin again
  and reconnect the client after either change.
- **Desktop UI entry:** The Tauri Desktop app's **Extensions** tab
  ([`desktop-extensions.md`](desktop-extensions.md)) opens offline even before a
  gateway upstream is configured, shows registered MCP backends across all six
  clients and local plugin trust/drift status without exposing secrets, `argv`,
  or host source paths, requires inline `Confirm` / `Cancel` before any
  enable/disable, runs `mcp doctor --probe` only when clicked (read-only tool
  lists, zero tool calls), and degrades gracefully on older CLIs.

## Decide before importing

| Workflow | Evidence and limits |
| --- | --- |
| Provider data | [The importer](../src/import.rs) reads `providers.json` and optionally `logins.json`. It selects one supported protocol per provider, merges keys, and imports model lists and `quotaGroups`. Review skipped providers, renamed IDs, and endpoints. [Edit one provider](provider-edit.md) in Desktop or with `provider update`. |
| Client setup | [Magpie's agent list](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md#agents) includes Pi and other integrations. [Magpie-Rust](../src/clients.rs) has HTTP gateway adapters for Claude Code, Codex, OpenCode, and Gemini CLI, plus conflict-safe [`mcp-client`](mcp-client.md) MCP binding for `openwork`, `opencode`, `claude`, `codex`, `gemini`, and `cursor` (with OpenWork `--project <WORKSPACE>` flat `mcp` handling and zero `runtime.sqlite` mutation). Existing client-side extensions remain the client's responsibility. |
| Routing | [Magpie groups](https://github.com/yetone/magpie/blob/v0.1.7847/README.md#routing-groups) can nest and route by intent. [Magpie-Rust groups](../src/registry.rs) use flat `provider/model` targets. Recreate them and check weights, token windows, and fallback order. Similar mode names do not imply identical scheduling. |
| Authentication | [Magpie subscriptions](https://github.com/yetone/magpie/blob/v0.1.7847/README.md#subscriptions) include Copilot. [Magpie-Rust OAuth](../src/oauth.rs) imports supported Codex, Claude, and Gemini credentials and stores tokens in the registry (`0600` on Unix). Check the account and model before using a paid fallback. |
| Provider plugins | Magpie's [provider host](https://github.com/yetone/magpie/blob/v0.1.7847/docs/subsystems/provider-plugins.md) handles plugin sign-in and requests. Magpie-Rust's optional local Bun [`plugin host serve`](plugin-provider-host.md) supports API keys or `--oauth` with compatible plugins. The [original package tests](magpie-parity.md) simulate authorization and upstream traffic. For unsupported sign-in flows and managed accounts, keep original Magpie running and [bridge a selected model](plugin-bridge.md) on loopback. |
| Middleware | [Magpie gateway middleware](https://github.com/yetone/magpie/blob/v0.1.7847/docs/subsystems/gateway-middleware.md) can rewrite requests or responses. Magpie-Rust provides the native [`block-patterns`](block-patterns.md) guard (`guard check` / `guard on`), offline `cases.json` verification (`plugin host check-middleware`), and opt-in foreground Bun [`serve --middleware`](plugin-host.md#gateway-middleware) (`request`/`response`/`both`/`event` on direct loopback `POST /v1/chat/completions`, plain text / `choices[].delta.content` only). Full `moejs` hooks, tool-arg/reasoning rewrites, non-Chat protocols, and `magpie.hooks` still require original Magpie. |
| Tools, pages and adapters | Magpie has [plugin tools](https://github.com/yetone/magpie/blob/v0.1.7847/docs/subsystems/plugin-tools.md), [runtime extensions](https://github.com/yetone/magpie/blob/v0.1.7847/docs/subsystems/plugin-runtime.md), and [agent plugins](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md#agent-plugins). Magpie-Rust's optional local Bun [`plugin host mcp`](plugin-host.md) runs reviewed OpenCode `tool` plugins (JSON Schema / Zod v3/v4) over MCP stdio with independent `unpack`/`update`/`rollback` version switching. Explicit `skills:read` snapshots use `plugin host skills --help`; built-in agent adapters and offline pages are package/platform-specific and reported by `plugin check` (run `plugin check --help` first). There is no shared JS session, custom agent-adapter API, or runtime extension support. |
| Client plugins | [Magpie Library](https://github.com/yetone/magpie/blob/v0.1.7847/internal/cli/library_plugin_cli.go) distributes Claude plugins and Pi packages. Importing providers does not install or synchronize them. |
| MCP | Magpie's [MCP router](https://github.com/yetone/magpie/blob/v0.1.7847/docs/subsystems/mcp-router.md) manages servers and tools. Magpie-Rust now ships a native Rust [`mcp serve`](mcp.md) stdio router (empty by default, per-client `--allow`/`--limit` policy, `--probe`, `pin`), optional loopback [`mcp hub`](mcp-hub.md) (token-authenticated Streamable HTTP, `--idle`, opt-in `--share-stateless`), opt-in [`--on-demand`](mcp-on-demand.md) discovery, [`mcp-client`](mcp-client.md) wiring for 6 clients (including OpenWork, zero auto-approve), and the Desktop [Extensions](desktop-extensions.md) tab. Excludes MCP OAuth, SSE transport, progress forwarding, event replay, resource subscriptions/templates, remote/LAN MCP sharing, and Library sync. Check [bridge limits](architecture.md) for provider-native tools. |
| Sharing | [Magpie sharing](https://github.com/yetone/magpie/blob/v0.1.7847/README.md#sharing) includes remote configuration and sync. [Magpie-Rust caller keys](../src/share.rs) limit LAN access and usage; they do not synchronize settings. `mcp hub` is loopback-only (`127.0.0.1`). |

## Move one client and roll back

1. Close the client and back up its settings plus any existing Magpie-Rust
   registry. Check which gateway the client currently uses, and avoid letting
   both projects edit the same file. For an isolated test copy, pass
   `--home DIR` before every subcommand. Use `--from PATH` on `import-magpie`
   to point at a specific `providers.json`.
2. Preview without writing:

   ```sh
   magpie-rust import-magpie --dry-run --no-logins
   ```

   Review the proposed IDs, protocols, warnings, and skipped entries. On Unix
   the default source is `~/.config/magpie/providers.json`. Without
   `--no-logins`, a sibling `logins.json` may also be imported.

   A sibling `settings.json` supplies model picker preferences by default.
   Review `model_picker_changes` in the JSON preview. Use `--no-visibility`
   to leave picker preferences alone. An unreadable or malformed preferences
   file stops the import before writing. Existing rules for the same client
   are kept unless you use `--overwrite`, which also replaces matching providers.

   The gateway applies `visible`, `hiddenModels` (including `*`), `pickedModels`
   and `orderedModels` before pagination. An empty allowlist stays empty.
   Family selections expand to matching provider IDs at import. Compare
   `/agent/claude/v1/models` with `/v1/models` on your local gateway before
   connecting a client. A named agent header overrides the URL prefix.
   These are picker preferences only. They do not block requests, recreate
   routing groups or migrate global `disabledModels` rules. Nonempty global blocks
   stop migration even with `--no-visibility`. Keep the original gateway in place
   until these rules can be enforced. Check the preview's warnings before switching.

   **Account scopes.** Use a fresh isolated registry. A static catalog is the
   maximum request scope, also for explicit prefixes, aliases and groups.
   Enabled keys are matched by Magpie KeyID. A shared pool is accepted only
   when every active key has the same effective scope. A pool can retry another
   key. For single-slot checks, supply separately verified one-key entries with
   distinct IDs and request `provider/model`. Unbound duplicate bare names and
   unlisted models fail locally. Model picker edits cannot grant access.
   `noModels`, missing static catalogs, incompatible pools, unknown owners and
   unsupported restrictions appear as blocked warnings. A subscription requires
   one unambiguous login with a verified explicit `models` string list.
   Ordinary dynamic logins are skipped, never replaced with a default menu.

   `--overwrite` cannot reassign a route to a different account, change its
   enabled state or replace a different manual model list. A skipped entry leaves
   its existing configuration active. Review stale routes separately. Back up
   the private registry before applying, stop the isolated gateway and restore
   the entire previous file (or discard the new isolated home) to roll back.
   Restore before downgrading to an older binary that ignores imported scopes.

   迁移前请先预览。默认读取同目录下的 `settings.json`，保留各客户端的模型显示范围和顺序。使用 `--no-visibility` 可跳过。模型隐藏只影响列表。全局禁用规则会阻止迁移，静态许可跟随账号，异权密钥池和缺少可靠目录的订阅会列出拒绝原因。同名模型请显式指定账号前缀。回滚时停掉隔离网关，恢复原注册表后再切换旧版。
3. Import after reviewing the preview:

   ```sh
   magpie-rust import-magpie --no-logins
   ```

   Run `import-magpie --dry-run --json` against the intended destination first.
   `oauth_logins_found` counts source entries read, while `oauth_logins_eligible`
   counts entries accepted for import planning. For a single dynamic login,
   `dynamic_login_existing_model_count` reports the local catalog size only if
   exactly one enabled subscription matches its account and endpoint. It does
   not verify live availability or replace credentials. `matching_existing_routes`
   counts same-name bindings with matching identity, model list and enabled state.

   If every requested entry is blocked and no picker rule changes, the normal
   import exits with code 1. The report remains on stdout, including with
   `--json`. A subscription without a static model list cannot create a route.
   Verify the account's allowed models before retrying. A dry run, a matching
   existing route or a successful partial import still returns 0 by default.

   Add `--reject-partial` to stop the entire write if the importer blocks or
   skips requested entries, including an existing route skipped without
   `--overwrite`. The preview still reports `partial` so you can review it.
   This guard covers the importer's supported inputs. Check groups, client
   bindings, account permissions and real model availability separately.

   导入前先看预览。若有条目被阻止或跳过，`--reject-partial` 会取消本次整批写入。
   已匹配的订阅模型数来自本地目录，实际可用模型还需与原服务核对。
   若所有请求的条目都被阻止且没有更新模型选择规则，普通导入会保留报告并以 1 退出。
   缺少静态模型列表的订阅无法创建路由，请核实账号允许使用的模型后再试。

   Existing providers with the same name are skipped unless you pass
   `--overwrite`. The import writes only to the Magpie-Rust registry and leaves
   the original Magpie files untouched. Because the registry can store
   credentials, keep it private (`0600` on Unix).
4. Replace `p1/m1` and `p2/m2` with two compatible `provider/model` pairs from
   your import (pick a different group name if `safe-g` already exists):

   ```sh
   magpie-rust group add safe-g models=p1/m1,p2/m2 routing=failover
   magpie-rust claude group/safe-g
   magpie-rust up
   magpie-rust doctor
   ```

5. Confirm the active port and client binding in `magpie-rust doctor` before
   sending a real request. A healthy local listener does not prove an upstream
   accepts your credentials. Automatic failover to a paid backup can incur
   charges, and a `5xx` or read timeout can follow an already-processed `POST`,
   so review idempotency before enabling `--shared-idempotency` or
   `--failover-on-5xx`.
6. To roll back, close Claude Code and run:

   ```sh
   magpie-rust disconnect claude
   ```

   Run `magpie-rust reset --dry-run` to check Claude, Codex, OpenCode and Gemini
   without writing. Use `magpie-rust reset` to restore all four or
   `magpie-rust reset claude` for Claude alone. Restart the affected clients.
   A conflict stops the entire reset before any client is changed. The preview
   checks content only. The actual reset rechecks under lock and tests permissions.

   New bindings record the previous gateway route. Reset restores that route
   or removes the binding if there was no earlier route. Rebinding keeps the
   original restore point. A route edited separately stops the whole reset.
   Older backups with no route history restore files and leave the route in
   place with a notice. The preview lists route changes under `would_restore_routes`.

   Unchanged files are restored byte for byte or removed if created by the gateway.
   Claude, Codex, OpenCode and Gemini can keep later edits to unrelated settings
   when the backup and managed fields still match. OpenCode accepts JSONC.
   Gemini checks both settings.json and .env. The separate Codex profile file
   still needs to match exactly before removal. A changed proxy list or picker options can
   require manual reconciliation. Keep the backup and run `magpie-rust doctor`
   to inspect conflicts. Providers, logins, groups, usage and plugin bindings stay intact.

   一键还原前可用 `magpie-rust reset --dry-run` 只读预览。运行 `magpie-rust reset`
   还原四个内置客户端，或用 `magpie-rust reset claude` 只还原 Claude。重启相应客户端后生效。
   四个客户端都会保留后来修改的无关设置。Gemini 会一起核对设置和 .env。
   单独生成的 Codex 配置文件如果被改动，会停止还原以免误删。
   新版接入会记住首次接入前的网关路由。还原时会切回原路由，原来没有就移除。
   旧备份如果缺少路由记录，会提示并保留现有路由，仍可还原客户端文件。
   遇到配置冲突会整批停止。订阅、供应商和用量记录都会保留。

   To move existing client bindings to a new loopback listener, first close
   the clients and start your own gateway at the new address. Preview the
   exact old address, review the selected bindings, then apply the same move:

   ```sh
   magpie-rust rewire --from 127.0.0.1:8787 --to 127.0.0.1:8788 --dry-run
   magpie-rust rewire --from 127.0.0.1:8787 --to 127.0.0.1:8788
   ```

   `rewire` updates the built-in clients' verified managed settings together
   (including both WorkBuddy model catalogs, both Gemini files and the separate Codex profile). It keeps the
   original backups, models, gateway routes and unrelated settings, and leaves
   bindings for other addresses or registries alone. A conflict stops the
   batch, including edits to the generated Codex profile itself. The preview
   checks content without writing; apply checks permissions and rechecks under
   lock. Use `--json` for client names and addresses only. The listener and
   gateway configuration are not changed by this command.

   Markers created before registry ownership was recorded require explicit
   confirmation. If you have verified they belong to this registry, add
   `--adopt-legacy` to preview and apply. The saved route must match the current
   registry route and the old binding must still be verifiable from its backup.
   Markers without route history must be rebound individually. Existing markers
   owned by another registry are skipped even with this flag.
   WorkBuddy bindings are eligible only when their restore state belongs to the selected home and records the exact old listener. Custom model entries remain in place. An untracked catalog is left alone. A changed managed endpoint or a path outside the selected home stops the batch.

   Stop the background
   gateway with `magpie-rust down` only if you started it for this trial and no other clients are using it.

   For MCP client bindings, preview and roll back independently with
   `magpie-rust mcp-client preview <client> --project DIR`,
   `magpie-rust mcp-client connect <client> --project DIR`, and
   `magpie-rust mcp-client disconnect <client> --project DIR` (which surgically
   removes only `"magpie-rust"` and preserves later user edits; see
   [`mcp-client.md`](mcp-client.md)). For local Bun plugins, switch or roll back
   versions without updating Magpie-Rust via `plugin host update` and
   `plugin host rollback` ([`plugin-host.md`](plugin-host.md#switch-versions-without-updating-magpie-rust--单独更新与回退)).

## CLI size check

The README CLI size ratio compares **the same file type**—two uncompressed,
standalone macOS arm64 CLI executables on disk (not a compressed `.tar.gz`
archive against an uncompressed binary):

| Release asset | File type | Bytes | MiB | SHA-256 |
| --- | --- | ---: | ---: | --- |
| [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) `magpie-rust` (extracted from `magpie-rust-macos-arm64.tar.gz`) | Standalone macOS arm64 CLI executable | 7,045,040 | 6.7 | Archive: `e3e427f6af0100a001354c6fcb55f936927be749e7cced44217f347f42a55e4c` (`3,044,837 B` compressed) |
| [yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) `magpie-cli-darwin-arm64` (published ratio baseline) | Standalone macOS arm64 CLI executable | 116,520,098 | 111.1 | `ab7ee8dcee60358262ffe8e93f99ca78d349e74858265aa00f0c55e99d22dcc1` |
| [yetone/magpie v0.1.7769](https://github.com/yetone/magpie/releases/tag/v0.1.7769) `magpie-cli-darwin-arm64` (v0.13.5 feature table pin) | Standalone macOS arm64 CLI executable | 123,446,978 | 117.7 | `1f72d66b1d49efce3babc8beb4be148bdc8d76834f624696fe3873f74052d2af` |
| [yetone/magpie v0.1.7847](https://github.com/yetone/magpie/releases/tag/v0.1.7847) `magpie-cli-darwin-arm64` (v0.14.6 feature table pin) | Standalone macOS arm64 CLI executable | 122,601,138 | 116.9 | `c444bfae0583bceead52641c85d7773ee675ecf602fd3665ef079e18841711d8` |

Notes on exactness and scope:

- `Magpie-Rust v0.12.6` extracted to `7,028,304 B` (`6.7 MiB`), while
  `v0.12.7` extracts to `7,045,040 B` (`6.7 MiB`, `+16,736 B`). The README size comparison
  uses the fixed `v0.12.7` release. For the separate local `v0.14.6` build
  record, see [benchmarks.json](benchmarks.json). Published `v0.14.6` release
  archive checksums appear in that release's `SHA256SUMS.txt`; new binary sizes
  are not estimated here before release artifacts are built.
- Against the pinned `v0.1.7254` baseline (`docs/benchmarks.json`),
  `116,520,098 ÷ 7,045,040 ≈ 16.54`, which rounds to **`17×`**.
- `yetone/magpie` ships a broader feature set (embedded UI/runtime, plugin
  infrastructure, etc.) than Magpie-Rust's smaller gateway scope. Disk size
  measures only these specific executables and says nothing about runtime
  speed, memory usage, desktop installer size, or feature parity.

Reproduce locally:

```sh
gh api repos/yetone/magpie/releases/tags/v0.1.7254 --jq '.assets[] | select(.name == "magpie-cli-darwin-arm64") | .size'
gh api repos/yetone/magpie/releases/tags/v0.1.7769 --jq '.assets[] | select(.name == "magpie-cli-darwin-arm64") | .size'
gh api repos/yetone/magpie/releases/tags/v0.1.7847 --jq '.assets[] | select(.name == "magpie-cli-darwin-arm64") | .size'
gh release download v0.12.7 -R wnzai/magpie-rust -p magpie-rust-macos-arm64.tar.gz
shasum -a 256 magpie-rust-macos-arm64.tar.gz
tar -xOf magpie-rust-macos-arm64.tar.gz magpie-rust | wc -c
```

## Keeping subscriptions signed in

This renews OAuth logins, not paid plans. Requests already trigger renewal near expiry and on an authentication failure. For an idle account, first verify the provider name with `magpie-rust auth status`. Only after you decide which app owns renewal, you can start the gateway with a named provider.

```sh
magpie-rust serve --renew-idle codex-oauth
```

For a managed gateway, set `MAGPIE_RUST_RENEW_IDLE=codex-oauth` in its configuration file and restart it. Separate multiple provider names with commas. Remove the setting and restart to stop idle checks. The default is off. The gateway checks selected, enabled providers at startup and every minute. Accounts with known expiry and a refresh token are renewed within two minutes of expiry, without sending a model prompt. A failed idle check waits five minutes before retrying, or one hour for a permanent authentication error. Check `/api/status` for `renew_idle` and the provider's refresh health.

Gateways and manual refreshes using one writable Magpie-Rust registry coordinate per provider. Separate registries, aliases of the same account, the original Magpie and the vendor's own CLI do not share this lock. A provider can replace a refresh token when it is used. Do not keep two independent apps renewing the same login. Importing copies credentials and does not write new tokens back to the source. Restoring an old file cannot undo server-side rotation. Keep the source sign-in available and be prepared to sign in again if you switch back.

订阅续期指更新登录状态，不会续费。平时有请求时会自动检查登录。确认只由 Magpie-Rust 管理续期后，可用上面的命令为指定账号开启空闲检查。试用期间不要让原版和 Rust 版同时刷新同一份登录。原版文件不会被写回，服务端若已轮换凭据，切回时可能需要重新登录。
