# Desktop Extensions Panel / 桌面端扩展管理入口

[中文](#中文) · [English](#english) · [CLI Contract](#cli-contract) · [Screenshots](#screenshots) · [Verification](#verification)

## 中文

Magpie-Rust 桌面端在顶部导航提供 **扩展**（Extensions）入口，通过内置的 `magpie-rust` CLI 展示和管理本地扩展状态，无需先配置网关上游即可打开。进入扩展页时，顶部隐藏网关实时状态刷新按钮，避免与本区 **刷新扩展状态** 重复。

- **已登记后端与按客户端可见性**：读取 `magpie-rust mcp list` 与离线 `magpie-rust mcp doctor`，列出后端名称、传输方式（`stdio` / `http`）、启用状态，并支持按 `Claude`、`Codex`、`OpenCode`、`Gemini`、`Cursor`、`OpenWork` 筛选可见性及按名称过滤。
- **插件信任变动**：当 CLI 支持本地插件宿主（`plugin host list --json`）时，展示插件状态（已启用、已禁用、信任已变动、源码不可用）、包名/版本、入口文件名与 SHA-256 前缀。源码变动或不可用时隐藏启用按钮，引导用户在 CLI 中核对摘要并重新信任。
- **禁用 / 启用二次确认**：所有 MCP 后端与本地插件的启用/禁用均需行内确认（`确认` / `取消`），确认前不调用写命令。启用本地插件的确认提示会明确说明插件以当前系统用户权限运行。
- **显式检查连接（只读工具列表，不调用工具、不自动授权）**：仅在用户主动点击 **检查连接** 或 **检查连接（全部）** 时调用 `magpie-rust mcp doctor --probe [NAME] --json`。操作会启动已批准服务并读取工具列表，但**不调用任何工具、不自动授权**；结果展示协议版本、耗时、工具总数、按客户端可见工具数、工具固定变动（`drift`）及认证/失败原因。
- **可落地的最短上手指引**：
  1. 登记 MCP 后端（`magpie-rust mcp add ...`），明确提示替换为自己审阅后的绝对路径。
  2. 优先展示按客户端切换的 `magpie-rust mcp-client preview/connect --project DIR` 命令与客户端有效范围说明：
     - **Claude**：`--project` 写入 `.mcp.json`（在 Claude Code 中保持待批准）；全局范围需显式 `--global`（`~/.claude.json`）。
     - **OpenWork**：仅支持 `--project /abs/path/to/workspace`（编辑工作区 `opencode.jsonc` 扁平 `mcp` 映射，不支持 `--home` / `--global`），修改后需在 OpenWork 重载引擎。
     - **Codex / OpenCode / Gemini / Cursor**：明确各自项目文件与 `--global` 路径（例如 Codex 使用 `.codex/config.toml` TOML 格式，而非通用 JSON）。
     - 若离线检测未发现 `mcp-client` 子命令，自动提示 CLI 前提并展示对应客户端原生格式的手动配置片段。
  3. 完整本地插件接入路径（桌面端不自动执行，需在 CLI 代换路径和摘要后逐步执行）：`plugin host inspect` → 审阅并 `plugin host trust` → 显式 `plugin host enable` → 使用同一二进制绝对路径 `mcp add --client <CLIENT> -- /abs/path/to/magpie-rust plugin host mcp --name <NAME>`。
- **旧 CLI 优雅降级**：离线检测 `mcp`、`mcp doctor --probe`、`mcp-client` 与 `plugin host` 是否存在，缺失时平滑降级并给出明确前提，不报错、不崩溃。
- **安全与轻量边界**：
  - 打开或刷新扩展页保持完全离线，不自动启动 MCP 后端或执行插件，不自动授权或提权，也不在后台轮询扩展状态。
  - 后端与前端均不渲染密钥、凭据环境变量值、完整 `argv` 或本机源码绝对路径。
  - Rust Tauri 命令仅接受白名单动作与严格校验后的扩展名称，禁用 shell 拼接，杜绝参数注入与任意执行。
  - 后台检查更新、切换语言/主题或刷新时保留未提交草稿（扩展筛选词、待确认操作、设置页未保存字段与单供应商编辑器草稿）。

## English

Magpie-Rust Desktop adds an **Extensions** tab backed directly by the bundled `magpie-rust` CLI. It works even before a gateway upstream is configured, and hides the top-bar gateway telemetry refresh button while active so **Refresh extensions** is never duplicated.

- **Registered MCP backends & per-client visibility**: Reads `magpie-rust mcp list` and offline `magpie-rust mcp doctor` to show each backend's name, transport (`stdio` / `http`), enabled state, and exact visibility across `Claude`, `Codex`, `OpenCode`, `Gemini`, `Cursor`, and `OpenWork`.
- **Local plugin trust changes**: When the bundled CLI supports `plugin host list --json`, Desktop displays each plugin's state (`enabled`, `disabled`, `changed`, `unavailable`), package/version, entry filename, and short SHA-256 prefix. Changed or unavailable plugins cannot be enabled from Desktop and direct users to inspect and re-trust in the CLI.
- **Explicit enable/disable confirmation**: Toggling any MCP backend or local plugin opens an inline confirmation bar (`Confirm` / `Cancel`) before invoking the CLI.
- **Explicit connection check (starts approved servers to read tool lists only)**: Runs `magpie-rust mcp doctor --probe [NAME] --json` only when the user clicks **Check connection** or **Check connections (all)**—never on tab open or on a timer. It starts approved servers solely to read tool lists, with **no tool calls and no auto-approval**, displaying negotiated protocol, latency, tool counts, per-client visibility, pin drift, and auth/error categories.
- **Actionable quick-start CLI guide**:
  1. Register an MCP backend (`magpie-rust mcp add ...`), reminding users to replace placeholder paths.
  2. Prioritize copyable `magpie-rust mcp-client preview/connect --project DIR` commands with per-client scope guidance (`Claude` `.mcp.json` Pending approval vs `--global ~/.claude.json`; `OpenWork` requires `--project /abs/path/to/workspace` with flat `mcp` map and does not support `--home`/`--global`; `Codex` uses `.codex/config.toml`; `OpenCode` v2 `mcp.servers`; `Gemini` omits `trust`; `Cursor` `.cursor/mcp.json`). When `mcp-client` is not detected in the CLI, Desktop states the prerequisite and displays the exact native manual config format for the selected client (e.g., TOML for Codex, flat `mcp` for OpenWork).
  3. Complete local plugin workflow (`plugin host inspect` → review & `plugin host trust` → explicit `plugin host enable` → `mcp add --client <CLIENT> -- /abs/path/to/magpie-rust plugin host mcp --name <NAME>`), clearly stating to substitute reviewed paths and digest and never auto-executing.
- **Graceful degradation on older CLIs**: Offline checks detect `mcp`, `mcp doctor --probe`, `mcp-client`, and `plugin host`; missing capabilities degrade cleanly to informative notices.
- **Security & privacy invariants**:
  - Strictly offline snapshot: never auto-runs plugins, grants trust, elevates privileges, or polls extensions in the background.
  - Never renders secrets, bearer/API credentials, full `argv`, or host source directory paths.
  - Strict Rust-side action allow-list and identifier validation (rejecting leading `-`, shell metacharacters, and invalid names) with direct process execution and no shell.
  - Preserves user drafts (extension filter input, pending confirmation, unsaved Settings fields, and provider editor drafts) across background update checks and refreshes.

## CLI Contract

Desktop invokes the bundled `magpie-rust` binary with `MAGPIE_RUST_CONFIG` pointing to the active config file (`MAGPIE_RUST_HOME` unset) and only uses the following commands:

| Capability | CLI invocation | Source | Graceful fallback |
| --- | --- | --- | --- |
| Registered MCP list | `magpie-rust mcp list` (`name\ttransport\tstatus\tclients`) | `main` (`#92`) | Shows CLI upgrade notice when `mcp` subcommand is absent |
| Offline MCP check | `magpie-rust mcp doctor` | `main` (`#92`) | Skipped when `mcp` is absent |
| Probe capability check | `magpie-rust mcp doctor --help` (checks `--probe`) | Offline check | Disables live check buttons cleanly on `main` without `#96` |
| Client-binding check | `magpie-rust mcp-client --help` (checks `preview` & `connect`) | Offline check | Shows prerequisite notice + client-native manual config when `#94` is absent |
| Explicit connection check | `magpie-rust mcp doctor --probe[=NAME] --json` | `#96` (`7c2d643`) | Returns `{ supported: false, results: [] }` on older CLIs |
| MCP enable / disable | `magpie-rust mcp enable\|disable -- <NAME>` | `main` (`#92`) | Returns `extUnsupported` on older CLIs |
| Local plugin host list | `magpie-rust plugin host list --json` | `#91` (`ec0a1ca`) | Shows plugin host unavailable notice on `main` without `#91` |
| Local plugin enable / disable | `magpie-rust plugin host enable\|disable --name=<NAME> --json` | `#91` (`ec0a1ca`) | Never calls `trust`; maps changed digest to `extPluginChanged` |
| Original plugin routes | `magpie-rust plugin routes --json` | `main` (`#79`) | Omitted when empty or unsupported |

`main`'s `mcp list` TSV already provides every redacted field Desktop needs without exposing `argv` or credentials, so no changes to `src/` are required.

## Screenshots

> [!NOTE]
> 以下截图均由隔离环境中的**合成示例数据**（`app/tests/mock-status.js`）渲染生成，不包含任何真实账号、密钥、本机路径或外部网络数据。
> All screenshots below are rendered from **synthetic sample data** (`app/tests/mock-status.js`) in an isolated headless environment; no real accounts, keys, host paths, or network services are used.

- **中文亮色（示例数据：已登记后端、本地插件信任变动与完整上手指引）**
  ![Extensions panel in Chinese light mode (sample data)](screenshots/app-extensions-zh-light.png)
- **空状态首次接入（示例数据：尚未配置网关上游且 0 个扩展时的首次上手引导）**
  ![Extensions panel empty first-run onboarding state (sample data)](screenshots/app-extensions-empty-light.png)
- **旧版 CLI 优雅降级（示例数据：无 `mcp` / `mcp-client` / `plugin host` 时提示前提并展示 Codex 原生 TOML 手动配置）**
  ![Extensions panel legacy CLI graceful degradation with Codex TOML fallback (sample data)](screenshots/app-extensions-legacy-light.png)
- **失败恢复与行内确认（示例数据：认证/缺失可执行文件连接检查失败、插件源码变动与不可用、禁用二次确认）**
  ![Extensions panel failure recovery and inline confirmation (sample data)](screenshots/app-extensions-recovery-light.png)
- **英文亮色与暗色（示例数据）**
  ![Extensions panel in English light mode (sample data)](screenshots/app-extensions-light.png)
  ![Extensions panel in English dark mode (sample data)](screenshots/app-extensions-dark.png)
- **小屏窄视口 390×844（示例数据）**
  ![Extensions panel mobile 390px layout (sample data)](screenshots/app-extensions-mobile-light.png)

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
