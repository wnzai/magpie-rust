# Changelog

All notable changes to Magpie-Rust are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Dates use UTC.

## [Unreleased]

## [0.14.23] - 2027-01-02

### Plugins and security

- Plugin review and approval resolve trimmed entry paths and conditional root exports the same way. Changing the selected entry requires a new approval (#338).
- On Unix, staged registry files that hold provider keys, OAuth settings, proxies or quota probe `quota_groups.headers` are set to `0600`, including symlinked targets (#340, #355).
- Redacted errors no longer end in dangling delimiters, and short Cookie names are not treated as secrets. `plugin host configure` and `list` report runtime-only configuration as `configured` (#354).

### Routing and usability

- Intent classifiers use the provider's real endpoint, including base paths such as `/api` or `/v4`, and read Chat replies (#343). Failures write an `intent_classifier_failed` event, appear in `/api/status` `classifier_failures`, and show the fallback member on the web and desktop dashboards (#349, #354). Routing still falls back to declaration order.
- Web `/dashboard` onboarding matches all 12 registry presets, including model, endpoint and key variable (#354).
- A local `429 all_accounts_in_cooldown` no longer counts toward `--max-identical-requests` and refunds its `X-Magpie-Task-Id` request and byte debits when no upstream was contacted (#344, #355).
- A Responses turn that stops as `incomplete` on `max_output_tokens` is saved and can be continued. Filtered turns are still rejected (#354).
- Caller and provider budget checks read ledger window batches exactly and faster. Daily tokens and monthly spend for limited callers are reserved while requests are in flight and settled or refunded when they end. Embedding input stays in usage and billing but no longer affects prompt cache rates ([yetone/magpie#12099](https://github.com/yetone/magpie/issues/12099)) (#351, #355).

### Errors and streaming

- Gemini JSON and SSE bridges reject a non-null upstream `error` with HTTP 502 or a Gemini error event, while missing or `null` error fields are accepted across all bridges (#350, #352).
- Chat `content_filter` stops become a Messages refusal or an incomplete Responses turn, and a reasoning-only `length` stop can finish (#341).
- A Chat stream that ends cleanly after a valid final choice finishes without `[DONE]`. Provider `Retry-After` waits are capped at 600 seconds by default (`--retry-after-cap-secs`), including streams and HTTP 200 wrapped errors (#347, #355).
- Bare SSE JSON error lines end as typed errors and count as failures. `null` Messages usage counters are normalized (#348).
- Paused or open gates return HTTP 503 with `error.code` `gateway_blocked` and recovery steps (#353).

### Gateway and clients

- Keyless loopback proxy and management requests, including with `--share`, require a trusted local Host, Origin and `Sec-Fetch-Site`. This blocks cross-site and DNS-rebinding requests. Trusted desktop origins can be listed in `MAGPIE_RUST_PROXY_ORIGINS` (#345, #355).
- The active upstream key is redacted from wrapped JSON errors, repeated response headers, reassembled SSE events and resumed streams, with or without `--privacy` (#355).
- Client connect and disconnect preflight every binding before writing, refuse aliased destinations, check Gemini `.env` files and keep later Codex edits on disconnect (#337, #339).
- MCP doctor explains an outdated Bun runtime and how to update it. The docs list HTTP 413 for oversized provider JSON bodies (#342, #346).

## [0.14.22] - 2027-01-02

### Fixed

- An idle gateway no longer polls upstreams or proxies. The dashboard shows when the last TCP check ran and what it checked.
- Providers sharing an OAuth refresh token, client and token endpoint now share the same retry window after a failed exchange. Independent grants can still refresh concurrently.
- On oversized output or timeout, `quota --antigravity-usage` stops the agy process group on Unix or its job on Windows, including children holding stdout open.

## [0.14.21] - 2027-01-02

v0.14.20 was never published because CI did not produce a complete release. All its changes are included in v0.14.21.

### Fixed

- After a temporary OAuth refresh failure, automatic requests for the same provider and credentials share the error for one second. This prevents a second exchange while the gateway switches to a backup. Manual refresh and new credentials can still proceed immediately.
- `quota --antigravity-usage` now reports `unsupported_schema` as soon as output exceeds 1 MiB, even if the producer stays alive. A descendant holding stdout open without crossing the limit still triggers the five-second timeout.

## [0.14.19] - 2027-01-02

### Fixed

- If `magpie-rust setup` detects none of Claude Code, Codex, OpenCode or Gemini CLI, the agent prompt now defaults to `none`. Pressing Enter no longer writes Claude Code settings on a machine without it. A detected client is still the default.
- If a provider is configured but no client is connected, `magpie-rust status` now ends with the same bind command that `magpie-rust doctor` suggests. `status --json` is unchanged.

## [0.14.18] - 2027-01-02

### Fixed

- If you pick no coding agent in `magpie-rust setup` (for example `none`), setup now says that only the provider was saved and no client is connected yet, and prints the command to connect one, such as `magpie-rust claude <provider/model>`. Before, it told you to run `claude` directly as if its requests already went through the gateway. With `--no-wire` it no longer lists agents as wired, and with `--no-up` it asks you to start the gateway first. Picking an agent shows the same message as before.

## [0.14.17] - 2027-01-01

### Fixed

- If your port is busy, Magpie checks that it can bind to another port before suggesting it. The command keeps your original subcommand and quotes the address so you can paste it into zsh.
- If a request contains invalid UTF-8 or broken JSON, the error tells you what to fix before trying again.
- If JSON goes deeper than the existing 127-level limit on `/v1/responses`, the error now tells you the limit. Messages and Chat still pass deeply nested requests through unchanged.

## [0.14.16] - 2027-01-01

### Fixed

- Some providers return HTTP 200 even when the request failed. Magpie now counts these replies as failures and keeps any input and output tokens the provider reported. Earlier records stay unchanged. 升级前记录的 HTTP 200 包装错误不会重新计算，之后的才会计为失败。
- If a provider is overloaded, Magpie can try another account before streaming starts. If the request itself is invalid or exceeds the context window, you get the original error without spending another account’s quota.
- Large replies and compressed requests work across more clients. A slow stream has a separate idle timeout, and a busy model no longer puts unrelated models on hold.

### Added

- Connect an API key in one step, test the provider and choose a single account or a group from the redesigned dashboard.
- Use Codex with Chat providers and continue a conversation with its previous response ID. Claude and Codex can also use models from local plugins.
- Route enabled [local provider plugins](docs/plugin-provider-host.md) through the main gateway and groups with optional `@provider#slot` selection. Login supports conditional prompts, API keys and session file imports. On an upstream 401 the host can rotate the rejected OAuth token and retry once.

### Changed

- Claude one-hour cache writes are shown separately and priced at twice the normal input rate. See the [upgrade notes](docs/releases/v0.14.16.md).
- Reading a legacy plugin credential migrates it atomically into version 2 under `accounts[provider]`, retaining the approved digest, profile, plugin fields and Unix 0600 permissions. Older releases cannot read version 2. Before downgrading, restore a private pre-upgrade backup or sign in again on the older release.
- Caller session and agent headers remain available to plugin hooks and only reach the upstream when explicitly set by the plugin. Non-string header values are ignored.

## [0.14.15] - 2027-01-01

### Fixed

- Preserve leading and trailing TOML comments when binding or switching Codex models, including the managed endpoint and provider fields. Disconnect still restores the original bytes.
- See the [release notes](docs/releases/v0.14.15.md) for routing, usage and upgrade details.

## [0.14.11] - 2026-12-31

### Added

- Inspect active requests in the CLI and API (#220).

### Fixed

- Wait for MCP stdio child cleanup after failed startup, cancellation and shutdown (#219).
- Gate README and website downloads on published assets (#217, #218).

## [0.14.10] - 2026-12-31

### Added

- Route by conditions and nested groups (#211). Automatic intent classification is opt-in. Configure both a group `classifier` (`provider/model`) and an intent rule. A supplied `x-magpie-intent` takes precedence. Without that header, the configured provider may receive the intent labels and up to 4,096 characters of the current user turn, excluding prior turns and tool results. This extra inference can incur charges. Omit the classifier to keep classification off.
- Publish Library skills to Claude and Codex and revoke managed copies. Review locally edited files after revocation (#212).
- Renew remote MCP OAuth grants across processes and keep HTTP+SSE resource sessions open (#213). Compatibility depends on the service and transport.
- Download the native Linux ARM64 CLI (`magpie-rust-linux-arm64.tar.gz`) from Releases (#215). Linux desktop packages remain x86_64. Check each client, provider and plugin against your workflow before migration.

## [0.14.9] - 2026-12-31

### Fixed

- Explain bridge failures and record each upstream attempt without exposing credentials (#206).
- Raise the default request-body limit to 32 MiB (#207).
- Isolate doctor port tests and avoid copying complete request frames (#208).
- Cool down exhausted HTTP 422 quota members without affecting other models (#209).
- Preserve Claude Code inline system turns during Messages-to-OpenAI failover, including explicitly empty max-token truncations (#210).

## [0.14.8] - 2026-12-30

### Added

- Install original Magpie plugins directly and list their sign-in options with `auth-methods`. The [English and Chinese checklist](docs/magpie-parity.md) shows which features still differ (#198).
- Sign in through plugin OAuth, check your login, sign out and renew tokens. These commands use the same Bun selection rules. Run `scripts/e2e-original-oauth.sh` to check the flow with a test plugin (#200).
- Run `magpie-rust service install` to start the gateway automatically at login. Use `service status` to check it and `service uninstall` to remove it (#203).
- **Mid-reply stream resume (`--stream-resume`, off by default)** — When a same-protocol Chat Completions, Anthropic Messages or Responses stream is cut after the client received part of the reply, the gateway asks the same provider once more with the partial answer sent back, then the next same-protocol routing-group member, and forwards only the new text.
- **Slow-member protection (`--slow-member-tps`, off by default)** — A group member whose output speed stays below the threshold for `--slow-member-secs` (default 300) moves to the back of the group for `--slow-member-cooldown-secs` (default 600). A small probe request must reach the threshold before it returns. Benched members appear under `slow_members` in `/api/status`.

### Changed

- The Windows CLI now runs with a 16 MiB stack to give deeply nested calls more room (#202).

- A same-protocol stream cut after the reply started now ends with an explicit `upstream_stream_cut` error event before the connection closes, instead of a bare disconnect.

### Fixed

- **Subscription-first failover** — A failover group's OAuth subscription member (Codex, Claude or Gemini) now hands the request to the next member on any failure before output that is not the client's own: 401/403, a refused OAuth refresh, a deactivated or disabled account (`deactivated_workspace`, `This organization has been disabled`, Google's Terms-of-Service suspension, `account_inactive`, at whatever 4xx), a used-up plan (`usage_limit_reached`, `usage_not_included`), 404 from the subscription endpoint, 5xx, connection failure, and a missed header deadline. Before, a Codex 402 or 404, a Claude 400 for a disabled organization, and every subscription 5xx or header timeout went straight to the client unless `--failover-on-5xx` was set. A client's own 400 still stays. The failed member now cools down by reason (30 min for sign-in and account failures, 15 min for a used-up plan, 1 min otherwise), visible in `/api/status` cooldowns, so the next requests skip it. API-key members keep the existing 5xx rule.
- **Model-scoped HTTP 429 cooldown** — A 429 with `Retry-After` whose body refuses only one model's quota pool (Antigravity's `individual quota reached` / `third-party quota reached`, `exhausted your capacity on this model`, or an error that names the requested model) now cools down only that provider and model. The account's other models keep serving instead of being skipped until the reset. Account-wide 429s still cool down the whole provider. `/api/status` cooldown entries carry `model` for model-scoped cooldowns.

## [0.14.7] - 2026-12-30

### Fixed

- API-key providers now stop with a clear missing-provider-credential error when their configured environment variable is unavailable. The gateway no longer silently forwards a client's credential to a same-protocol provider.
- Only explicit passthrough providers forward client authentication headers. Loopback API-key routes remove client authentication headers.

## [0.14.6] - 2026-12-30

Patch release with no source changes after v0.14.5.

## [0.14.5] - 2026-12-28

v0.14.4 was tagged but never published because its Linux release build failed. Its changes ship in v0.14.5.

### Fixed

- **Bun runtime re-check** — A managed Bun binary rewritten within one filesystem ctime tick is hashed again instead of passing a cached check.

## [0.14.4] - 2026-12-28 [YANKED]

### Added

- **Explicit upstream HTTP/HTTPS proxy support** — Opt in with `--upstream-proxy <url|env|off>` (on `serve` and `up`) or `MAGPIE_RUST_UPSTREAM_PROXY`. Direct connection remains the default so stale shell proxy variables never block the gateway; `env` honors `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY`, while explicit `http://` and `https://` URLs route non-loopback traffic directly through that proxy (SOCKS is omitted to avoid extra binary-size dependencies). Loopback targets (`127.0.0.1`, `localhost`, `::1`) always bypass the proxy, `up` persists the proxy setting across restarts, unreachable proxies return a `502 Bad Gateway` JSON error (`upstream_proxy_unreachable`) with credentials stripped, and `doctor` prints a hint when shell proxy variables are set while the gateway is in direct mode.

### Fixed

- **Client read timeout on every listener** — The gateway, `mcp hub` and plugin provider host now close a connection whose request head is not complete within 30 seconds, and answer `408 request_body_timeout` (or close) when a request body stops arriving for 30 seconds. A stalled body is never forwarded or counted as a success. The timer restarts on every body chunk, so slow uploads that keep sending still finish, and response streams such as SSE are never cut off by it. Override with `MAGPIE_RUST_CLIENT_READ_TIMEOUT_SECS` (1-3600).
- **`doctor` exit status on `✗`-level errors** — `magpie-rust doctor` now exits non-zero (after printing the full checklist or JSON report) whenever it detects `✗`-level failures such as corrupt `magpie.json`, unwritable config directories, port conflicts, missing upstream configuration, or unreachable upstreams.
- **Multi-gateway `connect --listen` and `disconnect` feedback** — When multiple foreground `serve` instances are running, `connect <client> --listen <addr>` now recognizes that `<addr>` is already running instead of suggesting `magpie-rust up --listen <addr>`, and `disconnect <client>` reports the client's actual wired address in its header instead of falling back to `127.0.0.1:8787`.

## [0.14.3] - 2026-12-27

- Clean up orphaned `live-gateways/<pid>-<port>.{json,lock}` entries (including old local control tokens) and stale managed lease files after `SIGKILL` across `up`, `down`, `status`, `doctor`, and `quota` discovery on Unix and Windows, while preserving live gateways and unrelated files.
- Automatically discover `~/.config/opencode/opencode.jsonc` without requiring `OPENCODE_CONFIG`, restore byte-for-byte on `disconnect`, and eliminate the APK `SHA256SUMS.txt` upload race in `scripts/release-apk.sh`.
- Harden OAuth singleflight token refresh, hybrid failover, and subscription refresh-health visibility.
- Updated the CLI, Desktop, installer, website, READMEs, and Android Companion (`versionCode` 51) to `0.14.3`.

## [0.14.2] - 2026-12-27

- Preserve OpenCode JSONC while configuring a model. Include the signed APK in the final release checksums alongside the CLI and desktop downloads.
- Check the client file, local server visibility and actual tool discovery separately. The JSON registration status stays compatible.
- Keep project registration records across temporary-directory cleanup. Check OpenCode and OpenWork layouts before writing.
- Restore an approved plugin route after moving the executable. Improve Bun discovery on macOS and client setup commands for paths with spaces.
- Exercise real plugin calls through all six generated client configurations in offline CI. See the [Calc walkthrough](docs/calc-quickstart.md) for practical examples.

## [0.14.1] - 2026-12-27

- Register a reviewed, enabled plugin using `mcp add NAME --plugin PLUGIN --client CLIENT`. See the [Calc walkthrough](docs/calc-quickstart.md).
- Diagnose missing Bun and missing, disabled or changed plugins in the CLI and Desktop. Add `--strict` to fail a script after printing all probe results.
- Preserve inline JSONC, comments and empty objects when disconnecting MCP clients. Stage the model registry before binding a client and roll back failed saves.
- Restore the illustrated README and interactive demo links in eight languages.

## [0.14.0] - 2026-12-27

### Added

- **MCP routing and review** — Route tools, prompts and resources over stdio or Streamable HTTP with per-client visibility, tool allowlists and call limits. Use `mcp doctor --probe` for explicit discovery and `mcp pin` to review and lock advertised tool definitions. Pins cannot guarantee backend behavior.
- **MCP Hub and on-demand tools** — Run an authenticated loopback Hub with isolated sessions and optional sharing for explicitly trusted stateless stdio backends. Use `--on-demand` to start with `find_tools`, refresh the tool list and authorize selected tools. Hub clients can receive list changes over SSE.
- **Client bindings and Desktop** — Preview, connect, inspect and disconnect the managed MCP entry for Claude Code, Codex, Gemini CLI, Cursor, OpenCode and OpenWork. Desktop Extensions shows offline inventory and trust changes, confirms toggles and probes enabled backends only on request.
- **Optional local plugin hosting** — Review local source or unpack a verified npm archive, approve its digest and enable it explicitly. A separately installed Bun runs compatible MCP tools, loopback Chat providers and selected gateway middleware with the user's privileges. Fresh workers are the default. Experimental reuse is limited to trusted stateless tools within a session.
- **Plugin version switches** — Preview and approve updates or one-step rollbacks using separate reviewed directories. Switching leaves the plugin disabled and invalidates old sessions and previews. Keep the previous source for rollback.

### Changed

- Updated the CLI, Desktop, installer and Android Companion to `0.14.0`. Android uses `versionCode` 48. The installer reminds users to preserve custom listen settings when restarting an older daemon.
- Back up MCP registration and approval files together before upgrading. v0.13.5 rejects `generation`, `pin` and `share_stateless` in `mcp.json`. See the [upgrade and rollback instructions](docs/releases/v0.14.0.md).

### Fixed

- Coordinated ledger writes and quota reads through `usage.lock`. Quota reports pending, unsynchronized, in-memory, corrupt and partially recovered data instead of treating incomplete totals as synced.
- Hardened managed gateway ownership checks and configuration path resolution. Shutdown reports final ledger flush failures and unknown outcomes when the running lease is missing or replaced.

## [0.13.5] - 2026-12-27

### Fixed

- **Header-timeout `504 Gateway Timeout` failover diagnostics**:
  - Attached `x-magpie-failover-skipped` (such as `header_timeout:requires_idempotency_or_failover_on_5xx` or `backup_skipped:<targets>`), `x-should-retry: false`, `x-magpie-provider`, `x-magpie-group`, `x-magpie-key-slot`, `x-magpie-skipped-targets`, and prior failover headers when an upstream header timeout returns `504 Gateway Timeout` without replaying to a backup candidate—covering same-protocol pools, cross-protocol bridges, and legacy `--upstream` + `--fallback` routes.
  - Emitted the structured `failover_blocked` stderr diagnostic event when header-timeout failover is withheld due to non-retryable POST semantics.
  - Added regression assertions in `tests/magpie_pool.rs` and `tests/matrix.rs`.

### Changed

- Updated the CLI, Desktop, installer, website, eight READMEs, and Android Companion to `0.13.5`. Android uses `versionCode` 47.

## [0.13.4] - 2026-12-27

### Fixed

- **Interactive `magpie-rust setup` EOF / `Ctrl-D` cancellation**:
  - Detected EOF (`read_line() == 0`) in `src/wizard.rs::prompt_line` so pressing `Ctrl-D` or running `magpie-rust setup` with closed stdin (`</dev/null`) aborts cleanly with a non-zero exit and `--yes` hint instead of silently accepting defaults, overwriting client configs, and spawning a background gateway.
  - Deferred `registry::save(&reg)` until after all interactive prompts and `--listen` validation complete so midway cancellation leaves disk state untouched.
  - Added regression tests covering immediate and midway EOF cancellation in `tests/v090.rs`.

### Changed

- Updated the CLI, Desktop, installer, website, eight READMEs, and Android Companion to `0.13.4`. Android uses `versionCode` 46.

## [0.13.3] - 2026-12-27

### Fixed

- **Dashboard provider serving/cooldown state & rate-limit label layout**:
  - Restricted the `Serving` / `Current` badge in both the built-in `/dashboard` (`src/dashboard_html.rs`) and Desktop UI (`app/ui/src/main.js`) strictly to `/api/status`'s `current_provider` when present (eliminating duplicate badges when multiple providers share the same host/origin after failover).
  - Displayed an amber cooldown indicator dot and live countdown badge (`429 cooldown <time>`) on providers currently in active 429 cooldown instead of a green healthy dot.
  - Widened the `#windows` rate-limit label column (`minmax(0, max-content)` up to `min(28rem, 42vw)` on desktop, preserving responsive 2-row layout on mobile and full `title` tooltips) so labels such as `anth-backup · requests` are no longer truncated prematurely on wide screens.
  - Added Vitest and Rust regression tests covering same-origin 429 failover serving attribution, cooldown indicator rendering, and rate-limit label layout.

### Changed

- Updated the CLI, Desktop, installer, website, eight READMEs, and Android Companion to `0.13.3`. Android uses `versionCode` 45.

## [0.13.2] - 2026-12-27

### Added

- **Token, OAuth & failover observability (#86)**:
  - Added redacted `import_source` (`codex`, `claude`, `gemini`, `magpie`), signed `expires_in_seconds`, and live per-provider `OAuthRefreshHealth` (`state`, `success_count`, `failure_count`, `last_refresh_unix_ms`, `last_refresh_ok`, sanitized `last_error_code`) merged into `/api/status` and `magpie-rust auth status`, with `oauth_refresh` trace flags and `x-magpie-oauth-refreshed: 1`.
  - Enriched usage breakdowns (`by_provider`, `by_model`, `by_client`, `by_account`, `by_group`, `by_agent`, `by_target`, `by_caller`) with additive `total_tokens`, `client_requests`, `upstream_attempts`, and `cache_hit_rate_pct`, plus per-window breakdowns under `usage_windows.{today,7d,30d,all}`.
  - Enriched active task snapshots with additive `requests_used_percent`, `input_bytes_used_percent`, `total_tokens`, `cache_read_tokens`, `cache_write_tokens`, `cost_usd`, `cache_saved_usd`, and `unpriced_requests`.
  - Recorded `current_provider`, `failover_from`, and `failover_reason` on traces and response headers (`x-magpie-failover-from`, `x-magpie-failover-reason`), ensuring OAuth refresh failures and timeouts mark failover accurately.
  - Extended CLI observability across `magpie-rust status`, `magpie-rust quota` (`TOTAL` column, OAuth Subscription Accounts, Active Task Budgets, `--json` additive fields), `magpie-rust auth status`, and `magpie-rust tail`.
- **Built-in Web Dashboard & Desktop Dashboard polish (#86)**:
  - Aligned light mode to pure white (`#FFFFFF` + `#F8FAFC`) and dark mode to cool obsidian (`#0B0B0E` + `#121217`), and added active `Serving` pill, manual `Refresh` button, `By Provider` breakdown, `Providers, OAuth & Failover` panel, `Task budgets` progress cards, remaining/limit rate-limit readouts, and `All / Errors / Failovers / Blocked` trace filter pills.
  - Added 8-language Desktop i18n parity and per-window breakdown switching (`Today` / `7d` / `All`).

### Fixed

- **Ledger flush, status snapshot, and rate-limit parsing hardening (#86)**:
  - Batched pending `usage.jsonl` backlog flushes into a single write+flush with `set_len` rollback on error, consolidated `/api/status` ledger reads into `UsageLedger::status_bundle`, and rejected IEEE-754 `-0.0` alongside malformed values in rate-limit and reset headers.

### Changed

- Updated the CLI, Desktop, installer, website, eight READMEs, and Android Companion to `0.13.2`. Android uses `versionCode` 44.

## [0.13.1] - 2026-12-26

### Fixed

- **Security & boundary hardening (D-01..D-10, #83)**:
  - **D-01 (`src/block_patterns.rs`)**: Aligned Gemini turn role scanning with `src/gemini.rs` (`turn["role"].as_str() != Some("model")`), blocking `role: null`, `"human"`, and non-string role bypasses.
  - **D-02 (`src/block_patterns.rs`, `src/gemini.rs`)**: Filtered `thought: true` parts in `gemini::extract_system_text` and scanned all `systemInstruction`/`system_instruction` parts in Guard so bridged and passthrough paths cannot leak blocked text via `thought: true`.
  - **D-03 (`src/decompress.rs`, `src/routes.rs`, `src/sse.rs`, `src/lib.rs`)**: Enforced `upstream_timeout_secs` idle read timeout on upstream response bodies and streaming responses (including `routes::classify_for_failover`), releasing `DECODERS`/`BUFFERS` permits on stalled streams while allowing slow-but-steady SSE streams to complete.
  - **D-04 (`src/decompress.rs`, `src/routes.rs`, `src/lib.rs`)**: Capped total decompressed output on compressed streams (4 MiB for non-2xx, 16 MiB for 2xx non-SSE, 64 MiB for 2xx SSE) with 100× expansion-ratio bomb protection past 1 MiB, blocking gzip bombs without inflating ledger tokens or cost (`0` output tokens / `$0.00`).
  - **D-05 (`src/block_patterns.rs`)**: Only closed regex character classes when `in_class` is `true` and reset `ascii_word_class` / `non_ascii_member` on close, fixing case-insensitivity loss and grouping corruption in patterns such as `[\w]secret]` and `(?:foo|[\w])a]`.
  - **D-06 (`src/block_patterns.rs`, `src/lib.rs`)**: Added single-pass duplicate JSON key detection (`parse_json_checking_duplicates`, including nested and Unicode-escaped keys) rejecting duplicate-key payloads with HTTP `400` (`guard_unscannable`) whenever Guard is enabled while preserving byte-for-byte passthrough for valid non-duplicate JSON.
  - **D-07 (`src/registry.rs`)**: Rejected symlink and non-regular `magpie.lock` targets in `lock_registry_dir` and `try_lock_shared_registry_dir` via `symlink_metadata`, Unix `O_NOFOLLOW`, and post-open `fstat` `(dev, ino)` verification before `chmod 0600` or `flock`.
  - **D-08 (`src/lib.rs`)**: Replaced `recent: HashMap` O(N) expiry scans and capacity rejection with `DuplicateTracker` (`HashMap` + `VecDeque`) providing O(1) amortized expiry and oldest-`first_seen` eviction at `CAPACITY = 4096` instead of rejecting valid high-concurrency unique traffic with HTTP `400` (`duplicate_tracker_capacity`).
  - **D-09 (`src/lib.rs`)**: Routed `502 plugin_redirect` through `record_upstream_body_failure` so `usage_ledger.record_completion_detailed`, `tasks.record_output`, and request trace recording all settle consistently.
  - **D-10 (`src/lib.rs`, `src/plugin.rs`)**: Scoped plugin cooldown and rate-limit observability keys per plugin route/origin (`plugin/<model>@<origin>`) so one plugin's HTTP 429 does not pollute global `"plugin"` state, and returned HTTP `403` (`caller_model_forbidden`) when a caller key's model allowlist denies a plugin route.

### Changed

- **Request & SSE hot-path optimizations (#83)**:
  - Added single-pass `&RawValue` validation + top-level byte-range indexing (`RawObjectIndex`) on Guard-OFF / Privacy-OFF routes, single-parse `parsed_json_body` reuse across Guard, Privacy, Sessions, Bridges, and multi-key candidate pools, chunk-level slice scanning in `src/sse.rs`, and lock-free `file_stamp` checks in `src/registry.rs` with zero new dependencies.
  - Same-machine release benchmark (PR #83, 3-trial median on macOS arm64 Apple M5): 4 MiB JSON Guard OFF (`conc=10`) **234.4 → 478.6 RPS (+104.2%)**, TTFB P50 **37.11 → 19.76 ms**, peak RSS **218.20 → 111.86 MiB (-48.7%)**; 4 MiB JSON Guard ON 20 (`conc=10`) **279.5 → 365.0 RPS (+30.6%)**, TTFB P50 **33.38 → 25.38 ms**, peak RSS **215.44 → 158.52 MiB (-26.4%)**; OpenAI SSE Guard OFF (`conc=50`) **5,940.0 → 6,362.5 RPS (+7.1%)**, TTFB P50 **3.39 → 3.13 ms**, peak RSS **13.36 → 13.12 MiB (-1.8%)**; OpenAI SSE Guard ON 20 (`conc=100`) **4,704.5 → 6,745.3 RPS (+43.4%)**, TTFB P50 **6.71 → 5.10 ms**, peak RSS **19.03 → 18.25 MiB (-4.1%)**; OpenAI JSON Guard ON 20 (`conc=100`, 2,000-request burst subject to 100 ms ledger `fsync` jitter) **8,787.2 → 7,213.5 RPS (-17.9%)**, TTFB P50 **10.80 → 12.26 ms**, peak RSS **19.72 → 18.73 MiB (-5.0%)**.
- **Documentation (#84)**: Clarified across all eight READMEs, localized website copy, deployment guide, first-run guide, and `SECURITY.md` that the macOS DMG is unsigned while the mounted `.app` and its binaries carry ad-hoc signatures (without Apple Developer ID signing or notarization), and documented verifying `SHA256SUMS.txt` before mounting.
- Updated the CLI, Desktop, installer, website, eight READMEs, and Android Companion to `0.13.1`. Android uses `versionCode` 43.

## [0.13.0] - 2026-12-26

### Added

- Edit one provider in the Desktop dashboard or with `magpie-rust provider update <name>` (#77). Save only the fields you change. Desktop detects a concurrent edit to the same row. Switching a single inline key to an environment variable removes the inline key.
- Opt in to the native `block-patterns` guard with `guard check` and `guard on` (#78). Restart after enabling or disabling it. A match returns HTTP 400 before forwarding. The bounded regex subset rejects lookaround, backreferences and inline flags.
- Discover and register individual models from a running original Magpie host (#79). Use `plugin/<provider>/<model>` for local Chat Completions and SSE over numeric HTTP loopback addresses. Original Magpie handles plugin loading and sign-in.

### Changed

- Clarified migration, client recovery and local tests in eight languages (#80). Updated the site with routing examples and platform-specific downloads (#81).
- Updated the CLI, Desktop, installer and Android Companion to 0.13.0. Android uses versionCode 42.

## [0.12.7] - 2026-12-26

### Fixed

- **Stale daemon version detection after upgrade** — `magpie-rust up` now records the daemon version alongside the lease (`.version`, while staying compatible with legacy leases and `/api/status` responses lacking a version field by treating them as unknown/older). When the running daemon version differs from the CLI version, `status`, `status --json` (`daemon_version`, `cli_version`, `version_mismatch`), `doctor` (`⚠` check + `magpie-rust down && magpie-rust up` fix), `up` (`Already running` warning), and `scripts/install.sh` (non-destructive post-install notice) all warn clearly without killing the running process.
- **Homebrew 7.x untrusted tap instructions** — Updated Homebrew installation commands across all 8 READMEs and the website to include `brew trust wnzai/tap` so non-interactive installs succeed without prompting.

### Changed

- Clarified the comparison table header (`size measured at v0.12.3`), added a `~/.local/bin` `PATH` tip under `curl | sh` across all 8 READMEs, and removed stale `v0.11.0` version prefixes from website section descriptions.
- Updated the CLI, Desktop, Android Companion (versionCode 41), installer, website, and documentation to 0.12.7.

## [0.12.6] - 2026-12-26

### Fixed

- **Custom `--listen` lifecycle & client port mismatch diagnostics** — `magpie-rust up --listen <addr>` now persists the active managed gateway address so `status`, `doctor`, `quota`, and `tail` report the running address and PID instead of falling back to `127.0.0.1:8787` and showing `Stopped`. When bound clients still point to a different port, `status` and `doctor` warn about the mismatch and show the re-bind command.
- **Startup error surfacing & boolean environment variables** — `magpie-rust up` now surfaces the actual child `serve` error (such as invalid CLI/environment values) instead of only the trailing `For more information, try '--help'.` line. All boolean `MAGPIE_RUST_*` environment variables (`MAGPIE_RUST_SHARED_IDEMPOTENCY`, `MAGPIE_RUST_FAILOVER_ON_5XX`, `MAGPIE_RUST_PERSIST_SESSIONS`, `MAGPIE_RUST_PRIVACY`, `MAGPIE_RUST_SHARE`, `MAGPIE_RUST_REQUIRE_KEY_LOCAL`) now accept `true`/`false`, `1`/`0`, and `yes`/`no` (case-insensitive), documented in the READMEs.
- **Local JSON validation on same-protocol passthrough** — `POST /v1/messages`, `POST /v1/chat/completions`, and `POST /v1/responses` now reject empty bodies, invalid JSON, and non-object JSON locally with HTTP `400` (`invalid_request_json`, `x-should-retry: false`) before contacting any upstream or recording upstream quota, without affecting valid large or streaming requests.

### Changed

- Updated the CLI, Desktop, Android Companion (versionCode 40), installer, website, and documentation to 0.12.6.

## [0.12.5] - 2026-12-26

### Fixed

- **Usage recovery (#69)** — Rebuilding usage state skips individual malformed JSONL lines, including invalid UTF-8. Quota and tail retain valid entries.
- **Gateway (#69)** — Decode stacked gzip, Brotli and deflate responses in reverse order, including mixed-case headers, x-gzip and raw deflate. Shared memory limits and chunked buffering protect against oversized responses.
- **Privacy (#69)** — Strip client cookies before forwarding to named providers, redact refresh tokens and show only provider origins in status. Serve favicon requests locally.
- **Usage displays (#69)** — Show cooldown countdowns, clear expired limits, distinguish client requests from upstream attempts and label unpriced models. Cost estimates are for reference.
- **Dashboard (#69)** — Switch between English and Chinese and between light and dark themes. Narrow screens show stacked bars and the desktop request table spans the full width.

### Changed

- Added a macOS x86_64 CLI archive and updated the CLI, Desktop, Android Companion (versionCode 39), installer and documentation to 0.12.5.

## [0.12.4] - 2026-12-26

### Fixed

- **Linked configuration (#70)** — Provider and profile changes, setup, Desktop settings, sessions and Companion gate updates preserve symbolic links. Atomic writes replace the final target in its own directory and preserve its permissions. Dangling links and read-only targets produce errors.
- **Client configuration (#70)** — Connecting and disconnecting Claude Code, Codex, OpenCode and Gemini preserves linked files. Disconnect restores the original bytes from backups.
- **Usage ledger (#72)** — Snapshot and reset writes preserve links. Reset clears linked usage data in place and checks targets before advancing the epoch.
- **Windows Desktop (#71)** — Fixed the Windows build of the shared configuration writer.

### Changed

- Updated the CLI, Desktop, Android Companion (versionCode 38), installer and documentation to 0.12.4.

## [0.12.3] - 2026-12-26

### Fixed

- **Gateway startup and diagnostics (#66)** — Use `magpie-rust up --listen 127.0.0.1:18799` to override both `MAGPIE_RUST_LISTEN` and the configured address. Port conflict hints include a runnable command. Doctor recommends setup for an empty registry, flags missing API key variables and suggests starting a stopped gateway for bound clients.
- **Client restoration and installation (#66)** — Disconnect reports skipped clients separately. The installer suggests `~/.zprofile` for zsh on macOS. Published CLI size figures reflect the arm64 build.
- **Codex subscription imports (#67)** — New imports recommend `gpt-5.6-luna` first. All eight READMEs explain OAuth import and token storage.
- **Codex profiles (#67)** — Custom providers use `magpie-rust.config.toml` with `codex --profile magpie-rust`. For a legacy managed profile, run `magpie-rust disconnect codex` and bind again.

### Changed

- Updated the CLI, Desktop, Android Companion (versionCode 37), installer and documentation to 0.12.3.

## [0.12.2] - 2026-12-26

### Fixed

- **Compressed upstream response decompression (`Content-Encoding: gzip`, `deflate`, `br`) (`Cargo.toml`, `src/lib.rs`, `tests/audit_regressions.rs`, #64)**: Enabled pure-Rust `gzip`, `deflate`, and `brotli` decompression in `reqwest` so when an upstream ignores `Accept-Encoding: identity` and returns compressed JSON or SSE responses, Magpie-Rust decompresses the payload first, validates JSON/SSE integrity, translates cross-protocol responses cleanly, records exact token usage and USD cost (`estimated: false`), strips `Content-Encoding`, and sets accurate `Content-Length` consistently across same-protocol and cross-protocol routes.
- **Truncated/corrupt compressed payloads & unsupported `Content-Encoding` guard (`src/lib.rs`, #64)**: Truncated or corrupted `gzip`/`deflate`/`br` streams and valid compressed payloads wrapping truncated JSON now return `502 Bad Gateway` with `0` successes and `0` tokens under existing failover rules; unsupported encodings (such as `zstd`) on non-streaming JSON or SSE responses explicitly return `502 Bad Gateway` (`unsupported_content_encoding` / `unsupported_sse_encoding`) instead of silently falling back to byte-estimated tokens.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 35 → 36, `versionName=0.12.2`), `scripts/install.sh`, website, and 8-language READMEs to `0.12.2`.

## [0.12.1] - 2026-12-25

### Fixed

- **Truncated non-streaming JSON body guard (`src/lib.rs`, `src/bridge.rs`, `src/gemini.rs`, #62)**: Buffered and validated non-streaming 2xx JSON responses across same-protocol (`/v1/messages`, `/v1/chat/completions`, `/v1/responses`) and all cross-protocol bridge routes using a unified validator. Truncated responses closed cleanly with `Connection: close` (no `Content-Length`) or mismatched `Content-Length` now return `502 Bad Gateway` (`invalid_upstream_json` / `upstream_body_error`), record an error with `0` tokens and `$0` cost instead of `success: 1` with estimated tokens, and follow existing failover replay rules (`--failover-on-5xx` / `--shared-idempotency` + `Idempotency-Key` / `GET`/`HEAD`) without replaying succeeded responses.
- **Failover group HTTP 429 `Retry-After` account cooldowns (`src/observability.rs`, `src/lib.rs`, `src/status.rs`, `src/ledger.rs`, `src/background.rs`, #62)**: Parsed RFC 9110 `Retry-After` headers (delay-seconds and IMF-fixdate / RFC 850 / asctime HTTP-dates, capped at `3600s`) on HTTP 429 responses to cool down and skip rate-limited accounts in failover and multi-key groups until automatic expiry recovery. When all accounts in a group are cooling down, the gateway returns `429 Too Many Requests` immediately with the shortest remaining `Retry-After`, and exposes active cooldowns in `/api/status`, `/api/quota`, `magpie-rust status`, and `magpie-rust quota`.
- **Prompt cache pricing verification & bridged cache token preservation (`src/pricing.rs`, `src/lib.rs`, `tests/audit_regressions.rs`, #62)**: Verified prompt cache read (`0.1×` Anthropic/DeepSeek/GPT-5) and cache creation (`1.25×` Anthropic) ledger math with unit and end-to-end regression tests, and preserved upstream cache read/write token counts across non-streaming cross-protocol bridge responses.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 34 → 35, `versionName=0.12.1`), `scripts/install.sh`, website, and 8-language READMEs to `0.12.1`.

## [0.12.0] - 2026-12-25

### Added

- **Real-time token, cache & cost observability (`magpie-rust quota`, `src/observability.rs`, `src/ledger.rs`, #59)**: Added `--today`, `--7d`, `--30d`, `--by-model`, `--by-client` (`Claude Code` / `Codex` / `OpenCode` / `Gemini` / `Generic`), `--by-account`, `--export csv|json`, and `--watch` (`--interval`, default `2s`) with cache read/write savings (`$ saved`), hourly/daily burn rate (`$/hr`, `tok/min`), and daily-limit ETA while preserving backward-compatible `--json`.
- **Live request trace tail & protected observability endpoints (`magpie-rust tail`, `src/lib.rs`, #59)**: Added a 200-entry sanitized in-memory request ring buffer (metadata only, zero request/response bodies or keys), `magpie-rust tail` (`-n`, `-f/--follow`, `--json`, `--errors-only`), protected `GET /api/quota`, `GET /api/recent`, `GET /api/events` (JSON & SSE), and built-in `GET /dashboard`.
- **Passive upstream rate-limit capture & unified 80%/90% alerts (`src/observability.rs`, `src/status.rs`, #59)**: Passively captures `anthropic-ratelimit-*` (including unified 5h/7d windows), `x-ratelimit-*`, `x-codex-primary-*` / `x-codex-secondary-*`, and `retry-after` headers with unified 80% warning / 90% critical alerts across CLI, API, Desktop dashboard, and Tauri system tray / macOS menu bar.
- **Desktop & Web Dashboard polish, theme toggle & UI audit guards (`app/ui/`, `site/`, #58, #59)**: Added OAuth subscription status/expiry/refresh telemetry, hybrid `SUB → API` failover chain visualization, channel-aware upgrade cards, `Today / 7d / All` observability meters, `Errors only` stream filter, one-click CSV export, light/dark theme toggle, WCAG AA contrast fixes across all 8 locales, and automated multi-viewport UI & zero-PII CI checks.

### Fixed

- **OAuth thundering-herd refresh, size cap, timeout & lazy backup refresh (`src/oauth.rs`, `src/lib.rs`, #57)**: Coalesced concurrent refreshes when `access_token` is absent, enforced a `256 KiB` cap on OAuth refresh responses (both `Content-Length` and streaming), bounded refresh timeout by `min(upstream_timeout_secs, 15s)`, and deferred backup OAuth refreshes lazily to dispatch time.
- **Truncated Codex SSE & phantom task-ledger token accounting (`src/oauth.rs`, `src/usage.rs`, #57)**: Required an explicit terminal Responses SSE event (`response.completed` / `incomplete` / `failed`) instead of fabricating `200 OK` on truncated Codex streams (now returns `502`), and stopped recording partial input tokens into `task::Ledger` on incomplete streams.
- **Multi-process registry locking & Windows concurrent read/write hardening (`src/registry.rs`, `src/oauth.rs`, `src/import.rs`, `src/pricing.rs`, `src/share.rs`, #57, #60)**: Serialized mutating CLI commands and OAuth refresh writebacks behind exclusive `0600` `magpie.lock`, added best-effort shared locking on registry reads (never creating lock files in read-only directories), and added bounded Windows transient `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION` retries on atomic `persist` and reads.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 33 → 34, `versionName=0.12.0`), `scripts/install.sh`, website, and 8-language READMEs to `0.12.0`.

## [0.11.0] - 2026-12-25

### Added

- **Pure-Rust official OAuth subscription accounts (`magpie-rust auth import|status|refresh`, `src/oauth.rs`, `src/import.rs`, `src/lib.rs`)**: Imports official CLI OAuth credentials from Codex (`~/.codex/auth.json`), Claude (`~/.claude/.credentials.json`), Gemini (`~/.gemini/oauth_creds.json`), and original Magpie (`~/.config/magpie/logins.json`) into `0600` `magpie.json` with `--dry-run`, `--overwrite`, and `--json`, strictly redacting tokens, account IDs, and emails from stdout/stderr/status/logs. Performs proactive near-expiry refresh and reactive single-flight `401` refresh behind a per-provider async mutex with atomic `0600` writeback.
- **Hybrid subscription-first + API Key fallback failover (`src/lib.rs`, `src/registry.rs`)**: Routing groups can place OAuth subscription providers ahead of API Key providers; `429`/quota exhaustion or refresh errors cleanly fail over to the API Key fallback with accurate `x-magpie-provider` attribution and split quota accounting, automatically returning to the subscription account once it recovers.
- **ChatGPT Codex OAuth backend forwarding (`src/oauth.rs`, `src/lib.rs`, `src/bridge.rs`)**: Shapes `/v1/responses` and cross-protocol Claude Code `/v1/messages` requests for ChatGPT's Codex backend (`Authorization: Bearer`, `ChatGPT-Account-Id`, `OpenAI-Beta`, `originator`), handling both streaming and non-streaming responses.
- **Install-channel-aware update checks (`src/update.rs`)**: Detects Homebrew, Cargo, install-script, Windows ZIP, and Desktop install channels to print matching upgrade commands without silent updates.

### Fixed

- **Treat truncated OpenAI `/v1/chat/completions` SSE streams as incomplete (`src/sse.rs`, `src/lib.rs`)**: Added `sse::Mode::ChatCompletions` so OpenAI chat SSE streams that close cleanly after partial chunks without a `finish_reason`, `data: [DONE]`, or error event fail with `incomplete_chat_stream` and record `errors += 1` with zero billed/estimated tokens instead of counting as `success` with estimated output tokens.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 32 → 33, `versionName=0.11.0`), `scripts/install.sh`, website, and 8-language READMEs to `0.11.0`.

## [0.10.1] - 2026-12-25

### Fixed

- **Reject unknown `<provider>/<model>` prefixes with friendly HTTP `400` (`src/lib.rs`, `src/registry.rs`)**: Unknown provider prefixes no longer silently fall through to a fixed agent route or legacy default upstream; returns structured `unknown_provider` guidance while preserving wildcard (`<provider>/*`), `passthrough`, and explicitly listed vendor-namespaced models.
- **Prevent double-counted quota tokens on SSE mid-stream disconnect + retry (`src/ledger.rs`)**: Failed/incomplete completions (`failed == true` or non-2xx) record zero input/output tokens in `UsageLedger::record_completion` (consistent with `cost_usd = 0.0`), preventing aborted `message_start` input tokens from being billed twice on retry.
- **Enforce 1 MiB response body cap in upstream `quotaGroups` probes (`src/upstream_quota.rs`)**: Rejects oversized `Content-Length` and chunked quota probe bodies immediately with a readable `response body too large (exceeds 1 MiB)` error instead of buffering unbounded payloads into memory.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 31 → 32, `versionName=0.10.1`), `scripts/install.sh`, website, and 8-language READMEs to `0.10.1`.

## [0.10.0] - 2026-12-25

### Added

- **One-click migration from original Magpie (`magpie-rust import-magpie`, `src/import.rs`)**: Supports `--from <path>` (defaults to `~/.config/magpie/providers.json`), `--dry-run`, `--overwrite`, and `--json`. Imports `anthropic`, `openai`, and `responses` (`openai-responses`) providers, strips trailing `/v1` from base URLs, deduplicates and merges `key` + `keys` into multi-key failover pools, preserves model lists and `quotaGroups`, writes `magpie.json` with `0600` permissions on Unix, and never echoes raw keys.
- **Single-provider multi-key failover & routing (`src/registry.rs`, `src/lib.rs`, `src/routes.rs`, `src/sse.rs`)**: Automatically rotates to the next configured key on `429`, `401`, `403`, and quota-exhausted responses on the same provider (even for POST requests without `Idempotency-Key`); parses and strips `<provider>/<model>` prefixes across `/v1/responses`, `/v1/messages`, and `/v1/chat/completions` (including passthrough mode); auto-matches bare model names against imported provider model lists; and tolerates trailing `data: [DONE]` after `response.completed` in Responses SSE streams.
- **Upstream `quotaGroups` probing (`src/upstream_quota.rs`, `src/ledger.rs`)**: Evaluates generic JSON path expressions (e.g. `$info.spend`, `$info.max_budget`, array indices) against configured provider quota endpoints with short timeouts, `Bearer` + Anthropic `x-api-key` fallback, secret redaction, and graceful degradation, surfaced automatically in `magpie-rust quota` and `quota --json` (skip with `--offline` / `--no-upstream`).
- **Validation matrix (`tests/matrix.rs`)**: Added high-concurrency mixed-protocol zero-ledger-deviation tests, fault-storm idempotency/truncation/timeout/hot-switch tests, and complex client config byte-exact restoration tests.

### Changed

- **Gateway hot-path performance optimizations (`src/sse.rs`, `src/bridge.rs`, `src/gemini.rs`, `src/registry.rs`, `src/ledger.rs`, `src/usage.rs`)**: Eliminated redundant SSE JSON re-parsing and heap allocations on single-`data:` events, switched `RegistryStore` resolution to reuse an already-acquired snapshot per request without extra lock/`stat()` syscalls, and coalesced burst `usage-state.json` rewrites while keeping `usage.jsonl` durable and crash-recoverable via `jsonl_bytes`.
- **Client wiring & proxy resilience (`src/clients.rs`)**: Claude Code wiring merges `127.0.0.1,localhost,::1` into `env.NO_PROXY` so shell `HTTP_PROXY`/`HTTPS_PROXY` cannot break local gateway traffic, suppresses external `apiKeyHelper` while wired to a gateway-managed target (restored byte-for-byte via `.magpie-rust.bak` on `disconnect`), and preserves existing `modelPicker.options` when binding non-Claude models; Codex CLI emits standard `[model_providers.magpie-rust]` tables coexisting cleanly with existing `[model_providers.*]` sections.
- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 30 → 31, `versionName=0.10.0`), `scripts/install.sh`, website, and 8-language READMEs to `0.10.0`.

## [0.9.13] - 2026-12-25

### Fixed

- **Keep gateway forwarding alive and ledger intact under disk-full (`ENOSPC`) / broken-pipe (`EPIPE`) conditions (`src/paths.rs`, `src/ledger.rs`, `src/lib.rs`, `src/routes.rs`, `src/usage.rs`, `src/status.rs`, `src/clients.rs`, `src/sessions.rs`)**: Replaced runtime `eprintln!` calls with a non-panicking stderr writer so full-disk `magpie-rust.log` writes never panic or poison mutexes; rolled back partial `usage.jsonl` appends on write error via `set_len` to prevent half-written lines; synchronized `magpie-rust quota` with the running gateway's `/api/status` (matched by `state_path`) so buffered events stay visible while full and flush immediately once space returns; and stripped `.tmp*` suffixes from `clients.rs` and `sessions.rs` atomic-write errors.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 29 → 30, `versionName=0.9.13`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.13`.

## [0.9.12] - 2026-12-25

### Fixed

- **Strip `.tmp*` tempfile path suffix from atomic-write errors (`src/paths.rs`, `src/registry.rs`, `src/ledger.rs`)**: Unwrap `tempfile`'s `PathError` to the underlying OS error so `magpie.json`, `usage-state.json`, and `usage-reset.epoch` write failures report only the target path and OS error (e.g. `cannot write .../magpie.json: Permission denied (os error 13)`).

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 28 → 29, `versionName=0.9.12`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.12`.

## [0.9.11] - 2026-12-25

### Fixed

- **Recover usage ledger and report readable errors after read-only directory failures (`src/ledger.rs`, `src/registry.rs`)**: When the config/usage directory becomes read-only (`chmod 555`), the gateway now emits structured `usage_ledger_write_failed` diagnostics to stderr instead of silently ignoring write errors, keeps forwarding requests without corrupting existing files, buffers pending `usage.jsonl` lines (bounded at 4,096) and lazily acquires `usage.lock` once write permissions return so `usage.jsonl`, `usage-state.json`, and live `quota --reset` stay consistent. `magpie.json` save failures now explicitly name `magpie.json` in the error message.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 27 → 28, `versionName=0.9.11`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.11`.

## [0.9.10] - 2026-12-25

### Fixed

- **Synchronize `magpie-rust quota --reset` with a running gateway (`src/ledger.rs`)**: `quota --reset` now acquires an exclusive `usage.lock`, bumps an atomic `usage-reset.epoch` file, and removes `usage.jsonl` / `usage-state.json`. The running gateway checks the epoch under the same lock before recording events or serving `/api/status` and quota queries, clearing its in-memory ledger and rolling window events so stale pre-reset counts are never resurrected and concurrent requests around a reset are never lost or double-counted.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 26 → 27, `versionName=0.9.10`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.10`.

## [0.9.9] - 2026-12-25

### Fixed

- **Detect premature EOF and mid-event truncation on Anthropic `/v1/messages` SSE streams (`src/sse.rs`, `src/lib.rs`)**: added `sse::Mode::Messages` so direct and bridged Anthropic SSE streams that close before `message_stop` or `error` (including clean HTTP/1.1 EOF after partial chunks) abort the downstream stream with `incomplete_messages_stream` and record the request as failed in `quota` without replaying to another upstream.
- **Return readable `504 header_timeout` errors and allow configuring upstream header timeout (`src/lib.rs`, `src/bridge.rs`)**: upstream header timeouts now return `error.type = "api_error"` and `error.code = "header_timeout"` with an actionable message stating the timeout duration and explaining that POST requests are not replayed; added `--upstream-timeout-secs` / `MAGPIE_RUST_UPSTREAM_TIMEOUT_SECS` (default `120`).

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 25 → 26, `versionName=0.9.9`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.9`.

## [0.9.8] - 2026-12-25

### Fixed

- **Preserve dotfiles symlinks across `connect`, agent binding, `use <profile>`, and `disconnect` (`src/clients.rs`)**: when a client config (e.g. `~/.codex/config.toml` or `~/.claude/settings.json`) is a symlink pointing to a regular file (such as `~/dotfiles/...`), Magpie-Rust now resolves the target file and updates/restores it atomically while keeping the symlink itself intact (preserving both relative/absolute link targets and target file permissions). Dangling symlinks and symlinks pointing to directories/non-files fail cleanly with a readable error without modifying or deleting the symlink.
- **Serialize concurrent client config wiring with per-client advisory locks (`src/clients.rs`)**: concurrent `connect`, `disconnect`, and agent-wiring commands on the same client config now coordinate via an exclusive lock under the Magpie-Rust config directory (`locks/<hash>.lock`), preventing `File exists (os error 17)` races and protecting `.magpie-rust.bak` backups.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 24 → 25, `versionName=0.9.8`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.8`.

## [0.9.7] - 2026-12-25

### Fixed

- **Preserve client config file permissions across `connect`, `use <profile>`, and `disconnect` (`src/clients.rs`)**: atomic writes for existing Codex, Claude Code, OpenCode, and Gemini CLI (including `.env`) config files now preserve the original Unix permission bits (e.g. `0644`, `0640`) and record `"mode"` in `.magpie-rust.json` so `disconnect` restores both exact bytes and original permissions. Backup (`.magpie-rust.bak`) and marker (`.magpie-rust.json`) files remain restricted to owner-only (`<= original mode`, `0600`), newly created files default to `0600`, and Windows remains cleanly supported.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 23 → 24, `versionName=0.9.7`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.7`.

## [0.9.6] - 2026-12-25

### Fixed

- **Read-only client config protection (`src/clients.rs`)**: `connect`, `disconnect`, and direct agent wiring (`wire_target` / `wire_passthrough`) now verify write permissions on existing client config files before creating `.magpie-rust.bak` or `.magpie-rust.json`. Read-only files (e.g. `chmod 444`) return a clear permission error without overwriting the file or leaving stray backups/temp files behind.
- **Stale gateway lease recovery after `SIGKILL` (`src/background.rs`)**: `magpie-rust up` now checks whether the OS-managed `.running` file lock is actually held before failing on a leftover `magpie-rust.pid`, cleaning up stale leases from `kill -9`/crashed gateways automatically so `up` recovers cleanly.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 22 → 23, `versionName=0.9.6`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.6`.

## [0.9.5] - 2026-12-24

### Fixed

- **Codex & Gemini `.env` CRLF preservation during wiring**: `src/clients.rs` now preserves `\r\n` line endings when wiring CRLF Codex `config.toml` and Gemini `.env` files while keeping byte-exact restoration on `disconnect`.
- **Passthrough group binding & profile switching (`src/registry.rs`)**: `bind_agent` and `magpie-rust use <profile>` now detect passthrough providers and passthrough-containing groups via `Registry::target_uses_passthrough`, merging the redundant `claude group/sub-fallback --no-wire && magpie-rust connect claude` two-step setup into `magpie-rust claude group/sub-fallback` and preventing profile switches from leaking `ANTHROPIC_MODEL` / placeholder tokens into passthrough wiring.
- **`magpie-rust up` startup error diagnostics (`src/background.rs`)**: startup failures (such as a port conflict) now surface the concrete error line from the gateway log directly on stderr alongside the log path.
- **Desktop Doctor false port conflict & `registry_error` visibility (`app/ui/src/main.js`)**: Desktop Diagnostics now honors `gateway_running: true` (showing the running gateway instead of `Port in use`) and displays `registry_error` when `magpie.json` is corrupt.
- **Desktop Gemini CLI wiring parity (`app/src-tauri/src/gateway.rs`, `app/ui/src/main.js`, `app/ui/src/snippets.js`)**: enabled `gemini` connect/disconnect in the Desktop sidecar bridge, UI controls, and manual setup snippets to match CLI and Dashboard status.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 21 → 22, `versionName=0.9.5`), `scripts/install.sh`, website, and 8-language READMEs to `0.9.5`.

## [0.9.4] - 2026-12-24

### Fixed

- **Android Companion status bar icon contrast & dynamic edge-to-edge insets (#35)**: enforced dark status bar icons on `#F4F6F3` across both system light and dark modes (raising dark-mode Android 15 status bar contrast from `1.01:1` to `5.62:1`) and applied dynamic `WindowInsets` (`statusBars`, `navigationBars`, `displayCutout`) so first-launch and paired content never collides with system bars.
- **Android Companion dark-mode bottom navigation bar contrast (#36)**: added a native bottom-inset `#1C2021` scrim sized to `WindowInsets.Type.navigationBars().bottom` in System Dark Mode with `setNavigationBarContrastEnforced(false)` so native light 3-button (`9.67:1`) and gesture (`14.14:1`) indicators stay cleanly readable while keeping light-mode native dark icons (`8.65:1` / `5.62:1`) and the top status bar fix intact.
- **`tests/management.rs` ephemeral port reuse race (#37)**: kept test listeners bound simultaneously while allocating distinct loopback ports and serialized reservation-to-bind sequences within `tests/management.rs`.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 20 → 21, `versionName=0.9.4`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.9.4`.

## [0.9.3] - 2026-12-24

### Added

- **Non-intrusive stable-release update checks (CLI, Desktop, Android)**:
  - **CLI (`magpie-rust update`)**: manual check (`--json`, `--auto on|off`, `--skip <ver>`, `--clear-skip`), install-method detection (Homebrew / `install.sh` / Windows ZIP / Cargo), non-silent upgrade commands, and pipeline-safe interactive `stderr`-only reminders (skipped on non-TTY, `--json`, `serve`, `CI`, and `MAGPIE_RUST_NO_UPDATE_CHECK=1`) backed by a detached 24 h cache refresh.
  - **Desktop GUI**: dismissible/skippable update banner, Settings → Updates card with manual check, copyable upgrade command, and auto-check opt-out toggle, plus tray menu entry and official release URL validation.
  - **Android Companion**: `UpdatePolicy` + non-intrusive update banner (Download / Skip / Dismiss), manual check button, and auto-check toggle (3 s timeout, 24 h cooldown, HTTP 403/429 backoff, zero user/device/pairing data sent).
  - **Privacy & safety invariants**: strict stable SemVer filtering (drafts & prereleases ignored), static `User-Agent` with zero telemetry, strict 3 s timeout, offline non-blocking, and zero silent installation.

### Fixed

- **Desktop ↔ CLI setup interoperability**: Desktop `config::load` now falls back to enabled providers in `magpie.json` (written by `magpie-rust setup` / `provider add`) instead of forcing the unconfigured wizard; `save_settings` and `configure` create `magpie-rust.env` cleanly without disturbing `magpie.json`.
- **Desktop detection of CLI-managed `magpie-rust up` gateway**: Desktop now recognizes an already-running loopback gateway on the configured address, renders live `/api/status` immediately, and stops CLI-managed gateways via `magpie-rust down`.
- **Desktop installer metadata & i18n**: set `bundle.publisher` (`wnzai`) and `bundle.homepage` in `tauri.conf.json` (fixing `Author`/`Maintainer: github` in Windows `.msi` and Linux `.deb`); fixed Simplified Chinese `upstreamUrl` label in `app/ui/src/i18n.js`.
- **Mobile LAN PWA cache refresh**: bumped Service Worker cache (`magpie-rust-shell-5`) with `skipWaiting()` so host upgrades refresh cached assets immediately.
- **Install & Gatekeeper documentation**: removed unnecessary `xattr -dr com.apple.quarantine` from `scripts/install.sh --desktop`; updated macOS 15+ Gatekeeper guidance (**System Settings → Privacy & Security → Open Anyway**), Windows SmartScreen notes, Android APK size, and first-time upgrade instructions for `v0.9.2` and earlier users.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 19 → 20, `versionName=0.9.3`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.9.3`.

## [0.9.2] - 2026-12-24

### Fixed

- **`magpie-rust doctor` false port conflict on managed gateway**: when the listening port is occupied by the gateway managed by the current home (verified via PID file + `/api/status` PID match, or `/healthz` + active `.running` lease lock when local status requires a key), `doctor` now reports `✓ Gateway running on <listen> (PID <n>)` and no longer suggests `magpie-rust down`. External processes and gateways belonging to another `HOME` continue to report `✗ Port <listen> is already in use`.
- **`magpie-rust doctor` upstream coverage**: `Upstreams` now probes and lists all enabled providers from `magpie.json` (plus any distinct env/route upstreams) instead of only the highest-priority provider.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 18 → 19, `versionName=0.9.2`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.9.2`.

## [0.9.1] - 2026-12-24

### Added

- **LAN sharing & per-caller API keys/quotas (`magpie-rust share`, `magpie-rust key`)**:
  - `magpie-rust share on [--listen 0.0.0.0:8787] [--require-key-local]`, `share off`, `share status` (off by default; prints detected LAN address on enable).
  - `magpie-rust key add <name> [--daily-tokens N] [--monthly-usd X] [--models a,b]`, `key list`, `key remove`. Raw caller keys (`mgp_...`) are printed once on creation and stored strictly as SHA-256 hashes; verified with constant-time comparison and never written to logs.
  - Non-loopback requests require a valid caller key (`401` if missing/invalid; loopback `127.0.0.1` is exempt unless `--require-key-local` is set). Exceeding daily token or monthly USD caps returns `429` with `limit_name`, `reset_at`, `reset_in_seconds`, and `Retry-After`. `quota` and `quota --json` add a **By Caller** summary.
  - When LAN sharing is enabled, `GET /api/status` also requires a valid caller key for non-loopback requests (and locally if `--require-key-local` is set) and never exposes keys or hashes. The phone kill-switch keeps its separate LAN HTTPS pairing auth (`companion.py` on `:9443`).
- **`pace` routing strategy (`routing=pace`)**: orders enabled group targets by `remaining_quota / seconds_until_reset` (highest first) using each provider's `--quota-limit <tokens>` and `--quota-reset daily|weekly|monthly` together with windowed usage from `UsageLedger`, burning accounts with more headroom or nearer reset first (distinct from `usage`, which ranks by lowest cumulative tokens).
- **Published metrics CI guard (`docs/benchmarks.json` + `scripts/check-metrics.py`)**: validates Cargo version, arithmetic consistency, and every `MiB` and `×`/`倍`/`배` benchmark figure across all 8 READMEs, `site/index.html`, `site/languages.js`, and SVG banners in CI.

### Changed

- **Unified all published benchmark figures across 8 languages, banners, social preview, and website**: aligned on actual v0.9.1 macOS arm64 binary (`5.5 MiB`, `20×` smaller vs `yetone/magpie` `v0.1.7254` `111.1 MiB`), idle RSS (`4.6 MiB`), post-load RSS (`5.6 MiB`), and Desktop DMG (`6.1 MiB`, `7.4×` smaller vs `44.5 MiB`).
- **Website & comparison table updates**: added **LAN sharing + per-caller quotas** and **`pace` routing** rows across all 8 READMEs and website, plus a localized **Privacy & Sharing** section in `site/index.html` and `site/languages.js`.
- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 17 → 18, `versionName=0.9.1`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.9.1`.

## [0.9.0] - 2026-12-24

### Added

- **Interactive onboarding wizard (`magpie-rust setup`)**: guides provider selection (built-in presets + custom), API key input or detected environment variable selection, installed coding-agent auto-detection (`claude`, `codex`, `opencode`, `gemini`), direct model or failover/usage routing group creation, automatic `up` + short live smoke test, and 3 actionable next steps. Supports `--yes` + flags for scripts and CI.
- **In-memory privacy redaction (`magpie-rust privacy on|off|status`, off by default)**: replaces API keys, PEM private keys, JWT/Bearer tokens, emails, Luhn-validated payment cards, and checksum-validated ID numbers with stable session-scoped placeholders (`{{API_KEY_xxxx}}`, `{{EMAIL_xxxx}}`, etc.) so prompt caches stay warm, then restores original values across JSON, split-chunk SSE streams, streamed tool-call arguments, and cross-protocol bridges. Original values live strictly in memory (never written to disk or logs). Session redaction/restoration counts appear in `status`, `quota`, and `/api/status`.
- **Built-in model pricing table & cost tracking (`magpie-rust price list|set|remove`, `quota`)**: ships public list prices (Anthropic, OpenAI, DeepSeek, Google Gemini, Moonshot Kimi, Zhipu GLM, Ollama) with per-`<provider>/<model>` overrides (`magpie-rust price set <provider/model> --input $/M --output $/M`). Adds a `COST` column to `quota` across Totals, By Provider, By Group, and By Agent, plus `cost_usd` in `quota --json`.
- **Least-used routing strategy (`routing=usage`)**: new `usage` group strategy routes each request to the enabled target with the lowest accumulated token usage (falling over automatically on `429` / `503` / connect errors).

### Changed

- **Streamlined CLI & actionable errors**: `--help` now shows only the primary workflow grouped into **Start**, **Routing**, and **Observe**; legacy overlapping commands (`init`, `configure`, `connect`, `profile`, `serve`) remain available as hidden aliases with stderr tips pointing to the new commands. All error paths include the next command to run (e.g., port-in-use suggests `magpie-rust down` or `--listen`).
- **README & website polish**: shortened the 2 AM intro across all 8 languages to 2 concise sentences (details moved into the body), replaced the duplicate H1 inside `assets/banner-*.svg` with selling-point metrics, ensured crisp full-vector `mark.svg` rendering in the site nav, removed unused `assets/hero-*` and `scripts/brand/hero.py`, and updated all 8-language comparison tables with Privacy Redaction, Cost Tracking, and `usage` Routing.
- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode` 16 → 17, `versionName=0.9.0`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.9.0`.

## [0.8.1] - 2026-12-24

### Changed

- **New Magpie-Rust mark** (`assets/brand/`): a flat, left-facing magpie whose tail ends in three routing strands, middle strand rust orange `#F74C00`. Applied to the 8-language README tops (language bar → 88 px mark → title → tagline), website navigation, hero badge, favicon, Apple touch icon, web manifest and social preview, README banners and showcase, Desktop hero, Tauri icons, and the Companion PWA icons.
- **macOS menu-bar icon** is now a monochrome template image.
- **Android Companion** gets an adaptive launcher icon (foreground + background). Package ID `io.kestrel.companion` and the release key are unchanged; `versionCode` 15 → 16.
- Bumped Cargo, Desktop, Companion (`versionName=0.8.1`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.8.1`.

### Fixed

- **Missing Android APK in releases**: v0.8.0 had no APK because the release workflow never produced one. Added `scripts/release-apk.sh` (offline build, sign, pinned-certificate check, upload, round-trip verify) and an `android-apk` job in `release.yml` that fails the release when the APK or its `.sha256` is missing. Attached the v0.8.0 APK to its release.

### Removed

- Previous bronze kestrel and orange-tile bird artwork (`assets/logo*`, `assets/icon.png`, `mobile/web/logo-mark-*.png`) and `scripts/brand/export.sh`.

## [0.8.0] - 2026-12-24

### Changed

- **Complete Magpie-Rust rename**: unified crate/package (`magpie-rust` / `magpie_rust`), CLI binary (`magpie-rust`), environment variables (`MAGPIE_RUST_*`), request/response headers (`X-Magpie-*`), config/backup/gate paths (`~/.config/magpie-rust/`, `.magpie-rust.bak`, `.magpie-rust.json`, `magpie-rust.gate`), status route (`/api/status`), Docker/Compose, `install.sh`, release archives, Tauri desktop app (`io.github.wnzai.magpie-rust`, `binaries/magpie-rust`), Companion (`Magpie-Rust Companion`, `__Host-magpie`, `magpie-rust-debug.apk`; Android package ID preserved for signing continuity), docs, website, and 8-language READMEs.
- **Removed legacy `kestrel` binary alias** and `install.sh` alias installation.
- **Automatic one-time migration (`src/legacy.rs`)**: first run automatically migrates legacy `~/.config/kestrel/`, `*.kestrel.bak`, `*.kestrel.json`, and `KESTREL_*` environment variables (emitting a one-line stderr notice) so upgrading users can still restore configs byte-for-byte with `magpie-rust disconnect`. Added a CI `git grep -i kestrel` gate enforcing zero legacy references outside `src/legacy.rs`, `tests/legacy.rs`, and historical changelog/release entries (plus preserved Android package/signing IDs).
- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode=15`, `versionName=0.8.0`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.8.0`.

### Added

- **`GET /v1/models` gateway model discovery**: returns configured `provider/model` entries and `group/<name>` pools in both Anthropic and OpenAI formats.
- **Claude Code gateway discovery & context window configuration**: `magpie-rust claude <target>` sets `CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY=1`, `CLAUDE_CODE_MAX_CONTEXT_TOKENS`, and `modelPicker.options` (`behavesAs`) for custom/group routes, eliminating unrecognized-model context window warnings; `disconnect` restores everything byte-for-byte.
- **Gemini GenerateContent ingress bridge (`src/gemini.rs`)**: translates `/v1beta/models/<model>:generateContent` and `:streamGenerateContent?alt=sse` (JSON & SSE, tools, system instructions) to Anthropic Messages and OpenAI Chat Completions, paired with valid `~/.gemini/settings.json` + lossless `~/.gemini/.env` wiring.

### Fixed

- **Codex CLI 0.180.0 compatibility**: `magpie-rust codex <target>` configures a `[model_providers.magpie-rust]` HTTP Responses provider (`requires_openai_auth = false`) avoiding WebSocket fallback loops, and the Responses → Anthropic bridge flattens Codex `type: "namespace"` tools.
- **OpenCode 1.19.6 compatibility**: Chat Completions → Anthropic bridge accepts `cache_control` fields on `system`, `user`, `assistant`, and `tool` messages, and `magpie-rust opencode <target>` writes a local placeholder `apiKey` in `provider.magpie-rust.options`.

## [0.7.4] - 2026-12-23

### Fixed

- **Explicit parse errors for corrupted `magpie.json`**: `serve`, `up`, `status`, `quota`, `use`, `profile`, `provider`, `group`, `save`, and agent shortcut commands (`claude`/`codex`/`opencode`/`gemini`) now all fail non-zero with the consistent `invalid <path>: <serde error> at line N column M` message plus recovery guidance (fix the file or restore `magpie.json` from a backup), instead of treating a broken registry as empty configuration or pointing users to `init` / logs. Corrupted `magpie.json` files are never overwritten or modified.
- **`magpie-rust doctor` resilience on corrupted `magpie.json`**: `doctor` continues running all checks without aborting, prints a dedicated `✗` line reporting the unparseable `magpie.json` path and line/column (and exposes `registry_error` under `--json`), stops falsely claiming `No upstream or provider configured`, and preserves existing behavior when `magpie.json` does not exist.

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode=14`, `versionName=0.7.4`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.7.4`.

## [0.7.3] - 2026-12-23

### Fixed

- **Default config path (`~/.config/magpie-rust/`) with legacy compatibility**: fresh installations now default to `~/.config/magpie-rust/magpie-rust.env`, while existing `~/.config/kestrel/` directories continue to be read automatically (`~/.config/kestrel/kestrel.env`). Updated `magpie-rust --help` to document the new default and legacy fallback, with unit and integration tests for both fresh `HOME` and existing legacy directories.
- **Website Star button count & fallback**: navbar, hero, and footer Star buttons fetch `stargazers_count` from `api.github.com/repos/wnzai/magpie-rust` with a 10-minute `localStorage` cache and fall back cleanly to the `"Star"` label instead of a `★` placeholder when offline or rate-limited.
- **Website hero subtitle & 8-language README sync**: replaced the outdated `(no OAuth subscription login)` subtitle across all 8 languages with consistent same-agent subscription passthrough wording (no cross-agent OAuth sharing).

### Changed

- Bumped Cargo, Desktop (`app`), Android Companion (`versionCode=13`, `versionName=0.7.3`), `scripts/install.sh`, website, 8-language READMEs, and Homebrew tap formula to `0.7.3`.

## [0.7.2] - 2026-12-23

### Fixed

- **macOS `.dmg` code signature**: `desktop.yml` now re-signs the sidecar and `Magpie-Rust Desktop.app` bundle ad-hoc (`codesign --force --deep --sign -`), rebuilds a clean UDZO `.dmg` with an `/Applications` symlink, and gates CI/Release on mounting the final `.dmg` and passing `codesign --verify --deep --strict` (previously linker-signed Mach-O failed with `code has no resources but signature indicates they must be present`).
- **User-visible legacy `kestrel` naming**: `doctor` fixes, `scripts/install.sh` next steps, CLI help, and error messages now consistently use `magpie-rust` instead of `kestrel`.
- **`--home` / `MAGPIE_RUST_HOME` environment preservation**: isolating config under `--home` / `MAGPIE_RUST_HOME` no longer wipes explicit environment overrides such as `MAGPIE_RUST_FAILOVER_ON_5XX`.

### Added

- **Human-readable CLI checklists with `--json`**: `magpie-rust doctor`, `magpie-rust disconnect`, `magpie-rust connect`, and `magpie-rust status` now output readable `✓` / `✗` checklists and next-step commands by default while preserving machine JSON via `--json`.
- **Canonical `MAGPIE_RUST_*` env vars, `X-Magpie-Task-Id`, and `.magpie-rust.bak` backups**: added `MAGPIE_RUST_HOME`, `MAGPIE_RUST_FAILOVER_ON_5XX` (and full `MAGPIE_RUST_*` aliases), `X-Magpie-Task-Id`, and `.magpie-rust.bak` / `.magpie-rust.json` markers while keeping legacy `KESTREL_*`, `X-Kestrel-Task-Id`, and `.kestrel.bak` / `.kestrel.json` fully backward-compatible (with regression tests).
- **Same-agent subscription passthrough (`--auth passthrough` / `magpie-rust claude passthrough`)**: forwards a client's own `Authorization` / `x-api-key` verbatim to its same-protocol official endpoint without storing or logging credentials, adds anti-loop budgets, duplicate blocking, phone kill-switch, and optional `429` failover to an API-key backup group (cross-protocol passthrough is blocked to respect ToS and isolate credentials).
- **Zero-quarantine macOS Desktop installer (`install.sh --desktop`)**: downloads and SHA-256 verifies the macOS `.dmg` via `curl` (no browser quarantine flag) and installs `Magpie-Rust Desktop.app` ready to double-click.
- **Built-in `openrouter` preset** and verified free-to-start Quick Start examples (`ollama`, `gemini`, `openrouter`).
- **Homebrew Tap (`wnzai/homebrew-tap`)**: install via `brew install wnzai/tap/magpie-rust` on macOS arm64 and Linux x86_64, with automatic tap update in `release.yml` (when `HOMEBREW_TAP_TOKEN` is configured) and manual update instructions in `docs/deployment.md`.
- **Community health files**: added `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/` (bug report & feature request forms), and `.github/PULL_REQUEST_TEMPLATE.md`.
- Offline release-signed Android Companion APK (`magpie-rust-android-v0.7.2-vc12-release.apk` + `.sha256`, `versionCode=12`, `versionName=0.7.2`).

### Changed

- Updated all 8-language READMEs and the GitHub Pages site with honest API-key / coding-plan / local-model positioning, explicit subscription sign-in & "Who it's for" rows in the comparison table, macOS first-open instructions (`right-click -> Open` / `xattr -dr com.apple.quarantine`), and clear non-affiliation notice with `yetone/magpie`.

## [0.7.1] - 2026-12-23

### Added

- **Multimodal image & PDF document bridging** (#16): translates Anthropic `image` (base64 & URL) ↔ OpenAI Chat `image_url` and Responses `input_image`, and Anthropic `document` (base64/URL PDF) ↔ OpenAI Chat `file` and Responses `input_file` (including Claude Code `tool_result` media attachments).
- **Strict function tools & structured outputs across protocols** (#16): degrades OpenAI `strict: true` function schemas and `text.format` / `response_format` (`json_schema` and `json_object`) into Anthropic `input_schema` + explicit system constraints compatible with both `thinking` and user `tools`.
- **Bidirectional web search mapping** (#16): maps OpenAI `web_search` / `web_search_preview` / `web_search_options` ↔ Anthropic `web_search_20250305` (including Anthropic `server_tool_use` / `web_search_tool_result` ↔ Responses `web_search_call` in JSON and SSE); non-equivalent server tools (`file_search`, `code_interpreter`, etc.) remain visibly skipped.
- **Bidirectional thinking ↔ reasoning (JSON & SSE)** (#16): maps Anthropic `thinking` / `redacted_thinking` blocks → OpenAI Responses `reasoning` summary items (`summary_text` + optional `encrypted_content`) and OpenAI Chat `reasoning_content` in both JSON and SSE, and adds `MessagesToResponses` plus reverse Chat `reasoning_content` / Responses `reasoning` → Anthropic `thinking` blocks.
- **Local Responses session store** (#16): bounded, TTL-expiring local gateway session store (`src/sessions.rs`, in-memory by default + optional atomic disk persistence via `--persist-sessions` / `--session-store-path`, `--session-ttl-secs`, `--session-max-entries`) that records `/v1/responses` turns and expands `previous_response_id`, `store=true`, and `conversation` chains into full Anthropic `messages` during cross-protocol bridging and failover.
- **Real upstream quota usage & `estimated` markers** (#16): auto-injects `stream_options.include_usage=true` on pooled Chat SSE, extracts usage from `message_start`/`message_delta`, `response.completed`, and Chat usage chunks (including Anthropic cache input tokens), avoids estimating tokens on failed non-2xx requests, and explicitly flags `bytes/4` fallbacks with `estimated: true` in `usage.jsonl` / `quota --json` and `EST` / `~` in `magpie-rust quota`.
- Offline release-signed Android Companion APK (`magpie-rust-android-v0.7.1-vc11-release.apk` + `.sha256`, `versionCode=11`, `versionName=0.7.1`, updated in-app title to `Magpie-Rust Companion`).

### Kept fail-closed (visible skip)

- Audio blocks (`audio` / `input_audio`), non-equivalent server tools (`file_search`, `code_interpreter`, `computer_use_preview`, `image_generation`, `mcp`, Anthropic `computer_*`/`bash_*`), `background: true`, `item_reference`, unknown/expired `previous_response_id`, OpenAI server-side `file_id` references without inline data/URL, and `/bridge/v1/responses/*` sub-resources remain fail-closed with `candidate_skipped` logs and `x-magpie-skipped-targets` / `x-magpie-failover-skipped` headers.

## [0.7.0] - 2026-12-23

### Added

- Pure-Rust `magpie-rust` CLI binary (with `kestrel` preserved as a backward-compatible alias): named multi-provider pools (`provider add/list/show/remove`), failover and weighted round-robin routing groups (`group add/list/remove`), direct agent binding shortcuts (`claude|codex|opencode|gemini <provider/model | group/name>`), scene profiles (`save` / `use` / `profile`), and a persisted usage/429/503/failover ledger (`quota`).
- Explicit `--failover-on-5xx` (`KESTREL_FAILOVER_ON_5XX`) opt-in flag for unkeyed group 5xx failover, plus visible `x-magpie-skipped-targets` and `x-magpie-failover-skipped` diagnostic headers and `candidate_skipped` / `failover_blocked` stderr events.
- Offline release-signed Android Companion APK (`magpie-rust-android-v0.7.0-vc10-release.apk` + `.sha256`, `versionCode=10`, `versionName=0.7.0`).

### Fixed

- **Real Claude Code `?beta=true` group routing bypass** (#13): provider/group dispatch now matches on URL path only and forwards query strings verbatim on same-protocol routes (previously `/v1/messages?beta=true` bypassed pools and hit default upstream with `model: "group/..."`).
- **Real Claude Code & Codex CLI 0.179.0 cross-protocol bridging and silent backup drops** (#13): Messages → Chat now accepts array `system`, `cache_control`, `metadata`, `context_management`, `output_config`, `top_k`, `tool_result` arrays/mixed blocks, empty `tools`, and maps `thinking` / `output_config.effort` → `reasoning_effort`; Responses → Messages now maps `reasoning.effort` → Anthropic `thinking`, degrades `include: ["reasoning.encrypted_content"]`, `text.verbosity`, `prompt_cache_key`, `client_metadata`, and prior `reasoning` items, and skips Anthropic `thinking` blocks in JSON/SSE with contiguous `output_index`. Skipped backups are now logged (`candidate_skipped`) and surfaced in `x-magpie-skipped-targets` / `x-magpie-failover-skipped` headers.
- **Unkeyed group 5xx POST replay** (#13): group POST failover now switches automatically by default only on guaranteed-unprocessed failures (`connect_failed`, HTTP `429`, `402`/`422` quota exhausted); ambiguous `500`/`502`/`503`/`504` and read timeouts require `--shared-idempotency` + `Idempotency-Key` or explicit `--failover-on-5xx`.
- Hardened client config JSON patching for empty/whitespace-only files (#13).

### Changed

- Desktop dashboard redesigned in a white / cool-black theme and wired to the `/api/status` pool fields: agent routes (Claude Code, Codex, OpenCode, Gemini CLI), provider pool with 429/503 counts, failover groups, profiles, usage ledger and phone breaker state.
- Website rebuilt as a white / cool-black page with a manual theme toggle and an interactive stage: a macOS window (agent → `provider/model`, group 429 failover, profile switch, quota bars) next to an iPhone with the PAUSE button and four scene buttons.
- Release title and primary asset naming migrated to `Magpie-Rust v0.7.0` (`magpie-rust-*` CLI archives, desktop installers, and Android APK), while keeping `kestrel` inside CLI archives and `scripts/install.sh` backward-compatible with older tags.
- Refined all 8 language READMEs and the GitHub Pages site to `v0.7.0` with verified binary size (`4.7 MiB`) and 60 passing Rust tests.

## [0.6.0] - 2026-12-22

### Added

- Bidirectional **Messages ↔ Chat** cross-protocol bridges (`/bridge/v1/messages` and `/bridge/v1/chat/completions`) and a stateless **OpenAI Responses API → Anthropic Messages** bridge (`/bridge/v1/responses`) for common text and multi-tool workflows (JSON and SSE).
- Pass-through `/v1/responses` SSE lifecycle and disconnect validation (`response.created` through terminal `response.completed`/`incomplete`/`failed`/`cancelled`, open/close item pairing, `function_call` JSON arguments, premature EOF detection).
- Independent upstream credentials (`--anthropic-api-key` / `KESTREL_ANTHROPIC_API_KEY`, `--openai-api-key` / `KESTREL_OPENAI_API_KEY`) with strict cross-provider credential isolation and idempotency-gated safe 503 failover across Chat ↔ Messages and stateless Responses → Messages.
- Offline local Android release signing workflow (`mobile/android/build-release.sh`) with certificate pinning (`mobile/android/release-cert.sha256`), shipping a release-signed Android Companion APK (`kestrel-android-v0.6.0-vc9-release.apk` + `.sha256`).

### Changed

- Reject unsupported and stateful `/bridge/v1/responses` operations (`previous_response_id`, `conversation`, `store: true`, `background: true`, `item_reference`, sub-resource paths, server-side tools, `reasoning`, `strict: true` schemas, structured `text.format`/`verbosity`, media blocks) explicitly with HTTP 400 and `x-should-retry: false` rather than dropping fields silently.
- Route `/v1/responses/*` to `--openai-upstream` for same-protocol pass-through without cross-protocol fallback.
- Align all eight README translations and the GitHub Pages site to `v0.6.0`, the official `https://wnzai.github.io/kestrel/` website entry, and dynamic GitHub Stars badge.

## [0.5.1] - 2026-12-22

- Refresh download links, packaging labels, localized onboarding and social cards. No change to gateway behavior.

## [0.5.0] - 2026-12-22

- [v0.5.0](docs/releases/v0.5.0.md) adds an opt-in Messages to Chat adapter, desktop tray and paired LAN dashboard with optional controls. Dispatched writes now require shared idempotency for failover.

## [0.4.1] - 2026-12-22

### Fixed

- On Windows, keep the launcher's inherited standard pipes out of the
  background gateway so captured commands can reach EOF immediately.
- Bound startup retries by elapsed time. Test captured and inherited streams,
  PID cleanup and immediate restart with per-command deadlines.
- Run the Rust suite on Windows Server 2022 on pushes and pull requests.

## [0.4.0] - 2026-12-22

### Added

- Start a detached gateway with `kestrel up`, inspect it with `kestrel status --json`
  and drain it with `kestrel down`. A managed child watches its own PID file.
- Keep an existing custom Codex provider active. `kestrel connect codex` adds
  an opt-in profile and reports `codex --profile kestrel`.
- New desktop icons, light and dark artwork, and a headless desktop walkthrough
  across the website and eight README translations.

### Changed

- Size-optimized release builds with thin LTO and stripped symbols.
  See [measurements and limitations](docs/releases/v0.4.0.md).

## [0.3.0] - 2026-12-22

### Added

- Optional Anthropic and OpenAI routes plus ordered, explicit fallback URLs.
  Each request starts at its selected primary. Connection failures, pre-header
  timeouts, HTTP 429/502/503/504 and explicit 402/422 quota exhaustion can
  advance the route. Empty successes and started streams never trigger replay.
- Per-target TCP checks, last response target and recent failover events in
  the local status API, structured logs and the eight-language desktop UI.
- Reversible endpoint setup for Claude Code, Codex and OpenCode through
  `connect`, `disconnect` and `doctor`. Existing model lists and reasoning
  settings stay under client control. Desktop uses the same CLI sidecar.
- Two live Responses API checks with `codex/gpt-6.2-sol` returned HTTP 200
  and OK. Direct forwarding took 1.71 s and one timeout-driven switch took
  8.91 s. Each response reported 5,507 input and 5 output tokens, matching
  the task ledger. Local over-budget checks returned HTTP 400 in under 3 ms.
  These are individual observations including upstream time.

### Fixed

- Honor an explicit HOME before Windows APPDATA in both CLI and Desktop.
  The previous Windows release test inherited a roaming profile and looked
  for generated snippets in a different directory. The v0.2.0 tag exists,
  but its release workflow did not publish installers.
- Keep the setup and settings forms stable while the dashboard refreshes.

## [0.2.0] - 2026-12-22 (tag only)

### Added

- Kestrel Desktop for macOS arm64, Windows x64 and Linux x64. The Tauri 2 app
  bundles the CLI, guides first-time setup, starts and stops the gateway,
  provides client commands and edits budgets and duplicate detection.
- A loopback-only `GET /kestrel/status` endpoint and dashboard showing task
  budgets, upstream connectivity, latency percentiles and recent requests.
- Eight languages across the README, website and desktop app, with system
  light and dark themes, new artwork, a terminal demo and desktop screenshots.
- `kestrel init` writes the environment file, Codex profile and OpenCode
  configuration. Local replay tests cover Claude Code, Codex and OpenCode.
- A reproducible benchmark. On one Apple M5 with a local mock, median overhead
  was +51 µs p50 JSON and +82 µs p50 SSE, with 15.3k / 7.4k req/s respectively
  and 3.6–5.8 MiB RSS. See the [methodology](README.md#overhead).
- A combined CLI and desktop release with per-archive checksums and a shared
  SHA256SUMS.txt, plus contribution and security guides.

### Changed

- CLI archives use platform names within each release. The installer still
  supports the v0.1.0 and v0.1.1 asset names and explains how to update PATH.
- Rust 1.88 is the declared minimum and is checked in CI.
- Budget and duplicate rejections now return HTTP 400 with actionable flag
  guidance and `x-should-retry: false` to avoid client retry loops.
  Connection failures return 502 when retries run out.

### Fixed

- Count input tokens reported by Anthropic at the start of an SSE stream.
- Explain missing upstream settings, redundant URL suffixes and busy ports
  on startup, and warn when the upstream cannot be reached.

## [0.1.1] - 2026-12-21

### Fixed

- Include `x-api-key` alongside `Authorization` when isolating task budgets
  and duplicate request digests. Clients using different Anthropic keys
  no longer share a task budget or block one another's identical requests.

## [0.1.0] - 2026-12-21

### Added

- Initial Rust gateway for one OpenAI- or Anthropic-compatible upstream.
  Loopback binding by default, credential forwarding, request and task
  limits, duplicate detection and bounded connection retries.
- JSON and SSE forwarding, interrupted-stream and empty tool-call checks,
  structured usage logs, a health endpoint and local integration tests.
- CLI archives for three platforms, checksums, shell installer, Docker
  Compose, deployment documentation and a static website.

[Unreleased]: https://github.com/wnzai/magpie-rust/compare/v0.7.0...HEAD
[0.7.0]: https://github.com/wnzai/magpie-rust/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/wnzai/magpie-rust/compare/v0.5.1...v0.6.0
[0.5.1]: https://github.com/wnzai/kestrel/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/wnzai/kestrel/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/wnzai/kestrel/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/wnzai/kestrel/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/wnzai/kestrel/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/wnzai/kestrel/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/wnzai/kestrel/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/wnzai/kestrel/releases/tag/v0.1.0
