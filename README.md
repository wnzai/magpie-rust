<div align="center">

**English** · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Español](README.es.md) · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=en">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**A Rust seatbelt for your coding agents.**

<a href="https://wnzai.github.io/magpie-rust/?lang=en#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · A Rust seatbelt for your coding agents. 429 → 200 · MCP" />
</picture>
</a>

### **2 AM. Claude Code hits a `429`. Your other agent is stuck in a retry loop.**

Put your subscription first and a backup API key next. Magpie-Rust can switch on a rate limit, cap requests per task and pause new traffic from your phone.

**CLI** `7.78 MiB` · **Idle**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>Local build · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ Try a 429 in the simulator](https://wnzai.github.io/magpie-rust/?lang=en#live-demo)** · **[🌐 Website](https://wnzai.github.io/magpie-rust/?lang=en)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[Try MCP with Calc](docs/calc-quickstart.md) · [First run & OS warnings](docs/first-run.md)**<br>
macOS builds are not notarized. Windows builds are unsigned. Managed devices may block them.

```sh
brew trust wnzai/tap &&
  brew install \
    wnzai/tap/magpie-rust
```

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
magpie-rust setup
magpie-rust quota
```

<a href="https://wnzai.github.io/magpie-rust/?lang=en#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Magpie-Rust interactive stage (simulated): agents bound to provider/model, group failover on 429, profile switch, quota bars, loop blocking and the phone PAUSE button." />
</picture>
</a>


<p>Simulated demo of the website stage (no local connection, no paid calls) — <a href="https://wnzai.github.io/magpie-rust/?lang=en#live-demo">try Simulate 429 &amp; Phone PAUSE live in your browser ↗</a></p>

<p>Magpie-Rust is an independent Rust project. It is not affiliated with or endorsed by <a href="https://github.com/yetone/magpie">yetone/magpie</a>.</p>

</div>

### Why choose Magpie-Rust

Use API keys, local models or supported OAuth accounts with Claude Code, Codex, OpenCode and Gemini CLI.

| What you need | 🦀 **Magpie-Rust** | Try it |
| :--- | :--- | :--- |
| **One provider at a time** | Change one provider without resubmitting the others. | [`provider update`](docs/provider-edit.md) |
| **Check your plugin before switching** | Run OpenCode tools with Bun. Compatible plugins support local OAuth. Full JS hooks require Magpie. | [`plugin host inspect`](docs/plugin-host.md) |
| **Six MCP clients** | Preview a project change before connecting. | [`mcp-client preview`](docs/mcp-client.md) |
| **A subscription runs out** | Put a supported subscription first and a paid API key second in a failover group. The backup can incur charges. | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=en#live-demo) |
| **An agent keeps retrying** | Block repeated requests and cap calls or input bytes per task with `X-Magpie-Task-Id`. | [X-Magpie-Task-Id](docs/architecture.md) |
| **You’re away from your desk** | Use the paired phone on your LAN to pause new requests. In-flight requests can finish. | [Android](mobile/android/SIGNING.md) |

A failover group can try a backup on HTTP 429. By default, a POST that returns 503 is not replayed on another provider.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agents → magpie-rust on 127.0.0.1:8787 → provider pool with group failover on 429, OpenAI ↔ Anthropic bridge and a phone kill-switch." width="960" />
</picture>

## MCP and local plugins · v0.14.11

[Magpie compatibility and provider tests · 与原版 Magpie 的差距清单](docs/magpie-parity.md)

Connect six MCP clients without Bun. Install Bun separately to run reviewed tools, Chat providers or middleware.

**[→ Try Calc with Claude Code or OpenWork](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>OpenWork and Calc walkthrough</strong></summary>

- **Connect an MCP server.** Manage servers in the Desktop Extensions tab or use the CLI with OpenWork, OpenCode, Claude Code, Codex, Gemini CLI and Cursor. Replace the paths with a trusted server and your workspace. This example starts that server for tool discovery and previews the OpenWork configuration change.
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP router](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [On-demand](docs/mcp-on-demand.md) · [Client wiring & OpenWork](docs/mcp-client.md) · [Desktop Extensions](docs/desktop-extensions.md)
- **Run a local tool plugin.** Install Bun separately for plugins such as Calc. Review the package and dependencies before replacing `REVIEWED_DIGEST` with the inspected SHA-256. Plugins run with your OS privileges. The gateway and native MCP router work without Bun.
  ```sh
  magpie-rust plugin host inspect /abs/path/to/plugin --json
  ```

  ```sh
  magpie-rust plugin host trust --name calc /abs/path/to/plugin --sha256 REVIEWED_DIGEST
  magpie-rust plugin host enable --name calc
  ```

  ```sh
  magpie-rust mcp add math --plugin calc --client openwork
  magpie-rust mcp doctor --probe math --json --strict
  ```
  [Local Bun plugins & middleware](docs/plugin-host.md) · [Provider host](docs/plugin-provider-host.md) · [Worker reuse](docs/plugin-reuse-experiment.md)
- **Keep plugins that depend on the original host.** Use Magpie for unsupported sign-in flows, full JavaScript hooks, GUI plugin pages or Library sync. Connect compatible Chat models through the [loopback bridge](docs/plugin-bridge.md).

</details>

See the [v0.14.22 release notes](docs/releases/v0.14.22.md) for backups, usage checks and rollback.

After an upgrade, status, doctor and up warn if an older gateway is still running. Restart it with `magpie-rust down && magpie-rust up`. Homebrew 7 uses `brew trust wnzai/tap` before installation.

### What carries over?

Compare Magpie-Rust v0.14.11 with yetone/magpie v0.1.7847. Magpie-Rust includes a native Rust MCP router/hub, `mcp-client` binding (including OpenWork), Desktop Extensions UI, and an optional local Bun host for reviewed tool, Chat/Responses provider, and Chat middleware plugins; keep Magpie for unsupported sign-in flows, full JS/`magpie.hooks` middleware, GUI plugin pages, Library sync, and intent routing.

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [Source comparison](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [Test evidence](docs/migration.md)

| Workflow | Coverage | Migration decision |
| --- | --- | --- |
| API keys and models | Aligned | Import supported Anthropic Messages, OpenAI Chat and Responses providers, key pools, model lists and `quotaGroups`. Check skipped entries. Edit one provider in Desktop or with `provider update`. [↗](docs/provider-edit.md) |
| Client setup | Partial | HTTP gateway adapters for Claude Code, Codex, OpenCode and Gemini CLI; conflict-safe `mcp-client` MCP wiring for 6 clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, zero auto-approve). Keep other agents such as Pi in Magpie. [↗](docs/mcp-client.md) |
| Group routing | Partial | Rebuild flat groups. Map `order` to `failover` and `rotate` to `round-robin`. Check `usage` and `pace` settings. No `smart`, nested groups or intent classifier. |
| OAuth and subscriptions | Partial | Import Codex, Claude or Gemini credentials. Check the model and protocol. Keep Copilot in Magpie. |
| Provider plugins | Partial | The local Bun host accepts API keys. For compatible plugins, sign in with `plugin host login`, then run `plugin host serve --oauth` to reuse the saved session. A separate v0.14.13 macOS arm64 check simulated authorization for three original packages: `doubao-work`, `kimi-work`, `workbuddy`. [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| Gateway middleware | Partial | Native `block-patterns` guard, offline `cases.json` check (`check-middleware`), and opt-in foreground Bun `serve --middleware` (`request`/`response`/`both`/`event` on direct loopback `POST /v1/chat/completions`, plain text only). Keep Magpie for `moejs`/tool-arg rewrites, other protocols and `magpie.hooks`. [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| Plugin tools and extensions | Partial | Optional local Bun `plugin host mcp` runs reviewed OpenCode tool plugins over MCP stdio with SHA-256 trust and independent `unpack`/`update`/`rollback` version switching. Explicit `skills:read` snapshots use `plugin host skills --help`; reviewed built-in agent adapters and offline pages are package-specific. No shared JS session or runtime extensions. Run `magpie-rust plugin check --help` (main) first, and treat a detected entry as a review result, not proof of execution. [↗](docs/plugin-host.md) |
| Client plugins | Missing | No Library sync for Claude plugins or Pi packages. Manage client-side extensions separately. |
| MCP and Library | Partial | Native Rust `mcp serve` stdio router, optional loopback `mcp hub`, `--on-demand`, `mcp doctor --probe`, `mcp pin`, `mcp-client` (6 clients including OpenWork) and Desktop Extensions tab. No MCP OAuth, SSE transport, remote/LAN MCP sharing or Library/shared skills sync. [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| Sharing and sync | Partial | LAN caller keys support daily token and monthly USD caps (`mcp hub` is loopback-only). Keep Magpie for remote configuration and WebDAV or S3 sync. |

### First import of a dynamic Codex subscription

Ordinary `import-magpie` stays offline. If a Magpie login has no static `models`, you can explicitly check exact model slugs against the official live Codex catalog. Use the original `logins.json` in place so sibling restrictions are checked. Keep all source files intact.

```sh
magpie-rust import-magpie --logins ~/.config/magpie/logins.json --codex-models MODEL --dry-run --json
magpie-rust import-magpie --logins ~/.config/magpie/logins.json --codex-models MODEL --apply REVISION
magpie-rust import-magpie --undo RECEIPT
```

Replace `MODEL` with one slug or a comma-separated selection. Preview and apply each send the saved access token and workspace ID to the official catalog. Apply requires the preview's `revision` and an unchanged source, registry and response. Only listed selections and recognized declared capabilities are saved. Undo uses the apply result's `receipt` offline and refuses any subsequent registry edit. It restores an existing registry byte for byte. If no registry existed, it leaves an empty JSON object.

This strict mode accepts one explicitly enabled Codex login with matching workspace, member and email, an unexpired official client token, and an absent or empty provider list. Settings may contain appearance and language preferences or empty model filters. Standard Go workspace labels (such as `email · Team`) must match token claims. Plan-restricted models require an exact access-token plan match. Models requiring a special executor, orchestrator or review policy are excluded. Unknown restrictions, renamed identities, existing Codex accounts and alias collisions block import. No redirects, custom endpoints, refresh, overwrite or partial imports. Only the checked access token is retained, so access ends when it expires.

### Try one client

Close Claude Code. Preview the import and check warnings. Back up your registry, then import supported providers and build a group with your own model IDs. The import can also copy supported logins unless you pass `--no-logins`.

```sh
magpie-rust import-magpie --dry-run --no-logins
```

```sh
magpie-rust import-magpie --no-logins
magpie-rust group add safe-g models=p1/m1,p2/m2 routing=failover
magpie-rust claude group/safe-g
magpie-rust up
magpie-rust doctor
```

Disconnect restores the backed-up client settings. Reconcile later edits first. The imported registry stays in place.

```sh
magpie-rust disconnect claude
```

Run `magpie-rust down` only if you started the gateway here and no other clients use it.

> Import credentials from a signed-in CLI with `magpie-rust auth import codex` (also `claude` or `gemini`). Import stores tokens in `~/.config/magpie-rust/magpie.json` (mode 0600 on Unix). Check with `magpie-rust auth status`. For Codex, try `magpie-rust codex codex-oauth/gpt-5.6-luna` or choose a model available to your account. For a custom Codex provider, launch with `codex --profile magpie-rust`. Existing managed inline profiles require `magpie-rust disconnect codex` before rebinding.

<details>
<summary><strong>Try the live simulation or inspect the test</strong></summary>

### Try one request · Real gateway, local mock providers

In the test, `POST /v1/messages` with model `group/safe-g` goes to `p1/m1`. On 429, `p2/m2` answers with 200 and `x-magpie-provider: p2`. On 503, the client gets 503 and the backup sees no request. A paid fallback can incur charges.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>Other installers and an example with three providers</strong></summary>

### Install in one line

Windows x64 uses the CLI ZIP or Desktop MSI. Verify the checksum before installation.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# add accounts (keys stay in env vars)
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# one failover group across plans
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# bind agents, then save the scene
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# start, check, read the ledger
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

To start the gateway automatically when you log in, install the per-user service with `magpie-rust service install`. Inspect it with `magpie-rust service status` and remove it with `magpie-rust service uninstall`. On macOS this uses a LaunchAgent, and on Linux it uses a systemd user unit. Re-run install after an upgrade if the executable path changes.

macOS arm64 / x86_64 · Linux x86_64. The script verifies the `.sha256` and installs `magpie-rust` to `~/.local/bin` (if not on `PATH`, run `export PATH="$HOME/.local/bin:$PATH"`). Windows: grab the `.zip` from Releases.

</details>

[Release notes](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [Open issues](https://github.com/wnzai/magpie-rust/issues) · [Open PRs](https://github.com/wnzai/magpie-rust/pulls) · [Contribute](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 Or let your AI agent do it

> Install magpie-rust from github.com/wnzai/magpie-rust (via `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` or the verified release installer), add my providers with `magpie-rust provider add`, create a failover group, bind my agent with `magpie-rust claude group/<name>`, run `magpie-rust up` and `magpie-rust doctor`, then show `magpie-rust quota` without making a paid request.

### Downloads (v0.14.22)

| macOS | Windows | Linux | Android breaker |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **macOS Desktop** · On macOS, first compare the DMG’s SHA-256 with `SHA256SUMS.txt` from the same release. The DMG is unsigned. After mounting it, run `codesign --verify --deep --strict` on the `.app` inside. The app and its two executables have ad-hoc signatures, with no Apple Developer ID signature or notarization. These signatures cannot prove developer identity or guarantee Gatekeeper approval.
>
> The installer checks the DMG against `SHA256SUMS.txt` before mounting and keeps your configuration. See [macOS verification](docs/deployment.md#macos-desktop-dmg) and [first run & OS warnings](docs/first-run.md).
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **Updates & upgrades (all platforms):** run `magpie-rust update` (CLI), open **Settings → Updates** (Desktop), or tap **Check for updates** (Android Companion). Stable releases only, 24 h rate-limited, 3 s timeout, offline non-blocking, zero user data sent, no silent installation, and existing config is always preserved. Disable auto-checks anytime via `magpie-rust update --auto off`, `MAGPIE_RUST_NO_UPDATE_CHECK=1`, or the GUI toggle. Upgrading from `v0.9.2` or earlier? See [deployment.md](docs/deployment.md#upgrading-from-v092-or-earlier-first-time-upgrade).

> [!NOTE]
> The website interactive demo, GIFs, and desktop screenshots use simulated/mock data and never touch your machine or send paid API requests. For real gateway forwarding against local mock HTTP servers, see [Try it locally](docs/migration.md#try-it-locally).

## Privacy, LAN sharing & `pace` routing

### In-memory privacy redaction

```sh
magpie-rust privacy on
```

Before forwarding, Magpie-Rust replaces API keys, private keys, bearer tokens, emails, and Luhn/checksum-valid card or ID numbers with stable placeholders (`{{API_KEY_xxxx}}`, keeping prompt caches warm) and restores originals in JSON, SSE, and cross-protocol tool-call responses. Originals stay strictly in process memory — never written to disk — and `magpie-rust quota` / `status` report the session redaction count.

### LAN sharing & per-caller quotas

With sharing off on loopback, proxy requests need a Host of `localhost`, `127.0.0.1` or `[::1]` (optional port). CLI requests can omit Origin. The proxy accepts HTTP(S) origins on those same hosts and the exact Tauri origins `tauri://localhost`, `http://tauri.localhost` and `https://tauri.localhost`. Other origins (including `null`) and requests marked `Sec-Fetch-Site: cross-site` receive 403 before forwarding, even for plain text.

For a trusted desktop client, set `MAGPIE_RUST_PROXY_ORIGINS=app://editor,app://viewer` in `magpie-rust.env` or repeat `serve --proxy-origin app://editor`. Restart the gateway. List only exact origins you control. They can spend your provider credits locally without a caller key. This setting neither enables CORS nor overrides cross-site or Host checks. Sharing or binding a non-loopback address uses the caller-key policy below instead. Use `--require-key-local` to protect local requests in that mode.

```sh
magpie-rust share on --listen 0.0.0.0:8787
magpie-rust key add teammate --daily-tokens 200000 --monthly-usd 20 --models group/opus-pool
magpie-rust key list && magpie-rust quota
```

- **Default off:** Magpie-Rust stays bound to `127.0.0.1:8787` until you run `share on` (which prints your LAN URL).
- **Caller keys & quotas:** `key add` prints the generated `mgp_...` key once and stores only its SHA-256 hash on disk. Incoming keys are verified with constant-time hash comparison and never logged. Missing or invalid keys from LAN return `401` (loopback `127.0.0.1` is exempt unless `--require-key-local` is set); exceeding a daily token or monthly USD cap returns `429` with `limit_name`, `reset_at`, and `Retry-After`. `magpie-rust quota` (and `--json`) adds a **By Caller** summary.
- **Model restrictions** apply to proxy requests whenever the key has a nonempty `--models` list, including `*`. Only POST requests to supported inference and token-counting paths can pass. The gateway checks the model in the Gemini path or a single top-level JSON `model` field. Resource operations such as listing models, reading stored responses, or managing files return `403 caller_model_forbidden` even if the body names an allowed model.
- **Status & mobile breaker auth:** When LAN sharing is enabled, `GET /api/status` also requires a valid caller key for non-loopback requests (and locally if `--require-key-local` is enabled) and never exposes key hashes or secrets. The phone kill-switch continues to use its dedicated LAN HTTPS pairing mechanism (`companion.py` on `:9443`, one-time QR/link → 24-hour `HttpOnly` session, zero provider keys on the phone).

### `pace` vs `usage` routing

- **`usage`** (`routing=usage`) picks the enabled target with the **lowest cumulative token usage** in the ledger — ideal when accounts have identical limits or no reset window.
- **`pace`** (`routing=pace`) picks the enabled target with the **highest remaining quota per second until reset** (`remaining_quota / seconds_until_reset`), computed from each provider's `--quota-limit <tokens>` and `--quota-reset daily|weekly|monthly` plus windowed usage in the ledger. Accounts with more unused quota or an imminent reset are burned first so quota does not go to waste before reset:

```sh
magpie-rust provider add plan-a --api-key-env PLAN_A_KEY --quota-limit 500000 --quota-reset daily
magpie-rust provider add plan-b --api-key-env PLAN_B_KEY --quota-limit 2000000 --quota-reset monthly
magpie-rust group add paced-pool models=plan-a/claude-opus-5-5,plan-b/claude-opus-5-5 routing=pace
```

## Connect and restore client settings

The gateway can serve a configured model list and rewrite a group name to the selected upstream model.

Desktop and the CLI use the same endpoint overrides. Close clients first. Connect backs up each file to `.magpie-rust.bak` and writes a `.magpie-rust.json` marker (both restricted to owner-only permissions) while preserving existing config file permissions. Disconnect restores original bytes and file permissions, or removes a newly created file. If a file changed, reconcile edits manually. `magpie-rust doctor` prints a human-readable checklist (pass `--json` for raw JSON) covering the port, TCP latency and client wiring. Use `--home DIR` (or `MAGPIE_RUST_HOME`) for an isolated setup.

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | Environment variable | API |
| --- | --- | --- |
| `--home` | `MAGPIE_RUST_HOME` | Isolate gateway & client config root |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Independent key used only when forwarding to Anthropic (CLI/env only, never written to config) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | Independent key used only when forwarding to OpenAI (CLI/env only, never written to config) |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | Opt-in flag allowing POST 5xx/timeout failover when the request carries a non-empty `Idempotency-Key` |
| `--failover-on-5xx` | `MAGPIE_RUST_FAILOVER_ON_5XX` | Explicit opt-in allowing unkeyed group POST failover on ambiguous `5xx`/timeout responses (accepts potential double-billing) |

`POST /v1/messages/count_tokens` returns a local estimate such as `{"input_tokens":2,"estimated":true}`. Supply a model and nonempty Anthropic messages. Caller keys must allow the requested model name. The gateway adds UTF-8 bytes for system and message text, tool names, descriptions, compact JSON schemas and arguments, and text results, then divides by four and rounds down. Short inputs can return zero. Images, documents and unsupported blocks return 400. This estimate omits protocol overhead and can differ from provider tokenization. It generates no output tokens, contacts no provider and incurs no charge.

Routing groups (`group/<name>`) match on URL path only (preserving query strings such as Claude Code's `/v1/messages?beta=true` on same-protocol routes) and switch automatically by default **only** on the following conditions: TCP connection errors, HTTP `429`, and explicit `402`/`422` quota exhaustion. Ambiguous `500`/`502`/`503`/`504` responses and read timeouts on `POST` never replay by default (the gateway returns the upstream `5xx` with `x-magpie-failover-skipped` and logs `failover_blocked`); enable keyed replay with `--shared-idempotency` + `Idempotency-Key`, or explicitly opt in with `--failover-on-5xx`. Never fails over after streaming starts or on an empty HTTP 200. **Only configure trusted destinations. Explicit `auth=passthrough` same-protocol targets receive the original body and client Authorization or x-api-key. API-key targets require their configured provider key and strip client credentials; cross-protocol bridges and failover never forward one provider's credentials to another provider. No telemetry.**

### Test a saved provider key locally

```sh
magpie-rust provider test my-provider --model my-model --key-slot 2
```

The provider and model must be explicitly configured, and the provider must be enabled.
Slots are one-based in the order of the saved API key and its additional keys, with
duplicate values counted once. Providers using environment-backed keys, OAuth, or
passthrough are rejected before sending.

The command sends one fixed, non-streaming request to the provider's configured
native endpoint with a 16-token output cap. It uses the configured upstream proxy
and respects the request guard, request size, timeout, and provider token budget.
There are no retries, redirects, or account switches. The JSON
reports HTTP reachability, completion, returned model verification, and upstream
usage separately. Verification requires a completed answer and a model identifier
that matches the request or a recognized alias. A wrong or missing identifier
causes a nonzero exit. Reported input and output tokens are recorded even if
verification fails. A reported total is preserved separately when the upstream
omits the split. Costs require a confirmed model and a token breakdown. The
command never prints the response body, credentials, or unrecognized model
identifiers.

By default the standalone command requires an inactive gateway and an exclusive
profile lock. It never stops a gateway.

To test a saved slot while a compatible local gateway is running, explicitly use

```sh
magpie-rust provider test my-provider --model my-model --key-slot 2 --online
```

Online testing requires one loopback-only gateway on Unix and an owner-only
locked live registration. On Windows, `--online` reports unsupported without
dispatching a request. Standalone testing and live status remain available.
The CLI authenticates with the local control token
and sends only the provider ID, model ID and slot number. The gateway resolves
the saved key, applies its live limits and cooldowns, and records the attempt
once in its own ledger. A 429 with Retry-After can cool the tested slot. Only
one test runs at a time. Normal traffic continues while a test runs.
Both modes enforce the original account's model permissions for imported providers.

An older, ambiguous or unprotected gateway reports online testing as unsupported.
Sharing, required local caller keys, privacy mode and middleware disable online
tests. A paused gateway, a cooling target or insufficient budget also refuses
the test before dispatch. If the client disconnects, check the ledger before
retrying. There is no automatic fallback to a standalone or ordinary request.

### Cross-protocol bridges & safe failover

Same-protocol paths (`/v1/messages`, `/v1/chat/completions`, `/v1/responses`, `/v1/responses/*`) pass through unchanged (including query strings) to their matching upstream, preserving all provider-native parameters (such as `previous_response_id`, `store`, `reasoning`, and server-side tools).

When you need protocol translation or cross-protocol failover:

- **Cross-protocol bridges (JSON & SSE, verified on real Claude Code & Codex CLI 0.179.0 payloads):**
  - `POST /bridge/v1/messages` (and group failover `/v1/messages` → OpenAI Chat or OpenAI Responses): supports string and content-block array `system`, Anthropic `image` (base64/URL) ↔ `image_url`/`input_image`, `document` (PDF base64/URL) ↔ `file`/`input_file`, `web_search_20250305` ↔ `web_search_options`/`web_search_preview`, `thinking` / `output_config.effort` ↔ `reasoning_effort` / `reasoning` (and reverse Chat `reasoning_content` / Responses `reasoning` summary → Anthropic `thinking` blocks in JSON & SSE), plus parallel `tool_use` and string/array `tool_result` blocks.
  - `POST /bridge/v1/chat/completions` (and group failover `/v1/chat/completions` → Anthropic): text, `image_url` (base64/URL), PDF `file`, `web_search_options`/`web_search_preview` → `web_search_20250305`, `strict: true` function schemas and `response_format` (`json_schema`/`json_object`) degraded into Anthropic `input_schema` + system constraints, parallel tool calls, merged `tool_result` turns, and `reasoning_effort` ↔ `thinking` / `reasoning_content`.
  - `POST /bridge/v1/responses` (and group failover `/v1/responses` → Anthropic): text, `input_image`, PDF `input_file`, `instructions`/leading `developer`/`system`, `function` tools (including `strict: true`), `text.format` (`json_schema`/`json_object`), `web_search`/`web_search_preview` → `web_search_20250305`, parallel `function_call`/`function_call_output`, `reasoning.effort` ↔ Anthropic `thinking` → Responses `reasoning` summary items (JSON & SSE), local gateway session chaining (`previous_response_id`, `store: true`, `conversation` with TTL, LRU cap, and optional `--persist-sessions`), plus full Responses SSE lifecycle (`response.created` → `response.completed`/`response.incomplete`).
- **Explicit fail-closed rejections (never silently swallowed):** `/bridge/v1/responses/*` sub-resources (retrieve/delete/cancel/input_items), `background: true`, `item_reference`, unknown/expired `previous_response_id`, non-equivalent server tools (`file_search`, `code_interpreter`, `computer_use_preview`, `image_generation`, `mcp`, Anthropic `computer_*`/`bash_*`), audio blocks (`audio`/`input_audio`), server-side `file_id` references without inline data/URL, and unknown `include` options fail closed with `400` (`x-should-retry: false`). When a group backup target is skipped, Magpie-Rust logs `candidate_skipped` and returns `x-magpie-skipped-targets` / `x-magpie-failover-skipped` headers explaining which backup was skipped and why.
- **Credential isolation:** `/bridge/v1/chat/completions` and `/bridge/v1/responses` never forward OpenAI `Authorization: Bearer` headers to Anthropic; they require `--anthropic-api-key` (`MAGPIE_RUST_ANTHROPIC_API_KEY`) or an explicit `x-api-key` header (otherwise `401`). API keys are never written to `magpie-rust.env`, `/api/status`, or stderr logs.
- **5xx failover protection:** On ambiguous `5xx` (such as `503`), POST failover activates only with `--shared-idempotency` + a non-empty `Idempotency-Key` (or explicit `--failover-on-5xx` for groups). Stateful or non-equivalent requests never silently fail over and report skipped targets via response headers and stderr logs.

```sh
# Example: OpenAI primary with safe cross-protocol failover to Anthropic
MAGPIE_RUST_ANTHROPIC_API_KEY="$ANTHROPIC_API_KEY" \
magpie-rust serve \
  --upstream https://api.openai.com \
  --openai-upstream https://api.openai.com \
  --anthropic-upstream https://api.anthropic.com \
  --shared-idempotency
```

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md) · [v0.14.22 release notes](docs/releases/v0.14.22.md)


- **Local only by default.** It binds to `127.0.0.1:8787`, runs as a single binary, and needs no GUI. It never starts a model.
- **Budget guardrails.** It sets per-request and per-task caps on request-body bytes and request count, and over-budget requests get a `400` (a `413` when a Messages, Chat Completions, or Responses POST body is too large) whose `error.message` says which flag to change, plus `reason`, `estimate`, and `limit`.
- **Duplicate blocking.** Identical requests that repeat inside a time window are rejected before they reach the upstream.
- **Stream protection.** SSE events are forwarded in their original byte order. Empty `tool_calls` completions on Chat, Responses API SSE lifecycle violations or EOF truncation before a terminal event (`response.completed`/`incomplete`/`failed`/`cancelled`), malformed bridged tool JSON, and upstream disconnects end the stream with an error and `complete: false` instead of a silent success.

> Magpie-Rust measures **request-body bytes**, plus model tokens when the upstream reports them. These are usage estimates for guardrails. They are not a bill or a cost figure.

By default Magpie-Rust listens on loopback only and never logs full prompts or request bodies.



## Quick start

Magpie-Rust sits between your coding agent and one upstream API. Three steps get it running.

### 1. Install

On macOS arm64 or x86_64 and Linux x86_64, install via Homebrew or download the [GitHub Release](https://github.com/wnzai/magpie-rust/releases) with `.sha256` verification:

```sh
brew trust wnzai/tap && brew install wnzai/tap/magpie-rust
# or:
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
magpie-rust --version
```

If the script says `~/.local/bin` is not on your `PATH`, run the `export PATH=...` line it prints. To pin a version, pass the tag: `... | sh -s -- v0.14.22`. Windows: download the `.zip` from the release and follow [deployment](docs/deployment.md#install-a-github-release). From source: `cargo install --locked --git https://github.com/wnzai/magpie-rust`.

### 2. Configure and start

#### Free-to-start routes (zero paid key required)

```sh
# Local models via Ollama (100% offline, no key)
magpie-rust provider add ollama --models qwen3-coder

# Gemini API free-tier key
magpie-rust provider add gemini --api-key-env GEMINI_API_KEY --models gemini-2.5-flash

# OpenRouter free models
magpie-rust provider add openrouter --api-key-env OPENROUTER_API_KEY --models deepseek/deepseek-r1:free
```

#### Same-agent subscription passthrough (keep your own subscription + add the seatbelt)

In passthrough mode, wrap your already-logged-in Claude Code or Codex without importing OAuth tokens (client `Authorization` / `x-api-key` headers pass straight to the official same-protocol endpoint, never written to disk or logged):

```sh
# 1. One-command passthrough seatbelt (anti-loop budgets, duplicate block, phone pause, quota)
magpie-rust claude passthrough && magpie-rust up

# 2. Or fail over from your subscription to an API key automatically on 429:
magpie-rust provider add claude-sub --protocol anthropic --base-url https://api.anthropic.com --auth passthrough
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
magpie-rust group add sub-fallback models=claude-sub/*,deepseek/deepseek-chat routing=failover
magpie-rust claude group/sub-fallback && magpie-rust up
```

#### Legacy single-upstream mode

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init` writes `~/.config/magpie-rust/magpie-rust.env` plus a Codex profile and an OpenCode config next to it, and prints the next steps. Use the upstream's base URL **without** `/v1`: clients already send `/v1/...` paths. `magpie-rust serve` listens on `http://127.0.0.1:8787` and logs one JSON line per request to stderr. Check it with `curl http://127.0.0.1:8787/healthz`.

Use the default upstream for all clients, or choose protocol-specific endpoints as shown above. Separate instances are optional.

### 3. Point your agent at Magpie-Rust

Only configure trusted destinations. Each attempted server receives the original body and Authorization or x-api-key. No telemetry.

**Claude Code** (Anthropic Messages API, `x-api-key`):

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`). `magpie-rust init` wrote the profile, so copy it into Codex's config directory:

```sh
cp ~/.config/magpie-rust/codex.config.toml "${CODEX_HOME:-$HOME/.codex}/magpie-rust.config.toml"
export OPENAI_API_KEY=sk-...
codex --profile magpie-rust
```

The profile contains:

```toml
model = "gpt-5.5"
model_provider = "magpie-rust"

[model_providers.magpie-rust]
name = "Magpie-Rust"
base_url = "http://127.0.0.1:8787/v1"
env_key = "OPENAI_API_KEY"
wire_api = "responses"
```

**OpenCode** (OpenAI Chat Completions, `Authorization: Bearer`):

```sh
export OPENAI_API_KEY=sk-...
OPENCODE_CONFIG=~/.config/magpie-rust/opencode.json opencode
```

Or merge its `provider.magpie-rust` block into your project's `opencode.json`:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "provider": {
    "magpie-rust": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "Magpie-Rust",
      "options": { "baseURL": "http://127.0.0.1:8787/v1", "apiKey": "{env:OPENAI_API_KEY}" },
      "models": { "gpt-5.5": { "name": "gpt-5.5" } }
    }
  },
  "model": "magpie-rust/gpt-5.5"
}
```

Pass `magpie-rust init --model <name>` to write a different model into the Codex and OpenCode files. The model must be one your upstream serves.

These setups were checked against Claude Code 2.1.332, codex-cli 0.179.0, and opencode 1.19.6, each running a streamed turn with a tool call through Magpie-Rust to a local mock. Their captured requests are replayed in [`tests/clients.rs`](tests/clients.rs).

### Per-task budgets

Budgets on request count and total bytes apply per `X-Magpie-Task-Id` header (1-64 characters of `A-Za-z0-9._-`). Each client can send one:

| Client | How to add the header |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | in the profile's `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | in `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

Tasks are isolated by the ID together with the client credentials. The per-request byte limit and duplicate blocking apply to every request, with or without a task ID.

### Docker

Compose publishes the gateway on host loopback `127.0.0.1:8787` only:

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

See [deployment](docs/deployment.md) for release installation, containers, and health checks, [support matrix](docs/support-matrix.md) for platform coverage, and [architecture](docs/architecture.md) for the request path.

## Extensions, MCP & optional local Bun host

Magpie-Rust keeps three runtime modes cleanly separated and opt-in:

- **Native Rust / Tauri (default, zero Bun/Node):** HTTP model gateway, native [`block-patterns`](docs/block-patterns.md) guard, built-in [`mcp serve`](docs/mcp.md) stdio router (empty on start, per-client `--allow`/`--limit` policy, read-only `mcp doctor --probe`, `mcp pin` drift blocking), optional loopback [`mcp hub`](docs/mcp-hub.md) (per-client bearer token files, `--idle` reaping, opt-in `--share-stateless`), opt-in [`--on-demand`](docs/mcp-on-demand.md) discovery (`find_tools` + `tools/list` refresh), conflict-safe [`mcp-client`](docs/mcp-client.md) wiring for 6 clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`), and the Desktop **Extensions** tab ([`desktop-extensions.md`](docs/desktop-extensions.md)).
- **Optional local Bun host (`plugin host`, off by default):** uses a separately installed Bun binary (runs with your OS privileges—not a sandbox; no auto-downloads or online marketplace). Requires `inspect` → `trust --sha256` (registered disabled) → `enable`, and supports independent version switching and rollback (`unpack` / `update` / `rollback` with `--accept DIGEST`) without updating Magpie-Rust. Covers reviewed OpenCode tool plugins over MCP stdio (`plugin host mcp`, opt-in stateless `--reuse-idle-ms`), Chat/Responses/SSE provider plugins with an API key or supported OAuth (`plugin host serve`), offline `cases.json` checks (`check-middleware`), and foreground `POST /v1/chat/completions` middleware (`serve --middleware`).
- **Original Magpie loopback bridge (`plugin discover`/`add`):** keep original Magpie running only when you need unsupported sign-in flows, managed plugin accounts/auto-updates, full `moejs` hooks/`magpie.hooks`, GUI plugin pages, or Library sync ([`plugin-bridge.md`](docs/plugin-bridge.md)).
- **Approval & OpenWork boundaries:** `mcp-client` never writes auto-approve flags (Claude `.mcp.json` stays `Pending approval`, Codex requires a trusted project, Gemini omits `trust`, and optional `mcp-client deskdive-guide` keeps DeskDive's local HUD `Confirm`). OpenWork uses `--project <WORKSPACE>` flat `mcp` layout without touching `runtime.sqlite` (refuses UTF-8 BOM and flat/nested mixing; trigger **Reload engine** in OpenWork after edits).

[MCP router](docs/mcp.md) · [Client binding & OpenWork](docs/mcp-client.md) · [Loopback MCP Hub](docs/mcp-hub.md) · [On-demand tools](docs/mcp-on-demand.md) · [Local Bun plugins & middleware](docs/plugin-host.md) · [Bun provider host](docs/plugin-provider-host.md) · [Worker reuse](docs/plugin-reuse-experiment.md) · [Original Magpie bridge](docs/plugin-bridge.md) · [Desktop Extensions UI](docs/desktop-extensions.md)

## Desktop app

Magpie-Rust Desktop (`app/`, Tauri 2) wraps the same `magpie-rust` binary. It starts and stops the gateway, writes the config the way `magpie-rust init` does, shows copyable setup commands for Claude Code, Codex and OpenCode, and edits budgets and the duplicate window. Its **Extensions** tab ([`desktop-extensions.md`](docs/desktop-extensions.md)) works offline without configuring an upstream first, lists registered MCP backends across all 6 clients and local plugin trust/drift status (without exposing secrets, `argv`, or host source paths), requires inline confirmation before enable/disable, and runs click-only connection checks (`mcp doctor --probe`, read-only tool lists, zero tool calls). The dashboard polls the gateway's local `GET /api/status` every second: which `provider/model` or group each agent (Claude Code, Codex, OpenCode, Gemini CLI) uses, the provider pool with 429/503 counts, failover groups and recent failovers, the active profile, the usage ledger, per-task budget bars, p50/p99 latency, and recent requests with blocked ones in red and their reason. It follows the system light/dark theme and language (eight languages, switchable in the header).

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-dark.png" />
  <img src="docs/screenshots/app-dashboard-light.png" alt="Magpie-Rust Desktop v0.12.3, real UI rendered with mock status data (not a live paid run): reversible client wiring, failover history, per-task budgets, and requests blocked locally." width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="Phone breaker: pause new requests from your phone (mock.local)" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3, real UI rendered with mock status data (not a live paid run): reversible client wiring, failover history, per-task budgets, and requests blocked locally.</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) is available for macOS arm64 (`.dmg`), Windows x64 (`.msi` and setup `.exe`) and Linux x64 (`.AppImage` and `.deb`). See [macOS verification](docs/deployment.md#macos-desktop-dmg). Windows installers are unsigned (verify `SHA256SUMS.txt`; SmartScreen may warn). The [Android Companion APK (`v0.14.22`, `versionCode=69`)](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) is offline release-signed with a pinned certificate (see [`mobile/android/SIGNING.md`](mobile/android/SIGNING.md)). To build Desktop locally:

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (vitest) and `npm run screenshots` (headless Chrome with mock status data) test the UI without opening a window; `cargo test` in `app/src-tauri` drives the real binary through init, start, status and stop.

### Status API

`GET /api/status` answers only loopback clients with a loopback `Host` header (other requests get `403`, which also blocks DNS-rebinding pages). It returns `version`, `uptime_s`, `config` (listen address, upstream and every budget setting), `upstream` (`reachable`, `target`, `connect_ms`, `error`, from a TCP probe every 10 s), `latency` (`samples`, `p50_ms`, `p99_ms` of forwarded requests), `tasks` (per task ID: `requests` and `input_bytes` as `used` / `limit` / `remaining`, plus `output_bytes` and `model_tokens`), `recent_requests` (the last 200: `method`, `path` without query string, `status`, `duration_ms`, `blocked`, `reason`, `task`), plus the pool fields: `providers` (name, protocol, models, priority, `enabled`, `api_key_source`, never the key itself), `groups` (strategy and ordered `provider/model` targets), `profiles` and `active_profile`, `agent_routes` (agent → `provider/model` or `group/name`), `gate` (phone breaker mode), `failovers`, and `usage_ledger` (requests, 429/503 counts, failovers and tokens by provider, group and agent). It never contains API keys, request bodies, query strings, or model text.

## Troubleshooting

Every message below is what Magpie-Rust prints. Rejections reach the client as HTTP `400` (`413` for an oversized Messages, Chat Completions, or Responses body, `502` for upstream failures) with `x-should-retry: false`, so Claude Code, Codex, and OpenCode show the message and stop instead of retrying.

| You see | Cause | Fix |
| --- | --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | No config file, `--upstream`, or `MAGPIE_RUST_UPSTREAM` | Run `magpie-rust provider add ...` or `magpie-rust init --upstream <URL>` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | Port taken | Stop the other process or pass `--listen 127.0.0.1:<port>` (then update the client base URL) |
| `drop the trailing /v1: clients already send /v1/... paths` | `--upstream` ended in `/v1` | Use the base URL it suggests |
| stderr `upstream_unreachable` at start; client shows `502 Magpie-Rust: could not connect to the upstream ...` | Upstream down or wrong URL | Start the upstream or fix `--upstream`. Add `--retries 2 --max-attempts 3` to retry connection failures |
| `503 request_decoder_busy` | At most two zstd decodes run at once. Running and waiting uploads together are limited to eight bodies and twice `--max-request-bytes` in compressed bytes. Waits expire after 500 ms. | Retry after one second. This local rejection makes no upstream attempt and consumes no tokens. |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | Long conversation exceeded `--max-request-bytes` (32 MiB by default). Other routes return `400` | Raise `--max-request-bytes` (up to 64 MiB), or compact the conversation |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | Task budget used up | Start a new `X-Magpie-Task-Id`, or raise `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | The client sent the same body 4 times in 2 s, usually a retry loop | Investigate the loop. Raise `--max-identical-requests`, or set `--duplicate-window-ms 0` to disable |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | Bad task header | Fix the header value |

## Overhead

Measure native loopback forwarding overhead locally on your own hardware and build (excludes model inference time, cross-protocol bridging, Desktop UI, and Companion):

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

The [`examples/overhead.rs`](examples/overhead.rs) harness runs an in-process loopback HTTP mock upstream that replies immediately (~4 KiB JSON body with `x-api-key`, plus an Anthropic-style SSE stream with 20 text deltas sent one event per chunk) and compares direct requests against forwarding through Magpie-Rust: 200 warm-up + 2,000 sequential requests with default settings for latency, and 32 concurrent connections for 5 s with `--duplicate-window-ms 0` for throughput (the default duplicate tracker caps 4,096 distinct bodies per 2 s window and returns `duplicate_tracker_capacity`). Results vary by hardware, OS, and build.

**Historical release measurements:** [v0.4.0 local measurements](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 local verification](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS arm64 verification (4.6 MiB idle RSS)](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI size check** · macOS arm64 CLI file sizes in bytes, rounded ratio. Compare the extracted binary with the standalone upstream asset.

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI size check](docs/migration.md#cli-size-check)

## Configuration

Settings come from command-line flags first, then `MAGPIE_RUST_*` environment variables, then the config file (`$MAGPIE_RUST_CONFIG`, default `~/.config/magpie-rust/magpie-rust.env`, one `KEY=VALUE` per line). Run `magpie-rust serve --help` for descriptions.

| CLI flag | Env var | Default |
| --- | --- | --- |
| `--home` | `MAGPIE_RUST_HOME` | — |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | required |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off` (direct; accepts `env`, `off`, or `http://` / `https://` proxy URL) |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB), enforced on both wire and decoded bytes for zstd Responses uploads |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 (8 MiB total for requests sharing an `X-Magpie-Task-Id`) |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0 disables) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--upstream-timeout-secs` | `MAGPIE_RUST_UPSTREAM_TIMEOUT_SECS` | 120 (1–3600), wait for upstream response headers |
| `--stream-idle-secs` | `MAGPIE_RUST_STREAM_IDLE_SECS` | 300 (1–3600), maximum idle time between upstream stream events or chunks, including silent reasoning |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | `false` |
| `--failover-on-5xx` | `MAGPIE_RUST_FAILOVER_ON_5XX` | `false` |
| `--persist-sessions` | `MAGPIE_RUST_PERSIST_SESSIONS` | `false` |
| `--privacy` | `MAGPIE_RUST_PRIVACY` | `false` |
| `--share` | `MAGPIE_RUST_SHARE` | `false` |
| `--require-key-local` | `MAGPIE_RUST_REQUIRE_KEY_LOCAL` | `false` |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | unset (CLI/env only) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | unset (CLI/env only) |
| `--stream-resume` | `MAGPIE_RUST_STREAM_RESUME` | `false` |
| `--slow-member-tps` | `MAGPIE_RUST_SLOW_MEMBER_TPS` | 0 (off) |
| `--slow-member-secs` | `MAGPIE_RUST_SLOW_MEMBER_SECS` | 300 |
| `--slow-member-cooldown-secs` | `MAGPIE_RUST_SLOW_MEMBER_COOLDOWN_SECS` | 600 |

Boolean environment variables (`MAGPIE_RUST_SHARED_IDEMPOTENCY`, `MAGPIE_RUST_FAILOVER_ON_5XX`, `MAGPIE_RUST_STREAM_RESUME`, `MAGPIE_RUST_PERSIST_SESSIONS`, `MAGPIE_RUST_PRIVACY`, `MAGPIE_RUST_SHARE`, `MAGPIE_RUST_REQUIRE_KEY_LOCAL`, and `MAGPIE_RUST_NO_UPDATE_CHECK`) accept `true`/`false`, `1`/`0`, or `yes`/`no` (case-insensitive).

**Upstream proxy:** The gateway connects directly by default (ignoring shell `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`). To route non-loopback upstream traffic through a proxy, pass `--upstream-proxy env` (honors standard `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY`) or `--upstream-proxy http://proxy:8080` (`http://` and `https://` only; SOCKS is omitted to keep the binary small) on `up`/`serve`, or set `MAGPIE_RUST_UPSTREAM_PROXY`. Loopback targets (`127.0.0.1`, `localhost`, `::1`) always bypass the proxy; `magpie-rust up --upstream-proxy ...` persists the setting for restarts (`--upstream-proxy off` disables it). Proxy credentials are stripped from error responses, logs, `quota`, and `doctor`.

**Stream cut after the reply started:** For same-protocol Chat Completions, Anthropic Messages and Responses streams, an upstream disconnect after the client already received part of the reply ends with an explicit error event carrying `upstream_stream_cut` (`data: {"error":{...,"code":"upstream_stream_cut"}}` on Chat, `event: error` on Messages and Responses) before the connection closes, so clients don't wait on a silent cut. With `--stream-resume`, the gateway first asks the same provider again with the partial answer sent back (Messages as a trailing assistant message; Chat and Responses as an assistant message plus a short "continue" user turn), then the next same-protocol member of the routing group. Only the new text reaches the client; an echo of the partial answer is dropped. A reply whose tool call had already started, or a protocol violation, is not resumed. Each resume is a new upstream request and is billed by the provider. Resume can't guarantee a seamless join: models without native prefill may reword the boundary. Cross-protocol bridges are not resumed.

**Slow-member protection:** With `--slow-member-tps N` (N > 0), a routing-group member whose streamed output speed (output tokens per second after the first byte, from usage the upstream reports) stays below N for `--slow-member-secs` is moved to the back of the group for `--slow-member-cooldown-secs`. When the cooldown ends, a small streaming probe request (at most 200 output tokens) measures it in the background. The member returns only if the probe reaches N; otherwise the cooldown starts again. Replies under 32 output tokens or without usage don't count. A stream in progress is never cut, and when every member is slow the group order is unchanged. `/api/status` lists benched members under `slow_members`, and stderr logs `slow_member_benched`, `slow_member_restored` and `slow_member_still_slow`. Speed is measured per gateway process (no persistence), and local queueing counts toward a member's speed.

The full behavior reference, privacy boundary, and limitations are in [README.zh-CN.md](README.zh-CN.md).

## Behavior summary

- Forwarded responses carry `x-magpie-estimate-bytes` and `x-magpie-limit-bytes`, and task requests also carry `x-magpie-task-requests` and `x-magpie-task-input-bytes`.
- Rejections use `400` with `x-should-retry: false` (Claude Code, Codex, and OpenCode treat `429` as an upstream rate limit and retry or hide the reason) and these reasons: `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, and `duplicate_tracker_capacity`. An oversized body on a Messages, Chat Completions, or Responses POST returns `413` with `request_bytes_exceeded` instead.
- Connection retries per target are capped by the smaller of `--max-attempts` and `1 + --retries`. The last HTTP error passes through. A final connection failure returns 502.
- The stderr JSON logs (`request`, `response_usage`) omit query strings, bodies, `Authorization`, `x-api-key`, raw task IDs, and model text.
- All state lives in process memory, with at most 4096 tasks and 4096 active duplicate digests, and it resets on restart.

## Tests

```sh
cargo test --offline --locked
```

The integration tests in `tests/gateway.rs` and `tests/clients.rs` use localhost mock upstreams. Once dependencies are available, they need no internet connection or model.

## Website

The static site lives in [`site/`](site/index.html): HTML with inline CSS and a local [language bundle](site/languages.js), without third-party scripts or fonts. The [Pages workflow](.github/workflows/pages.yml) publishes it with the logo, favicon, hero, demo, desktop screenshots and [`assets/social-preview.png`](assets/social-preview.png).

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

## FAQ

<details>
<summary><strong>Will <code>magpie-rust connect</code> break or overwrite my Claude Code, Codex, or OpenCode config? How do I restore it?</strong></summary>

No. Before editing any client config, `magpie-rust connect` writes a lossless `.magpie-rust.bak` backup alongside a `.magpie-rust.json` ownership marker (close clients first), preserving existing file permissions while keeping backups/markers owner-only. Running `magpie-rust disconnect all` restores the exact original bytes and file permissions—or deletes the file if Magpie-Rust created it from scratch. If you edited the file after connecting, Magpie-Rust warns you instead of clobbering your changes.

</details>

<details>
<summary><strong>Does OpenAI ↔ Anthropic bridging or 503 failover mix or leak my API keys?</strong></summary>

Never. Only explicitly configured `auth=passthrough` same-protocol providers pass the client `Authorization` or `x-api-key` to the matching upstream. API-key providers use their configured provider key and reject missing credentials, while cross-protocol bridges (`/bridge/v1/*`) and cross-protocol `503` failover **never** forward one provider's credentials to another provider—they require an independent `--anthropic-api-key` (`MAGPIE_RUST_ANTHROPIC_API_KEY`) or `--openai-api-key` (`MAGPIE_RUST_OPENAI_API_KEY`) supplied via CLI/env only. Keys are never written to `magpie-rust.env`, `/api/status`, or stderr logs.

</details>

<details>
<summary><strong>Does the phone circuit breaker need a cloud server or account?</strong></summary>

No. It runs strictly on your local LAN over HTTPS (`companion.py` on `:9443`) using a certificate trusted by your phone and a one-time QR code or link (24-hour `HttpOnly` session, zero provider keys on the phone). The gateway itself stays bound to `127.0.0.1:8787`, and the companion is read-only by default unless you explicitly enable `--control-dir`.

</details>

<details>
<summary><strong>Why keep a smaller scope than Magpie?</strong></summary>

The gateway can serve a configured model list and rewrite a group name to the selected upstream model.

</details>

<details>
<summary><strong>Why do local rejections return HTTP 400 instead of 429?</strong></summary>

Claude Code, Codex, and OpenCode treat `429` as a transient upstream rate limit and either retry in a loop or hide the reason. Returning `400` with `x-should-retry: false` stops the loop immediately and prints the exact flag to adjust. All CLI commands, config paths (`~/.config/magpie-rust/`), and `.magpie-rust.bak` backups use the unified `magpie-rust` naming, with automatic one-time migration for pre-v0.8.0 setups.

</details>

<details>
<summary><strong>What are the current known limitations of cross-protocol bridging and quota estimates?</strong></summary>

- Cross-protocol bridges intentionally fail closed (logged as `candidate_skipped` and exposed in `x-magpie-skipped-targets` / `x-magpie-failover-skipped`) on capabilities without a cross-protocol equivalent: audio blocks (`audio` / `input_audio`), non-equivalent server tools (`file_search`, `code_interpreter`, `computer_use_preview`, `image_generation`, `mcp`, Anthropic `computer_*` / `bash_*` / `text_editor_*`), `background: true`, `item_reference`, unknown or expired `previous_response_id` (not recorded in the local gateway session store), OpenAI server-side `file_id` references without inline data/URL, `/bridge/v1/responses/*` sub-resources, and unknown `include` options.
- OpenAI `strict: true` function schemas and `text.format` / `response_format` (`json_schema` / `json_object`) are bridged to Anthropic via normal `input_schema` plus explicit system JSON Schema constraints (rather than native constrained decoding).
- `magpie-rust quota` prioritizes real upstream usage (including SSE `message_delta.usage`, `response.completed.usage`, and auto-injected Chat `stream_options.include_usage`), records zero tokens on failed non-2xx responses without usage, and only falls back to `bytes / 4` when a 2xx upstream omits usage—explicitly flagging those rows with `estimated: true` in JSON and `EST` / `~` in the CLI table.

</details>

## Documentation

| Document | What it covers |
| --- | --- |
| [Release notes (`v0.14.22`)](docs/releases/v0.14.22.md) | Native MCP router/Hub/on-demand/pin/probe, `mcp-client` + OpenWork, Desktop Extensions, optional local Bun host, ledger checks, and upgrade/rollback steps |
| [Changelog](CHANGELOG.md) | Full version-by-version history |
| [Migration guide](docs/migration.md) | Runtime modes, scope comparison (`v0.14.11` vs `yetone/magpie v0.1.7847`), local tests, rollback steps, and CLI size check |
| [MCP routing & Hub](docs/mcp.md) | Stdio router, per-client policy, `--probe`, `pin`, [loopback Hub](docs/mcp-hub.md), and [`--on-demand`](docs/mcp-on-demand.md) |
| [MCP client binding & OpenWork](docs/mcp-client.md) | Conflict-safe `mcp-client` wiring/rollback for 6 clients (including OpenWork) and optional read-only DeskDive snippets |
| [Local Bun plugins & middleware](docs/plugin-host.md) | Opt-in Bun tool host, independent `unpack`/`update`/`rollback`, Chat middleware, [provider host](docs/plugin-provider-host.md), [worker reuse](docs/plugin-reuse-experiment.md), and [original bridge](docs/plugin-bridge.md) |
| [Desktop Extensions panel](docs/desktop-extensions.md) | Offline Extensions UI, inline confirmation, click-only connection checks, and CLI contract |
| [Architecture](docs/architecture.md) | Request flow, guardrails, bridge boundaries, and pause gate |
| [Deployment guide](docs/deployment.md) | Prebuilt binaries, Docker Compose, health checks, and isolation flags |
| [Support matrix](docs/support-matrix.md) | Verified platforms, client versions, and feature coverage |
| [Android release signing](mobile/android/SIGNING.md) | Offline APK signing, pinned certificate fingerprint, and checksum verification |
| [Security policy](SECURITY.md) | Threat model, credential boundaries, and vulnerability reporting |
| [Contributing guide](CONTRIBUTING.md) | Development workflow, coding conventions, and PR checklist |

## Contributing & Community

Contributions are welcome—whether you want to add wiring adapters for more AI coding clients, strengthen cross-protocol translation and SSE edge-case tests, or improve documentation across the 8 languages.

Before opening a pull request, run the local checks:

```sh
cargo fmt --check && cargo test --locked
```

- Start a conversation or share your setup in [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions).
- Report bugs or request features via [GitHub Issues](https://github.com/wnzai/magpie-rust/issues).
- [Report a problem](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [Suggest a feature](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [Open PRs](https://github.com/wnzai/magpie-rust/pulls)
- Read [`CONTRIBUTING.md`](CONTRIBUTING.md) for guidelines and test details.

## Related Projects & Upstream Credits

> Magpie-Rust is an independent Rust project. It is not affiliated with or endorsed by [yetone/magpie](https://github.com/yetone/magpie).

More open-source Rust & AI agent tools by [@wnzai](https://github.com/wnzai):

- **[UnRattle](https://github.com/wnzai/unrattle)** ([unrattle.online](https://unrattle.online/)) — Translate Anthropic Rattle (`.rt`) into idiomatic Rust Cargo projects in milliseconds (zero-install browser WASM + offline CLI). *(Pair with Magpie-Rust for your Rust-native AI toolchain.)*
- **[Curtain](https://github.com/wnzai/curtain)** — See and mask what computer-use agents see on your Mac screen (local audit and redaction layer for Skydive / Claude Computer Use).
- **[Parachute](https://github.com/wnzai/parachute)** — Automatically redact private text and screenshots locally before sending to AI, and scan web pages for hidden prompt injections.
- **[PortaPlug](https://github.com/wnzai/portaplug)** — Convert and run OpenAI/Codex plugins seamlessly in Claude Code, Cursor, and OpenCode.

Community · [LINUX DO](https://linux.do/)

[More tools ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

## ⭐ Star History

<a href="https://www.star-history.com/?repos=wnzai%2Fmagpie-rust&type=date&legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&theme=dark&legend=top-left" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&legend=top-left" />
    <img alt="Star History Chart for wnzai/magpie-rust" src="https://api.star-history.com/chart?repos=wnzai/magpie-rust&type=date&legend=top-left" />
  </picture>
</a>

---

<div align="center">

### **Saved you a `429` stall or a runaway agent bill? Drop a ⭐ Star!**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT Licensed · Pure Rust · Zero Telemetry · Independent project (not affiliated with yetone/magpie) · Made by <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## License

[MIT](LICENSE)
