# Moving one client from Magpie to Magpie-Rust

This comparison covers **[Magpie-Rust v0.13.0](https://github.com/wnzai/magpie-rust/releases/tag/v0.13.0)**
and **[yetone/magpie v0.1.7769](https://github.com/yetone/magpie/blob/v0.1.7769/README.md)**.
Magpie-Rust is an independent open-source Rust project with no affiliation with
or endorsement from `yetone/magpie`.

The tables compare workflows. Check provider configuration and behavior before
routing live traffic. For upgrade and downgrade steps, see the
[v0.13.0 notes](releases/v0.13.0.md).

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
```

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

## Decide before importing

| Workflow | Evidence and limits |
| --- | --- |
| Provider data | [The importer](../src/import.rs) reads `providers.json` and optionally `logins.json`. It selects one supported protocol per provider, merges keys, and imports model lists and `quotaGroups`. Review skipped providers, renamed IDs, and endpoints. [Edit one provider](provider-edit.md) in Desktop or with `provider update`. |
| Client setup | [Magpie's agent list](https://github.com/yetone/magpie/blob/v0.1.7769/docs/reference.md#agents) includes Pi and other integrations. [Magpie-Rust](../src/clients.rs) has adapters for Claude Code, Codex, OpenCode, and Gemini CLI. Existing client-side extensions remain the client's responsibility. |
| Routing | [Magpie groups](https://github.com/yetone/magpie/blob/v0.1.7769/README.md#routing-groups) can nest and route by intent. [Magpie-Rust groups](../src/registry.rs) use flat `provider/model` targets. Recreate them and check weights, token windows, and fallback order. Similar mode names do not imply identical scheduling. |
| Authentication | [Magpie subscriptions](https://github.com/yetone/magpie/blob/v0.1.7769/README.md#subscriptions) include Copilot. [Magpie-Rust OAuth](../src/oauth.rs) imports supported Codex, Claude, and Gemini credentials and stores tokens in the registry (`0600` on Unix). Check the account and model before using a paid fallback. |
| Provider plugins | Magpie's [provider host](https://github.com/yetone/magpie/blob/v0.1.7769/docs/subsystems/provider-plugins.md) handles plugin sign-in and requests. Magpie-Rust has no Bun plugin host. Keep the original host running. [Register a selected model](plugin-bridge.md) for loopback Chat Completions and SSE only. Use `plugin/<provider>/<model>` and keep LAN sharing off. |
| Middleware | [Magpie gateway middleware](https://github.com/yetone/magpie/blob/v0.1.7769/docs/subsystems/gateway-middleware.md) can rewrite requests or responses. The [native block-patterns adapter](block-patterns.md) accepts a subset of rules. Run `guard check rules.json`, then `guard on rules.json` and restart. Lookaround and backreferences are unsupported. JavaScript hooks still require Magpie. |
| Tools, pages and adapters | Magpie has [plugin tools](https://github.com/yetone/magpie/blob/v0.1.7769/docs/subsystems/plugin-tools.md), [runtime extensions](https://github.com/yetone/magpie/blob/v0.1.7769/docs/subsystems/plugin-runtime.md), and [agent plugins](https://github.com/yetone/magpie/blob/v0.1.7769/docs/reference.md#agent-plugins). The [Magpie-Rust CLI](../src/lib.rs) has no equivalent extension loader. |
| Client plugins | [Magpie Library](https://github.com/yetone/magpie/blob/v0.1.7769/internal/cli/library_plugin_cli.go) distributes Claude plugins and Pi packages. Importing providers does not install or synchronize them. |
| MCP | Magpie's [MCP router](https://github.com/yetone/magpie/blob/v0.1.7769/docs/subsystems/mcp-router.md) manages servers and tools. Keep the client's own MCP configuration—an HTTP model gateway does not replace the hub. Check [bridge limits](architecture.md) for provider-native tools. |
| Sharing | [Magpie sharing](https://github.com/yetone/magpie/blob/v0.1.7769/README.md#sharing) includes remote configuration and sync. [Magpie-Rust caller keys](../src/share.rs) limit LAN access and usage; they do not synchronize settings. |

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
3. Import after reviewing the preview:

   ```sh
   magpie-rust import-magpie --no-logins
   ```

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

   `disconnect` restores the original client config bytes and permissions from
   `.magpie-rust.bak` (or removes a file created from scratch). If the file or
   backup was edited after connecting, reconcile those edits first. Imported
   providers and groups remain in the Magpie-Rust registry. Stop the background
   gateway with `magpie-rust down` only if you started it for this trial and no other clients are using it.

## CLI size check

The README CLI size ratio compares **the same file type**—two uncompressed,
standalone macOS arm64 CLI executables on disk (not a compressed `.tar.gz`
archive against an uncompressed binary):

| Release asset | File type | Bytes | MiB | SHA-256 |
| --- | --- | ---: | ---: | --- |
| [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) `magpie-rust` (extracted from `magpie-rust-macos-arm64.tar.gz`) | Standalone macOS arm64 CLI executable | 7,045,040 | 6.7 | Archive: `e3e427f6af0100a001354c6fcb55f936927be749e7cced44217f347f42a55e4c` (`3,044,837 B` compressed) |
| [yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) `magpie-cli-darwin-arm64` (published ratio baseline) | Standalone macOS arm64 CLI executable | 116,520,098 | 111.1 | `ab7ee8dcee60358262ffe8e93f99ca78d349e74858265aa00f0c55e99d22dcc1` |
| [yetone/magpie v0.1.7769](https://github.com/yetone/magpie/releases/tag/v0.1.7769) `magpie-cli-darwin-arm64` (feature table pin) | Standalone macOS arm64 CLI executable | 123,446,978 | 117.7 | `1f72d66b1d49efce3babc8beb4be148bdc8d76834f624696fe3873f74052d2af` |

Notes on exactness and scope:

- `Magpie-Rust v0.12.6` extracted to `7,028,304 B` (`6.7 MiB`), while
  `v0.12.7` extracts to `7,045,040 B` (`6.7 MiB`, `+16,736 B`). The README size comparison
  uses the fixed `v0.12.7` release. For the separate local v0.13.0 build,
  see [benchmarks.json](benchmarks.json).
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
gh release download v0.12.7 -R wnzai/magpie-rust -p magpie-rust-macos-arm64.tar.gz
shasum -a 256 magpie-rust-macos-arm64.tar.gz
tar -xOf magpie-rust-macos-arm64.tar.gz magpie-rust | wc -c
```
