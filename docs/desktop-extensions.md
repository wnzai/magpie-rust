# Desktop Extensions Panel / 桌面端扩展管理入口

[中文](#中文) · [English](#english) · [CLI Contract](#cli-contract) · [Verification](#verification)

## 中文

Magpie-Rust 桌面端在顶部导航提供 **扩展**（Extensions）入口，通过内置的 `magpie-rust` CLI 展示和管理本地扩展状态，无需配置网关上游即可打开。

- **已登记后端与按客户端可见性**：读取 `magpie-rust mcp list` 与离线 `magpie-rust mcp doctor`，列出后端名称、传输方式（`stdio` / `http`）、启用状态，并支持按 `Claude`、`Codex`、`OpenCode`、`Gemini`、`Cursor`、`OpenWork` 筛选可见性及按名称过滤。
- **插件信任变动**：当 CLI 支持本地插件宿主（`plugin host list --json`）时，展示插件状态（已启用、已禁用、信任已变动、源码不可用）、包名/版本、入口文件名与 SHA-256 前缀。源码变动或不可用时隐藏启用按钮，引导用户在 CLI 中核对摘要并重新信任。
- **禁用 / 启用二次确认**：所有 MCP 后端与本地插件的启用/禁用均需行内确认（`确认` / `取消`），确认前不调用写命令。启用本地插件的确认提示会明确说明插件以当前系统用户权限运行。
- **显式只发现不调用工具诊断**：仅在用户主动点击 **发现诊断** 时调用 `magpie-rust mcp doctor --probe [NAME] --json`（仅初始化并列举工具，零工具调用），展示协议版本、耗时、工具总数、按客户端可见工具数、工具固定变动（`drift`）及失败/认证类别。
- **最短上手指引**：内置按客户端切换的 3 步可复制命令（登记 MCP 后端、客户端 `mcp serve` 配置片段、CLI 核对与信任本地插件）。
- **旧 CLI 优雅降级**：若内置 CLI 尚未包含 `mcp`、`mcp doctor --probe` 或 `plugin host`，界面自动降级并提示所需能力，不报错、不崩溃。
- **安全与轻量边界**：
  - 打开或刷新扩展页保持完全离线，不自动启动 MCP 后端或执行插件，不自动授权或提权，也不在后台轮询扩展状态。
  - 后端与前端均不渲染密钥、凭据环境变量值、完整 `argv` 或本机源码绝对路径。
  - Rust Tauri 命令仅接受白名单动作与严格校验后的扩展名称，禁用 shell 拼接，杜绝参数注入与任意执行。
  - 后台检查更新、切换语言/主题或刷新时保留未提交草稿（扩展筛选词、待确认操作、设置页未保存字段与单供应商编辑器草稿）。

![Extensions panel (Chinese, light)](screenshots/app-extensions-zh-light.png)

## English

Magpie-Rust Desktop adds an **Extensions** tab backed directly by the bundled `magpie-rust` CLI. It works even before a gateway upstream is configured.

- **Registered MCP backends & per-client visibility**: Reads `magpie-rust mcp list` and offline `magpie-rust mcp doctor` to show each backend's name, transport (`stdio` / `http`), enabled state, and exact visibility across `Claude`, `Codex`, `OpenCode`, `Gemini`, `Cursor`, and `OpenWork`.
- **Local plugin trust changes**: When the bundled CLI supports `plugin host list --json`, Desktop displays each plugin's state (`enabled`, `disabled`, `changed`, `unavailable`), package/version, entry filename, and short SHA-256 prefix. Changed or unavailable plugins cannot be enabled from Desktop and direct users to inspect and re-trust in the CLI.
- **Explicit enable/disable confirmation**: Toggling any MCP backend or local plugin opens an inline confirmation bar (`Confirm` / `Cancel`) before invoking the CLI.
- **Explicit discovery-only diagnostics**: Runs `magpie-rust mcp doctor --probe [NAME] --json` only when the user clicks **Discover** or **Discovery check (all)**—never on tab open or on a timer. It performs discovery only with zero tool calls and displays negotiated protocol, latency, tool counts, per-client visibility, pin drift, and error/auth categories.
- **Shortest quick-start guide**: Three copyable CLI snippets (register an MCP backend, wire a client to `magpie-rust mcp serve --client <CLIENT>`, and inspect/trust a local plugin in the CLI).
- **Graceful degradation on older CLIs**: Missing `mcp`, `mcp doctor --probe`, or `plugin host` subcommands degrade cleanly to informative notices while keeping available offline features working.
- **Security & privacy invariants**:
  - Strictly offline snapshot: never auto-runs plugins, grants trust, elevates privileges, or polls extensions in the background.
  - Never renders secrets, bearer/API credentials, full `argv`, or host source directory paths.
  - Strict Rust-side action allow-list and identifier validation (rejecting leading `-`, shell metacharacters, and invalid names) with direct process execution and no shell.
  - Preserves user drafts (extension filter input, pending confirmation, unsaved Settings fields, and provider editor drafts) across background update checks and refreshes.

![Extensions panel (English, light)](screenshots/app-extensions-light.png)
![Extensions panel (English, dark)](screenshots/app-extensions-dark.png)

## CLI Contract

Desktop invokes the bundled `magpie-rust` binary with `MAGPIE_RUST_CONFIG` pointing to the active config file (`MAGPIE_RUST_HOME` unset) and only uses the following commands:

| Capability | CLI invocation | Source | Graceful fallback |
| --- | --- | --- | --- |
| Registered MCP list | `magpie-rust mcp list` (`name\ttransport\tstatus\tclients`) | `main` (`#92`) | Shows CLI upgrade notice when `mcp` subcommand is absent |
| Offline MCP check | `magpie-rust mcp doctor` | `main` (`#92`) | Skipped when `mcp` is absent |
| Probe capability check | `magpie-rust mcp doctor --help` (checks for `--probe`) | Offline check | Disables probe buttons cleanly on `main` without `#96` |
| Explicit discovery probe | `magpie-rust mcp doctor --probe[=NAME] --json` | `#96` (`7c2d643`) | Returns `{ supported: false, results: [] }` on older CLIs |
| MCP enable / disable | `magpie-rust mcp enable\|disable -- <NAME>` | `main` (`#92`) | Returns `extUnsupported` on older CLIs |
| Local plugin host list | `magpie-rust plugin host list --json` | `#91` (`ec0a1ca`) | Shows plugin host unavailable notice on `main` without `#91` |
| Local plugin enable / disable | `magpie-rust plugin host enable\|disable --name=<NAME> --json` | `#91` (`ec0a1ca`) | Never calls `trust`; maps changed digest to `extPluginChanged` |
| Original plugin routes | `magpie-rust plugin routes --json` | `main` (`#79`) | Omitted when empty or unsupported |

`main`'s `mcp list` TSV already provides every redacted field Desktop needs without exposing `argv` or credentials, so no changes to `src/` are required.

## Verification

Run everything in isolated temporary directories so daily user configs and real accounts are never touched:

```sh
cargo build --locked
mkdir -p app/src-tauri/binaries
cp target/debug/magpie-rust app/src-tauri/binaries/magpie-rust-$(rustc -vV | awk '/host:/ {print $2}')

# Backend unit + isolated-HOME real CLI + fixture tests & Clippy
MAGPIE_RUST_BIN="$(pwd)/target/debug/magpie-rust" \
  cargo test --manifest-path app/src-tauri/Cargo.toml --locked
cargo clippy --manifest-path app/src-tauri/Cargo.toml --locked --all-targets -- -D warnings

# Frontend Vitest, production bundle, responsive/contrast/PII audit, and screenshots
cd app
npm test
npm run build
npm run audit
MAGPIE_RUST_SHOT_FILTER=app-extensions npm run screenshots
```
