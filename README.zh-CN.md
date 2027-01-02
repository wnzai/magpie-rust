<div align="center">

[English](README.md) · **简体中文** · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Español](README.es.md) · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-CN">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**给 AI 编程助手系上 Rust 安全带。**

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-CN#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · 给 AI 编程助手系上 Rust 安全带。 429 → 200 · MCP" />
</picture>
</a>

### **凌晨 2 点，Claude Code 撞上 `429`，另一个 Agent 还在死循环。**

订阅优先，API Key 兜底。Magpie-Rust 能在限流时尝试备用模型，给单个任务设请求上限，还能让你用手机暂停新请求。

**CLI** `7.78 MiB` · **空闲内存**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>本地实测 · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ 模拟一次 429](https://wnzai.github.io/magpie-rust/?lang=zh-CN#live-demo)** · **[🌐 官网](https://wnzai.github.io/magpie-rust/?lang=zh-CN)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk)**

**[用 Calc 试跑 MCP](docs/calc-quickstart.md) · [首次使用与系统拦截说明](docs/first-run.md#中文)**<br>
macOS 未公证，Windows 未签名。受管设备可能禁止运行。

```sh
brew trust wnzai/tap &&
  brew install \
    wnzai/tap/magpie-rust
```

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- v0.14.23
```

```sh
magpie-rust setup
magpie-rust quota
```

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-CN#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Magpie-Rust 交互舞台（模拟）：Agent 绑定 provider/model、路由组 429 自动切换、Profile 切换、配额条、死循环拦截与手机 PAUSE 熔断键。" />
</picture>
</a>


<p>官网交互舞台的模拟演示（不连接本机，无真实付费调用）— <a href="https://wnzai.github.io/magpie-rust/?lang=zh-CN#live-demo">点击在浏览器中亲自体验「模拟 429 换号」与「手机 PAUSE 急停」 ↗</a></p>

<p>Magpie-Rust 是独立的 Rust 项目，与 <a href="https://github.com/yetone/magpie">yetone/magpie</a> 无官方隶属关系，也未获其背书。</p>

</div>

### 为什么选 Magpie-Rust

为 Claude Code、Codex、OpenCode 和 Gemini CLI 配置 API Key、本地模型或支持的 OAuth 账号。

| 你遇到的问题 | 🦀 **Magpie-Rust** | 试一试 |
| :--- | :--- | :--- |
| **只改一家供应商** | 单独更新一家，其他供应商的配置保持原样。 | [`provider update`](docs/provider-edit.md) |
| **插件能否沿用** | OpenCode 工具可用 Bun 运行。兼容插件可在本机登录，完整 JS 钩子仍需原版。 | [`plugin host inspect`](docs/plugin-host.md) |
| **六种 MCP 客户端** | 先预览项目配置，确认后再接入。 | [`mcp-client preview`](docs/mcp-client.md) |
| **订阅限流了** | 把支持的订阅账号放在故障转移组首位，API Key 放在后面兜底。切到付费服务可能产生费用。 | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=zh-CN#live-demo) |
| **同一步反复跑** | 拦截短时间内的重复请求。带上 `X-Magpie-Task-Id`，还能限制整个任务的请求次数和输入字节数。 | [X-Magpie-Task-Id](docs/architecture.md) |
| **人已经离开电脑** | 用同一局域网内配对的手机暂停新请求。已经发出的请求仍可完成。 | [Android](mobile/android/SIGNING.md) |

主服务返回 HTTP 429 时，路由组可尝试备用服务。默认情况下，收到 503 的 POST 请求不会重发给另一家服务。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agent → 127.0.0.1:8787 上的 magpie-rust → Provider 池（429 自动切换路由组、OpenAI ↔ Anthropic 桥接、手机熔断）。" width="960" />
</picture>

## MCP 与本地插件 · v0.14.11

六种客户端可直接接入 MCP，无需 Bun。想运行审阅过的工具插件、Chat 提供商或中间件，再单独安装 Bun。

**[→ 从下载 Calc 到在 Claude Code 或 OpenWork 里调用](docs/calc-quickstart.md)**

[MCP 路由](docs/mcp.md) · [客户端接入](docs/mcp-client.md) · [共享与隔离](docs/mcp-hub.md) · [本地插件](docs/plugin-host.md) · [桌面扩展](docs/desktop-extensions.md)

<details>
<summary><strong>展开 OpenWork 接入与 Calc 插件示例</strong></summary>

- **给客户端接入 MCP。** 在桌面端「扩展」页查看和管理服务，或用 CLI 接入 OpenWork、OpenCode、Claude Code、Codex、Gemini CLI 和 Cursor。下面的示例会启动你指定的服务以获取工具列表，再预览 OpenWork 的配置变更。请先将路径替换为可信服务和自己的工作区。
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP 路由](docs/mcp.md#中文) · [回环 Hub](docs/mcp-hub.md) · [按需发现](docs/mcp-on-demand.md) · [客户端接线与 OpenWork](docs/mcp-client.md) · [桌面端扩展](docs/desktop-extensions.md#中文)
- **运行已有的工具插件。** 例如，为本地 Calc 插件单独安装 Bun，检查源码和依赖后，把 `REVIEWED_DIGEST` 换成审阅过的 SHA-256。插件以当前用户权限运行。普通网关和 MCP 路由无需 Bun。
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
  [本地 Bun 中间件](docs/plugin-host.zh-CN.md) · [本地 Bun 插件宿主](docs/plugin-host.md) · [提供商宿主](docs/plugin-provider-host.md) · [Worker 复用](docs/plugin-reuse-experiment.md)
- **保留需要原版环境的插件。** 依赖宿主不支持的登录流程、完整 JS 钩子、GUI 插件页面或 Library 同步时，请继续运行原版 Magpie。兼容的 Chat 模型可通过[本机桥接](docs/plugin-bridge.md#中文)接入。

</details>

升级前请阅读 [v0.14.23 发布说明](docs/releases/v0.14.23.md)，了解备份、用量核对和回退步骤。

升级后，如果旧版网关仍在运行，status、doctor 和 up 会提示版本不匹配。用 `magpie-rust down && magpie-rust up` 重启。Homebrew 7 安装前先执行 `brew trust wnzai/tap`。

### 哪些功能能迁移？

下表对照 Magpie-Rust v0.14.11 与 yetone/magpie v0.1.7847。Magpie-Rust 提供纯 Rust MCP 路由/Hub、含 OpenWork 的 `mcp-client` 接线、桌面端扩展入口，以及可选本机 Bun 工具/Chat 提供商/Chat 中间件宿主；宿主不支持的登录流程、完整 JS/`magpie.hooks`、GUI 页面、Library 同步和意图路由仍需保留 Magpie。

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [对照来源](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [测试依据](docs/migration.md)

| 功能 | 支持程度 | 迁移建议 |
| --- | --- | --- |
| API Key 与模型 | 对齐 | 可导入支持的 Anthropic Messages、OpenAI Chat 和 Responses 提供商、密钥池、模型列表和 `quotaGroups`。检查跳过的条目。在桌面端或用 `provider update` 单独编辑一个供应商。 [↗](docs/provider-edit.md) |
| 客户端配置 | 部分 | HTTP 网关支持 Claude Code、Codex、OpenCode、Gemini CLI；`mcp-client` 支持 6 类客户端（`openwork`、`opencode`、`claude`、`codex`、`gemini`、`cursor`）防冲突 MCP 接线且不写自动审批。Pi 等其他集成继续使用 Magpie。 [↗](docs/mcp-client.md) |
| 分组路由 | 部分 | 手动重建单层组。`order` 对应 `failover`，`rotate` 对应 `round-robin`。核对 `usage` 和 `pace` 配置。缺少 `smart`、嵌套组和意图分类器。 |
| OAuth 与订阅 | 部分 | 可导入 Codex、Claude 或 Gemini 凭据。核对模型和协议。Copilot 继续使用 Magpie。 |
| 提供商插件 | 部分 | 本机 Bun 宿主支持 API Key。兼容插件先用 `plugin host login` 登录，再用 `plugin host serve --oauth` 加载已保存的会话并启动服务。v0.14.13 macOS arm64 单独复验了以下原包的模拟授权：`doubao-work`、`kimi-work`、`workbuddy`。 [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md#中文) |
| 网关中间件 | 部分 | 原生 `block-patterns` 规则、离线 `cases.json` 检查（`check-middleware`）及前台按需开启的 Bun `serve --middleware`（仅回环直连 `POST /v1/chat/completions` 纯文本 `request`/`response`/`both`/`event`）。`moejs` 完整钩子、工具参数改写、其他协议和 `magpie.hooks` 仍需原版 Magpie。 [↗](docs/block-patterns.md) · [↗](docs/plugin-host.zh-CN.md) |
| 插件工具与扩展 | 部分 | 可选本机 Bun `plugin host mcp` 经 MCP stdio 运行已审阅的 OpenCode 工具插件，支持 SHA-256 审批及 `unpack`/`update`/`rollback` 独立切版回退。`skills:read` 只能通过 `plugin host skills --help` 明确授权；内置 Agent 适配器和离线页面取决于包与平台。没有共享 JS 会话或运行时扩展。先运行 `magpie-rust plugin check --help` (main)，检查结果只代表审阅发现，不能证明插件一定可执行。 [↗](docs/plugin-host.md) |
| 客户端插件 | 缺失 | 不提供 Library 的 Claude 插件或 Pi 包同步。客户端扩展需单独管理。 |
| MCP 与资源库 | 部分 | 原生 Rust `mcp serve` stdio 路由、可选回环 `mcp hub`、`--on-demand`、`mcp doctor --probe`、`mcp pin`、6 客户端 `mcp-client`（含 OpenWork）及桌面端扩展面板。不含 MCP OAuth、SSE 传输、远程/局域网 MCP 共享或 Library/共享技能同步。 [↗](docs/mcp.md#中文) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| 共享与同步 | 部分 | 局域网调用方密钥支持每日 token 和每月美元额度（`mcp hub` 仅限本机回环）。远程配置及 WebDAV 或 S3 同步请保留 Magpie。 |

### 首次导入动态 Codex 订阅

普通 `import-magpie` 继续离线运行。若原版 Magpie 登录没有静态 `models`，可以显式选择模型，向官方实时目录核对。请直接使用原目录的 `logins.json`，保留相邻配置供检查。

```sh
magpie-rust import-magpie --logins ~/.config/magpie/logins.json --codex-models MODEL --dry-run --json
magpie-rust import-magpie --logins ~/.config/magpie/logins.json --codex-models MODEL --apply REVISION
magpie-rust import-magpie --undo RECEIPT
```

将 `MODEL` 换成准确的模型 ID，多个用逗号分隔。预览和应用各向官方目录发送一次访问令牌和工作区 ID。应用时填入预览返回的 `revision`，源登录、配置库和目录响应均须保持一致。只保存所选可见模型及可识别的声明能力。离线撤销使用应用返回的 `receipt`，配置库有任何后续改动都会拒绝撤销。已有配置文件会逐字节恢复。若导入前没有配置文件，撤销后会留下空的 JSON 对象。

该模式仅支持一个明确启用的 Codex 登录，要求工作区、成员、邮箱一致，官方客户端令牌有效，同目录的提供商列表为空或不存在。设置中允许外观、语言偏好及空的模型筛选项。Go 标准工作区展示名（如 `邮箱 · Team`）须与令牌声明一致。有计划限制的模型须精确匹配访问令牌中的计划。要求专用执行环境、编排器或审核策略的模型无法导入。遇到未知限制、改名身份、已有 Codex 账号或别名冲突会拒绝导入。不支持重定向、自定义端点、刷新、覆盖或部分导入。仅保存核验过的访问令牌，到期即失效。

### 先试一个客户端

关闭 Claude Code。预览导入结果并检查警告。备份现有配置库后，导入支持的提供商，用自己的模型 ID 建组。导入时也可能复制支持的登录凭据，可用 `--no-logins` 跳过。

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

断开连接会恢复备份的客户端配置。先合并连接后所做的修改。已导入的配置库会保留。

```sh
magpie-rust disconnect claude
```

仅当网关由本次操作启动且没有其他客户端使用时，才运行 `magpie-rust down`。

> 用 `magpie-rust auth import codex` 导入已登录的 CLI 凭据（也支持 `claude` 或 `gemini`）。导入的令牌保存在 `~/.config/magpie-rust/magpie.json`（Unix 权限 0600），可用 `magpie-rust auth status` 查看状态。示例 `magpie-rust codex codex-oauth/gpt-5.6-luna`，请按账号可用模型选择。已有自定义 Codex 提供商时用 `codex --profile magpie-rust` 启动。若已使用旧版内嵌配置，先执行 `magpie-rust disconnect codex` 再重新绑定。

<details>
<summary><strong>试试模拟器，或在本机跑一次验证</strong></summary>

### 试发一次请求 · 真实网关，模拟上游

测试中，`POST /v1/messages` 指定模型 `group/safe-g`，网关先发给 `p1/m1`。遇到 429，`p2/m2` 返回 200 和 `x-magpie-provider: p2`。遇到 503，客户端收到 503，备用服务收到零次请求。切到付费服务可能产生费用。

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>其他安装方式与三家服务的配置示例</strong></summary>

### 一行命令安装

Windows x64 可下载 CLI ZIP 或桌面端 MSI，安装前请核对校验值。

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- v0.14.23
```

```sh
# 添加账号（密钥只放在环境变量里）
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# 跨套餐建一个故障转移组
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# 绑定 Agent，再保存成场景
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# 启动、自检、查看用量台账
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

支持 macOS arm64 / x86_64 · Linux x86_64。脚本先校验 `.sha256`，再把 `magpie-rust` 安装到 `~/.local/bin`（若不在 `PATH` 中，执行 `export PATH="$HOME/.local/bin:$PATH"`）。Windows 请在 Releases 下载 `.zip`。

</details>

[发布说明](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.23) · [开放的 Issue](https://github.com/wnzai/magpie-rust/issues) · [开放的 PR](https://github.com/wnzai/magpie-rust/pulls) · [参与贡献](CONTRIBUTING.md) · **[⭐ 点个 Star](https://github.com/wnzai/magpie-rust)**

### 🤖 或者，让 AI Agent 替你装

> 从 github.com/wnzai/magpie-rust 安装 magpie-rust（用 `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` 或带 checksum 校验的安装脚本），用 `magpie-rust provider add` 添加我的 Provider，创建一个故障转移组，用 `magpie-rust claude group/<name>` 绑定我的 Agent，运行 `magpie-rust up` 和 `magpie-rust doctor`，最后在不产生付费请求的前提下展示 `magpie-rust quota`。

### 下载（v0.14.23）

| macOS | Windows | Linux | Android 熔断端 |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/SHA256SUMS.txt) |

> [!IMPORTANT]
> **macOS 桌面安装** · 在 macOS 上，先对照同版本的 `SHA256SUMS.txt` 核对 DMG 的 SHA-256。DMG 未签名。挂载后，对其中的 `.app` 运行 `codesign --verify --deep --strict`。应用和两个可执行文件仅有 ad-hoc 临时签名，未用 Apple Developer ID 签名，也未经 Apple 公证。临时签名不能证明开发者身份，也不能保证 Gatekeeper 放行。
>
> 脚本在挂载前对照 `SHA256SUMS.txt` 核对 DMG，并保留已有配置。参阅 [macOS 校验步骤](docs/deployment.md#macos-desktop-dmg) 和 [首次使用与系统拦截说明](docs/first-run.md#中文)。
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- --desktop v0.14.23
> ```

> [!TIP]
> **各端检查更新与升级：** CLI 运行 `magpie-rust update`，桌面端打开 **设置 → 版本更新**，Android 熔断端点击 **Check for updates**。仅提醒稳定版、24 小时限频、3 秒超时离线不阻塞、不上传任何用户数据、绝不静默安装，升级保留全部配置。可通过 `magpie-rust update --auto off`、`MAGPIE_RUST_NO_UPDATE_CHECK=1` 或 GUI 开关随时关闭。老版本（`v0.9.2` 及以前）首次升级步骤见 [deployment.md](docs/deployment.md#upgrading-from-v092-or-earlier-first-time-upgrade)。

> [!NOTE]
> 官网交互演示、GIF 和桌面端截图均使用模拟/mock 数据，不会访问你的本机或发起真实付费请求。如需用真实网关对本机 mock 上游实测，见 [本地实测](docs/migration.md#try-it-locally)。

## 隐私脱敏、局域网共享与 `pace` 路由

### 内存级隐私脱敏

```sh
magpie-rust privacy on
```

请求发出前自动将 API Key、私钥、token、邮箱、通过校验的卡号/证件号替换为稳定占位符（如 `{{API_KEY_xxxx}}`，避免破坏 prompt 缓存），在 JSON、SSE 流式及跨协议工具调用响应中原样还原。原始值只存在进程内存中、绝不落盘，`magpie-rust quota` / `status` 显示本次会话脱敏次数。

### 局域网共享与每调用方限额

关闭共享且只监听回环时，代理只接受 `localhost`、`127.0.0.1`、`[::1]`（可带端口）作为 Host。命令行客户端可省略 Origin。默认接受这三个主机的 HTTP(S) 来源，以及 `tauri://localhost`、`http://tauri.localhost`、`https://tauri.localhost`。其他来源（含 `null`）或标有 `Sec-Fetch-Site: cross-site` 的请求在转发前返回 403，纯文本请求也一样。

如需信任其他桌面客户端，在 `magpie-rust.env` 中设置 `MAGPIE_RUST_PROXY_ORIGINS=app://editor,app://viewer` 后重启，也可多次传入 `serve --proxy-origin app://editor`。仅填写你控制的完整来源，这些来源可在本机免调用方密钥消耗模型额度。此设置不会开启 CORS，也不会跳过跨站或 Host 检查。开启共享或监听非回环地址后改用下述调用方密钥规则，建议加上 `--require-key-local` 保护本地请求。

```sh
magpie-rust share on --listen 0.0.0.0:8787
magpie-rust key add teammate --daily-tokens 200000 --monthly-usd 20 --models group/opus-pool
magpie-rust key list && magpie-rust quota
```

- **默认关闭：** 默认只监听 `127.0.0.1:8787`；运行 `share on` 后才会监听局域网并打印本机局域网访问地址。
- **调用方 Key 与限额：** `key add` 只在生成时显示一次明文 `mgp_...` Key，落盘仅存 SHA-256 哈希，校验采用常数时间比较且绝不写进日志。开启共享后，局域网无 Key 或错误 Key 一律返回 `401`（本机 `127.0.0.1` 默认免 Key，加 `--require-key-local` 可强制本机也校验）；超出日 token 或月费用限额返回 `429`，并在响应体写明 `limit_name`、重置时间 `reset_at` 与 `Retry-After`。`magpie-rust quota`（含 `--json`）同步新增按调用方汇总。
- **状态接口与手机急停鉴权边界：** 局域网监听时，`/api/status` 同样校验调用方 Key（加 `--require-key-local` 时本机亦校验），且绝不输出任何 Key 或哈希。手机急停继续沿用独立的局域网 HTTPS 配对机制（`companion.py` 监听 `:9443`，一次性二维码/链接换取 24 小时 `HttpOnly` 会话，手机端不存任何上游 Key）。

### `pace` 与 `usage` 路由的区别

- **`usage`**（`routing=usage`）：直接按台账中**累计已用 token 最少**的账号优先，适合各账号额度相同或没有重置周期的场景。
- **`pace`**（`routing=pace`）：按每个账号的 **`剩余额度 / 距离下次重置的秒数`** 从高到低排序（读取 provider 的 `--quota-limit`、`--quota-reset daily|weekly|monthly` 以及台账当前周期已用量）。剩余越多、越快重置的账号优先消耗，避免临近重置时白白浪费额度：

```sh
magpie-rust provider add plan-a --api-key-env PLAN_A_KEY --quota-limit 500000 --quota-reset daily
magpie-rust provider add plan-b --api-key-env PLAN_B_KEY --quota-limit 2000000 --quota-reset monthly
magpie-rust group add paced-pool models=plan-a/claude-opus-5-5,plan-b/claude-opus-5-5 routing=pace
```

## 接入客户端与恢复原配置

网关可提供已配置的模型列表，并将组名改写为选中的上游模型。

桌面端和 CLI 共用接线逻辑。先关闭客户端。接入时逐文件备份到 `.magpie-rust.bak` 并写入 `.magpie-rust.json` 标记。断开时原样还原或删除本次新建的文件。若文件被另行修改，需先手动合并。`magpie-rust doctor` 默认输出人可读检查清单（加 `--json` 保留机器格式），检查端口、TCP 延迟和接入状态。用 `--home DIR` 或 `MAGPIE_RUST_HOME` 隔离环境。

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | 环境变量 | API |
| --- | --- | --- |
| `--home` | `MAGPIE_RUST_HOME` | 隔离网关与客户端配置目录 |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | 仅用于转发至 Anthropic 的独立凭据（仅限 CLI/环境变量，不写入配置文件） |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | 仅用于转发至 OpenAI 的独立凭据（仅限 CLI/环境变量，不写入配置文件） |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | 允许携带非空 `Idempotency-Key` 的 POST 请求在 5xx/超时故障时安全切换 |
| `--failover-on-5xx` | `MAGPIE_RUST_FAILOVER_ON_5XX` | 显式允许路由组在无幂等键时对 5xx/超时执行 POST 故障转移（用户自行承担潜在重复计费风险） |

`POST /v1/messages/count_tokens` 返回本地估算，例如 `{"input_tokens":2,"estimated":true}`。请提供模型名和非空的 Anthropic 消息列表，调用密钥须允许请求中的模型名。网关将系统和消息文本、工具名称、描述、紧凑 JSON 格式的工具模式和参数、工具结果文本的 UTF-8 字节数相加，除以 4 后向下取整。短输入可能返回零。图片、文档及不支持的内容块返回 400。估算忽略协议开销，可能与供应商分词结果不同。该接口不生成内容、不访问供应商、不计费。

路由组（`group/<name>`）仅按路径匹配（同协议原样透传 `?beta=true` 等查询串），默认**在以下情况**自动切换：TCP 连接失败、HTTP `429` 限流、以及 `402`/`422` 明确额度耗尽。对于 `500`/`502`/`503`/`504` 或读超时等无法确认是否已处理的错误，默认**绝不自动重放 POST**（原样返回 5xx 并附带 `x-magpie-failover-skipped` 响应头与 `failover_blocked` 日志）；需要 5xx 切换时可配合 `--shared-idempotency` + 非空 `Idempotency-Key`，或显式开启 `--failover-on-5xx`。流开始后或 HTTP 200 空回复绝不切换。**只配置可信地址。同协议目标会收到原始请求体和 Authorization 或 x-api-key；跨协议桥接与切换绝不会把一家厂商的凭据转发给另一家厂商。无遥测。**

### 跨协议桥接与安全故障转移

标准同协议路径（`/v1/messages`、`/v1/chat/completions`、`/v1/responses`、`/v1/responses/*`）默认原样透传（含查询串）给对应协议的上游，完整保留各厂商原生能力（包括 `previous_response_id`、`store`、`reasoning`、内置工具等）。

需要协议转换或跨协议故障转移时：

- **跨协议桥接（实测兼容真实 Claude Code 与 Codex CLI 0.179.0 请求体，支持 JSON 与 SSE）：**
  - `POST /bridge/v1/messages`（及路由组 `/v1/messages` → OpenAI Chat 或 OpenAI Responses）：支持字符串与数组型 `system`、Anthropic `image`（base64/URL）↔ `image_url`/`input_image`、`document`（PDF base64/URL）↔ `file`/`input_file`、`web_search_20250305` ↔ `web_search_options`/`web_search_preview`、`thinking` / `output_config.effort` ↔ `reasoning_effort` / `reasoning`（并反向将 Chat `reasoning_content` / Responses `reasoning` 摘要转为 Anthropic `thinking` 块），以及并行 `tool_use` 与字符串/数组 `tool_result`。
  - `POST /bridge/v1/chat/completions`（及路由组 `/v1/chat/completions` → Anthropic）：文本、`image_url`（base64/URL）、PDF `file`、`web_search_options`/`web_search_preview` → `web_search_20250305`、`strict: true` 工具模式与 `response_format`（`json_schema`/`json_object`）降级为 `input_schema` + system 约束、并行工具调用、连续 `tool` 结果合并为 `tool_result`，以及 `reasoning_effort` ↔ `thinking` / `reasoning_content`。
  - `POST /bridge/v1/responses`（及路由组 `/v1/responses` → Anthropic）：文本、`input_image`、PDF `input_file`、`instructions`/前置 `developer`/`system`、`function` 工具（含 `strict: true`）、`text.format`（`json_schema`/`json_object`）、`web_search`/`web_search_preview` → `web_search_20250305`、并行 `function_call`/`function_call_output`、`reasoning.effort` ↔ Anthropic `thinking` → Responses `reasoning` 摘要条目（JSON 与 SSE）、网关本地会话存储（`previous_response_id`、`store: true`、`conversation`，支持 TTL、LRU 上限与可选 `--persist-sessions` 落盘，跨协议时自动展开历史为完整 `messages`），并完整输出 `response.created` → `response.completed`/`response.incomplete` SSE 生命周期。
- **无法转换时明确拒绝与可见诊断（绝不静默吞掉）：** `/bridge/v1/responses/*` 子资源路径（检索/删除/取消/input_items）、`background: true`、`item_reference`、本地会话库中不存在或已过期的 `previous_response_id`、无对等的服务端工具（`file_search`、`code_interpreter`、`computer_use_preview`、`image_generation`、`mcp`、Anthropic `computer_*`/`bash_*`）、音频块（`audio`/`input_audio`）、无内联数据的 OpenAI 服务端 `file_id` 与未知 `include` 项保持 fail-closed（`400` + `x-should-retry: false`）。当路由组内备援被跳过时，会记录 `candidate_skipped` 日志并在响应头返回 `x-magpie-skipped-targets` 与 `x-magpie-failover-skipped` 说明原因。
- **跨厂商凭据隔离：** `/bridge/v1/chat/completions` 和 `/bridge/v1/responses` 绝不把 OpenAI 的 `Authorization: Bearer` 发往 Anthropic；必须配置 `--anthropic-api-key`（`MAGPIE_RUST_ANTHROPIC_API_KEY`）或显式提供 `x-api-key`，否则返回 `401`。独立密钥不会写入 `magpie-rust.env`，也不会出现在 `/api/status` 或 stderr 日志中。
- **5xx 幂等保护：** 遇到 `503` 等模糊 5xx 错误时，POST 切换仅在启用 `--shared-idempotency` + 非空 `Idempotency-Key`（或路由组显式开启 `--failover-on-5xx`）时触发。包含有状态或不可转换字段的请求绝不会静默丢弃备援，而是通过日志与响应头明确告知跳过原因。

```sh
# 示例：OpenAI 为主，故障时安全跨协议切换到 Anthropic（独立凭据 + 显式幂等）
MAGPIE_RUST_ANTHROPIC_API_KEY="$ANTHROPIC_API_KEY" \
magpie-rust serve \
  --upstream https://api.openai.com \
  --openai-upstream https://api.openai.com \
  --anthropic-upstream https://api.anthropic.com \
  --shared-idempotency
```

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md) · [v0.14.23 发布说明](docs/releases/v0.14.23.md)

另外还返回账号池字段：`providers`（名称、协议、模型、优先级、`enabled`、`api_key_source`，不含密钥本身）、`groups`（策略与有序 `provider/model` 目标）、`profiles` 与 `active_profile`、`agent_routes`（Agent → `provider/model` 或 `group/name`）、`gate`（手机熔断状态）以及 `usage_ledger`（按 Provider / 路由组 / Agent 统计的请求数、429/503 次数、故障转移与 Token）。`/api/status` 作为别名保留。



> Magpie-Rust 统计的是**请求体字节数**，以及上游主动报告的模型 token。这些都是用于护栏的用量估算，不是真实账单，也不代表费用。

重启清空内存，最多 4096 个任务和 4096 个活跃摘要。无内置鉴权或负载均衡。

<a id="start"></a>

## 安装

需要 Rust 工具链（MSRV 1.88+）和 Cargo。

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
cargo build --release --locked
```

也可以直接用 `cargo install --path . --locked`，把二进制装到 `~/.cargo/bin`。

Linux x86_64 和 macOS arm64 可直接通过 Homebrew 安装，或运行校验 `.sha256` 的预编译安装脚本：

```sh
brew trust wnzai/tap && brew install wnzai/tap/magpie-rust
# 或：
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- v0.14.23  # 指定版本
```

如果提示 `~/.local/bin` 不在 `PATH` 中，按提示执行那行 `export PATH=...`。

Docker Compose 只在宿主机回环地址 `127.0.0.1:8787` 上发布端口：

```sh
MAGPIE_RUST_UPSTREAM=http://upstream.example.invalid:8080 docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

更多预编译安装、容器和健康检查细节见[部署说明](docs/deployment.md)，各平台的验证范围见[支持矩阵](docs/support-matrix.md)。

## 扩展、MCP 与可选本机 Bun 宿主

Magpie-Rust 将三层运行模式清晰拆分，全部按需开启：

- **Rust/Tauri 原生网关与 MCP（默认，零 Bun/Node 依赖）：** HTTP 模型网关、原生 [`block-patterns`](docs/block-patterns.md) 规则、内置 [`mcp serve`](docs/mcp.md#中文) stdio 路由（空表启动、按客户端 `--allow`/`--limit` 策略、只读 `mcp doctor --probe`、`mcp pin` 漂移拦截）、可选回环 [`mcp hub`](docs/mcp-hub.md)（按客户端令牌文件、`--idle` 回收、显式 `--share-stateless`）、可选 [`--on-demand`](docs/mcp-on-demand.md) 按需发现（`find_tools` + 刷新 `tools/list`）、面向 6 客户端的防冲突 [`mcp-client`](docs/mcp-client.md) 接线，以及桌面端 **扩展** 面板（[`desktop-extensions.md`](docs/desktop-extensions.md#中文)）。
- **可选本机 Bun 插件宿主（`plugin host`，默认关闭）：** 需用户自行安装 Bun（以当前系统用户权限执行，非沙箱；不自动下载、无在线市场）。须经 `inspect` → `trust --sha256`（默认禁用）→ 显式 `enable`，支持不升级 Magpie-Rust 单独校验解包、切换与回退插件版本（`unpack`/`update`/`rollback --accept`）。覆盖已审阅的 OpenCode 工具插件（`plugin host mcp`，可选无状态 `--reuse-idle-ms`）、使用 API Key 或兼容 OAuth 的 Chat/Responses/SSE 提供商插件（`plugin host serve`）、离线 `cases.json` 检查（`check-middleware`）与前台 `POST /v1/chat/completions` 中间件（`serve --middleware`）。
- **原版 Magpie 回环桥接（`plugin discover`/`add`）：** 仅当需要宿主不支持的登录流程、托管账号/自动更新、完整 `moejs`/`magpie.hooks`、GUI 插件页或 Library 同步时保留原版运行（[`plugin-bridge.md`](docs/plugin-bridge.md#中文)）。
- **调用审批与 OpenWork 边界：** `mcp-client` 绝不写入自动审批标记（Claude `.mcp.json` 保持待批准，Codex 需信任项目，Gemini 省略 `trust`，可选只读 `mcp-client deskdive-guide` 保留 DeskDive 本地 HUD `Confirm`）。OpenWork 仅支持 `--project <WORKSPACE>` 扁平 `mcp` 映射、不改动 `runtime.sqlite`、拒绝 UTF-8 BOM 与扁平/嵌套混用，修改后需在 OpenWork 执行 **Reload engine**。

[MCP 路由](docs/mcp.md#中文) · [客户端接线与 OpenWork](docs/mcp-client.md) · [回环 MCP Hub](docs/mcp-hub.md) · [工具按需发现](docs/mcp-on-demand.md) · [本地 Bun 中间件](docs/plugin-host.zh-CN.md) · [本地 Bun 插件宿主](docs/plugin-host.md) · [Bun 提供商宿主](docs/plugin-provider-host.md) · [Worker 复用](docs/plugin-reuse-experiment.md) · [原版 Magpie 桥接](docs/plugin-bridge.md#中文) · [桌面端扩展入口](docs/desktop-extensions.md#中文)

## 桌面 App

Magpie-Rust 桌面版（`app/`，Tauri 2）包装同一个 `magpie-rust` 二进制：一键启动和停止网关，像 `magpie-rust init` 一样写配置，为 Claude Code、Codex、OpenCode 显示可复制的接入命令，并可修改预算和重复窗口。新增的顶部 **扩展** 入口（[`desktop-extensions.md`](docs/desktop-extensions.md#中文)）无需先配上游即可离线打开，展示 6 类客户端的 MCP 后端可见性与本地插件信任变动（不暴露密钥、`argv` 或本机源码路径），启停前要求行内二次确认，并仅在点击时执行只读连接检查（`mcp doctor --probe`，不调用工具）。面板每秒读取网关本机的 `GET /api/status`，显示各任务的预算进度条、上游连通性、p50/p99 延迟，以及最近请求（被拦下的标红并显示原因）。亮暗主题和界面语言跟随系统（支持八种语言，可在顶栏手动切换）。

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-zh-dark.png" />
  <img src="docs/screenshots/app-dashboard-zh-light.png" alt="Magpie-Rust 桌面版 v0.12.3 真实界面（使用模拟状态数据渲染，并非真实付费调用）：可逆的客户端接线、故障转移记录、按任务预算与本地拦截的请求。" width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="手机熔断端：从手机一键暂停新请求（mock.local）" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust 桌面版 v0.12.3 真实界面（使用模拟状态数据渲染，并非真实付费调用）：可逆的客户端接线、故障转移记录、按任务预算与本地拦截的请求。</sub>

[Magpie-Rust Desktop v0.14.23](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.23) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`) · [Android Companion APK (`v0.14.23`, `versionCode=70`，本地离线固定密钥签名)](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk)

见 [macOS 校验步骤](docs/deployment.md#macos-desktop-dmg)。Windows 安装包未签名，SmartScreen 可能会提示；Android APK 校验指纹见 [`mobile/android/SIGNING.md`](mobile/android/SIGNING.md)。本地构建桌面版：

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test`（vitest）和 `npm run screenshots`（无界面 Chrome，接 mock 状态数据）不打开窗口即可测试界面；`app/src-tauri` 下的 `cargo test` 会驱动真实二进制完成 init、启动、读取状态、停止。

### 状态接口

`GET /api/status` 只响应来自回环地址且 `Host` 为本机的请求（其他请求返回 `403`，也能挡住 DNS rebinding 网页）。返回字段：`version`、`uptime_s`、`config`（监听地址、上游和全部预算参数）、`upstream`（每 10 秒 TCP 探测一次的 `reachable`、`target`、`connect_ms`、`error`）、`latency`（已转发请求的 `samples`、`p50_ms`、`p99_ms`）、`tasks`（按任务标识列出 `requests` 和 `input_bytes` 的 `used` / `limit` / `remaining`，以及 `output_bytes` 和 `model_tokens`）、`recent_requests`（最近 200 条：`method`、不含查询串的 `path`、`status`、`duration_ms`、`blocked`、`reason`、`task`）。不包含任何 API key、请求体、查询串或模型文本。

### 免费起步路线（零付费 Key 也能直接跑通）

```sh
# Ollama 本地模型（完全离线，无需 API Key）
magpie-rust provider add ollama --models qwen3-coder

# Gemini API 免费额度 Key
magpie-rust provider add gemini --api-key-env GEMINI_API_KEY --models gemini-2.5-flash

# OpenRouter 免费模型
magpie-rust provider add openrouter --api-key-env OPENROUTER_API_KEY --models deepseek/deepseek-r1:free
```

### 订阅透传模式（自有订阅照常用 + 安全带 + 429 自动切 Key）

透传模式下无需导入 OAuth 凭证：客户端自带的 `Authorization` / `x-api-key` 原样发往对应官方端点，绝不落盘、绝不进日志，中间叠加防死循环预算、重复拦截、手机急停与用量台账：

```sh
# 1. 一条命令给自有订阅套安全带
magpie-rust claude passthrough && magpie-rust up

# 2. 或在订阅触发 429 时自动切到自己的 API Key 备援组：
magpie-rust provider add claude-sub --protocol anthropic --base-url https://api.anthropic.com --auth passthrough
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
magpie-rust group add sub-fallback models=claude-sub/*,deepseek/deepseek-chat routing=failover
magpie-rust claude group/sub-fallback && magpie-rust up
```

## 最小命令

```sh
magpie-rust init --upstream http://127.0.0.1:8080   # 写入 ~/.config/magpie-rust/magpie-rust.env 和 Codex、OpenCode 配置
magpie-rust serve                                   # 监听 http://127.0.0.1:8787
```

把客户端的 base URL 指向 `http://127.0.0.1:8787`（Codex 和 OpenCode 用 `http://127.0.0.1:8787/v1`）。三种客户端的具体配置见 [接入客户端](#clients)。上游地址不要带 `/v1`，客户端路径和查询串会接在上游基地址之后。

<a id="clients"></a>

## 接入客户端

只配置可信地址。每次尝试都会转发原始请求体和 Authorization 或 x-api-key。无遥测。

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

将 `magpie-rust init` 生成的配置复制到 Codex 目录。

```sh
cp ~/.config/magpie-rust/codex.config.toml "${CODEX_HOME:-$HOME/.codex}/magpie-rust.config.toml"
export OPENAI_API_KEY=sk-...
codex --profile magpie-rust
```

`codex.config.toml` 的内容如下。

```toml
model = "gpt-5.5"
model_provider = "magpie-rust"

[model_providers.magpie-rust]
name = "Magpie-Rust"
base_url = "http://127.0.0.1:8787/v1"
env_key = "OPENAI_API_KEY"
wire_api = "responses"
```

**OpenCode** (OpenAI Chat Completions, `Authorization: Bearer`)

```sh
export OPENAI_API_KEY=sk-...
OPENCODE_CONFIG=~/.config/magpie-rust/opencode.json opencode
```

也可以把以下 `provider.magpie-rust` 合并到项目的 `opencode.json`。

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

通过 `magpie-rust init --model <name>` 为 Codex 和 OpenCode 选择上游支持的模型。2026-12-22 已用 Claude Code 2.1.332、codex-cli 0.179.0、opencode 1.19.6 分别通过本地 mock 完成含工具调用的流式对话，见 [请求回放](tests/clients.rs)。

| 客户端 | 设置任务请求头 |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

## 配置示例

参数优先级为 CLI 参数、`MAGPIE_RUST_*` 环境变量、配置文件（`$MAGPIE_RUST_CONFIG`，默认 `~/.config/magpie-rust/magpie-rust.env`）：

```sh
export MAGPIE_RUST_UPSTREAM=http://127.0.0.1:8080
export MAGPIE_RUST_LISTEN=127.0.0.1:8787
export MAGPIE_RUST_MAX_TASK_REQUESTS=16
export MAGPIE_RUST_DUPLICATE_WINDOW_MS=2000
magpie-rust serve
```

| CLI 参数 | 环境变量 | 默认值 |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | 必填 |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off`（默认直连；支持 `env`、`off` 或 `http://`/`https://` 代理 URL） |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000（0 表示关闭） |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | `false` |
| `--failover-on-5xx` | `MAGPIE_RUST_FAILOVER_ON_5XX` | `false` |
| `--persist-sessions` | `MAGPIE_RUST_PERSIST_SESSIONS` | `false` |
| `--privacy` | `MAGPIE_RUST_PRIVACY` | `false` |
| `--share` | `MAGPIE_RUST_SHARE` | `false` |
| `--require-key-local` | `MAGPIE_RUST_REQUIRE_KEY_LOCAL` | `false` |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | 未设置（仅限 CLI/环境变量） |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | 未设置（仅限 CLI/环境变量） |

所有布尔环境变量（`MAGPIE_RUST_SHARED_IDEMPOTENCY`、`MAGPIE_RUST_FAILOVER_ON_5XX`、`MAGPIE_RUST_PERSIST_SESSIONS`、`MAGPIE_RUST_PRIVACY`、`MAGPIE_RUST_SHARE`、`MAGPIE_RUST_REQUIRE_KEY_LOCAL`、`MAGPIE_RUST_NO_UPDATE_CHECK`）均接受 `true`/`false`、`1`/`0`、`yes`/`no`（不区分大小写）。

**上游代理：** 网关默认直连上游（忽略 shell 中的 `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`，避免残留死代理卡死网关）。如需走代理出网，可在 `up`/`serve` 传 `--upstream-proxy env`（读取标准 `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY`）或 `--upstream-proxy http://proxy:8080`（仅支持 `http://`/`https://`，为控制体积不包含 SOCKS），或设置环境变量 `MAGPIE_RUST_UPSTREAM_PROXY`。访问 `127.0.0.1`/`localhost`/`::1` 永远不走代理；`magpie-rust up --upstream-proxy ...` 会持久化该设置，重启后仍生效（传 `--upstream-proxy off` 可关闭）。代理凭据不会出现在 502 错误、日志、`quota` 或 `doctor` 输出中。

任务级预算需要请求带上 `X-Magpie-Task-Id`。标识由 1 到 64 个 ASCII 字母、数字、点、连字符或下划线组成，无效标识返回 400。

```sh
curl -s http://127.0.0.1:8787/v1/chat/completions \
  -H "Authorization: Bearer $YOUR_KEY" \
  -H "X-Magpie-Task-Id: refactor-42" \
  -H "Content-Type: application/json" \
  -d '{"model":"local","messages":[{"role":"user","content":"hi"}]}'
```

## 默认本机绑定

默认监听 `127.0.0.1:8787`，只接受本机连接。端口被占用时会提示改用 `--listen`；传 `--listen 127.0.0.1:0` 可让系统分配端口。如需监听其他地址，必须显式设置 `--listen`。网关本身没有鉴权，绑定到非回环地址前请自行评估风险。

## 隐私边界

- Magpie-Rust 不读取密钥文件。`Authorization` 或 `x-api-key` 由客户端请求头传入，并原样转发给上游。
- stderr 日志只记录时间、路径、状态码、估算字节、尝试次数、错误原因和响应用量，不记录查询串、请求体、`Authorization`、`x-api-key`、原始任务标识和模型文本。
- 任务与客户端凭据（`Authorization` 和 `x-api-key`）绑定隔离，响应统计用进程内编号关联任务。
- 网关只向 `--upstream` 指定的地址发请求，没有遥测，也没有其他外部连接。

## 行为说明

- **单请求预算**：按请求体字节计量。正常转发的响应带 `x-magpie-estimate-bytes` 和 `x-magpie-limit-bytes`。超限返回 400 和 `x-should-retry: false`（Messages、Chat Completions、Responses 的 POST 请求体超限时返回 413），错误 JSON 含可读的 `error.message`（说明该调哪个参数）以及 `reason`、`estimate`、`limit` 和 `unit`。返回 400 而不是 429，是因为 Claude Code、Codex 和 OpenCode 会把 429 当作上游限流反复重试或隐藏原因。没有 Content-Length 时，拒绝响应里的字节估算是已知下界。
- **任务预算**：同一任务的并发请求共用累计请求次数和请求体字节额度。额度在连接上游前扣除，连接失败后不退回。被预算或重复检测拒绝的请求不计入额度。超限时 `reason` 为 `task_requests_exceeded` 或 `task_input_bytes_exceeded`。
- **重复阻断**：摘要由方法、路径与查询串、客户端凭据（`Authorization` 和 `x-api-key`）、任务身份和原始请求体组成。窗口从首次收到该摘要时起算，达到 `--max-identical-requests` 后返回 400（`duplicate_request`）。最多跟踪 4096 个活跃摘要，容量用尽时返回 `duplicate_tracker_capacity`。
- **重试**：只有上游连接失败会重试，次数同时受 `--max-attempts` 和 `1 + --retries` 约束，耗尽后返回带计数的 502。最终上游的 HTTP 错误码和响应体原样转发。
- **SSE 保护**：逐事件转发，保留原始字节顺序。Chat 流中若某个 choice 以 `tool_calls` 结束但没有可用工具增量，网关会中断流（`empty_tool_calls`）；`/v1/responses` 透传流会校验 Responses SSE 事件生命周期（`response.created` → 输出项开始/增量/结束 → `response.completed`/`incomplete`/`failed`/`cancelled`）与工具参数 JSON，未收到终态事件即 EOF 截断（`incomplete_responses_stream`）、生命周期违例（`responses_lifecycle_error`）或上游断流（`upstream_body_error`）都会报错中断并记为 `complete: false`；跨协议桥接流在断流、截断、上游错误或非法工具 JSON 时绝不发送 `[DONE]` / `message_stop` / `response.completed`。流开始后不再重试。
- **用量统计**：stderr 的 `response_usage` 事件记录写出的响应体字节数、响应是否完整、上游报告的 token，以及任务累计值。缺失字段记为 `null`。输出字节和 token 只做统计，不参与额度判断。

## 当前限制

- 所有状态只存在进程内存中，重启即清零。最多接纳 4096 个任务。
- 预算单位是请求体字节，不是 token，也不是金额。
- JSON 用量解析最多检查 1 MiB 未压缩响应体。SSE 要求未压缩，且单个事件不超过 1 MiB，压缩的 SSE 会返回 `unsupported_sse_encoding`。
- 重启清空内存，最多 4096 个任务和 4096 个活跃摘要。无内置鉴权或负载均衡。
- 不是 Magpie 的完整替代品。

<a id="help"></a>

## 故障排查

| stderr / HTTP | 原因和处理方法 |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | 未指定上游。运行 `magpie-rust init --upstream <URL>` 或设置 `MAGPIE_RUST_UPSTREAM`。 |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | 端口被占用。停止其他进程，或使用 `--listen 127.0.0.1:<port>` 并更新客户端地址。 |
| `drop the trailing /v1: clients already send /v1/... paths` | 删除上游地址末尾的 `/v1`。 |
| stderr `upstream_unreachable` at start; client shows `502 Magpie-Rust: could not connect to the upstream ...` | 启动上游或修正 `--upstream`，需要重试时使用 `--retries 2 --max-attempts 3`。 |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | 其他路由返回 400。压缩会话或调高 `--max-request-bytes`（最高 64 MiB）。Claude Code 首轮就约 90 KB。 |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | 更换 `X-Magpie-Task-Id`，或调高 `--max-task-requests` / `--max-task-input-bytes`。 |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | 2 秒内提交了 4 次相同请求。检查重试循环，调高 `--max-identical-requests` 或用 `--duplicate-window-ms 0` 关闭检测。 |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | 检查任务标识是否合法，确保请求头只发送一次。 |

<a id="performance"></a>

## 网关开销

在自己的硬件与构建环境下本地实测原生回环转发开销（不含模型推理、跨协议桥接、桌面端界面与手机端）：

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

[`examples/overhead.rs`](examples/overhead.rs) 会在同进程内启动立即响应的本机 mock 上游（约 4 KiB JSON 请求体并携带 `x-api-key`，流式场景返回含 20 个文本增量的 Anthropic 风格 SSE，每条事件单独分块），对比直连与经 Magpie-Rust 转发的表现：延迟以默认参数做 200 次预热 + 2,000 次串行请求；吞吐以 32 并发持续 5 秒并加 `--duplicate-window-ms 0`（默认重复检测在 2 秒窗口内最多记录 4,096 个不同请求体，超限会按设计返回 `duplicate_tracker_capacity`）。具体结果取决于硬件、系统与构建版本。

**历史发布记录：** [v0.4.0 本地测量](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 本地验证](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS arm64 验证（空闲 RSS 4.6 MiB）](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI 大小核验** · macOS arm64 CLI 文件大小（字节），比值取整。对比解压后的程序和上游独立可执行文件。

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI 大小核验](docs/migration.md#cli-size-check)

## 测试

```sh
cargo test --offline --locked
```

`tests/gateway.rs` 中的集成测试只连接本机 mock 上游。依赖下载后，测试不需要互联网或模型。

## 官网

静态官网在 [`site/`](site/index.html)，使用内嵌 CSS 和[本地语言包](site/languages.js)，不加载外部字体或第三方脚本。[Pages workflow](.github/workflows/pages.yml) 会连同 logo、favicon、hero、终端演示、桌面端截图和 [`assets/social-preview.png`](assets/social-preview.png) 一起发布。

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

## 常见问题（FAQ）

<details>
<summary><strong>接入后会改坏我的 Claude Code / Codex / OpenCode 原配置吗？如何一键无损恢复？</strong></summary>

不会。`magpie-rust connect` 在修改任何配置文件前都会先保存无损的 `.magpie-rust.bak` 备份，并写入 `.magpie-rust.json` 标记（接入前请先关闭对应客户端），写入时保留原文件权限位且备份与标记仅限所有者读写。执行 `magpie-rust disconnect all` 即可逐字节并按原文件权限还原原始配置，或直接清理本次新建的文件。如果接入后你又手动改过该文件，Magpie-Rust 会主动提示而不是覆盖你的修改。

</details>

<details>
<summary><strong>OpenAI ↔ Anthropic 跨协议桥接或 503 故障转移会混用、泄露 API Key 吗？</strong></summary>

绝不会。同协议透传会把原始 `Authorization` 或 `x-api-key` 原样发给对应上游；而跨协议桥接（`/bridge/v1/*`）与跨协议 `503` 切换**严禁**把一家厂商的凭据转发给另一家厂商，必须通过 CLI 参数或环境变量显式提供独立的 `--anthropic-api-key`（`MAGPIE_RUST_ANTHROPIC_API_KEY`）或 `--openai-api-key`（`MAGPIE_RUST_OPENAI_API_KEY`）。独立密钥不会写入 `magpie-rust.env`，也不会出现在 `/api/status` 或 stderr 日志中。

</details>

<details>
<summary><strong>手机熔断开关需要云端服务器或账号吗？</strong></summary>

不需要，纯局域网运行。配套的 `companion.py` 仅在本地局域网提供 HTTPS（`:9443`）服务，通过受手机信任的本地证书和 120 秒一次性二维码/链接配对（24 小时 `HttpOnly` 会话，手机端不存任何模型 API Key）。网关本体始终监听 `127.0.0.1:8787`，且手机端默认只读，仅在显式配置 `--control-dir` 时开放暂停/恢复控制。

</details>

<details>
<summary><strong>和 Magpie 相比，为什么只做精简内核？</strong></summary>

网关可提供已配置的模型列表，并将组名改写为选中的上游模型。

</details>

<details>
<summary><strong>为什么本地拦截返回 HTTP 400 而不是 429？</strong></summary>

因为 Claude Code、Codex 和 OpenCode 会把 `429` 当作上游限流而继续自动重试或隐藏报错详情；返回 `400` 附带 `x-should-retry: false` 可以让客户端立即停下并直接展示可调整的参数名。CLI 命令名（`magpie-rust`）、配置目录（`~/.config/magpie-rust/`）与 `.magpie-rust.bak` 备份后缀已全面统一，首次运行自动迁移旧版配置。

</details>

<details>
<summary><strong>跨协议桥接与用量统计目前有哪些已知限制？</strong></summary>

- 跨协议桥接对协议上确实无对等语义的请求保持 fail-closed（记录 `candidate_skipped` 日志并在响应头返回 `x-magpie-skipped-targets` / `x-magpie-failover-skipped`）：音频块（`audio` / `input_audio`）、无对等的服务端工具（`file_search`、`code_interpreter`、`computer_use_preview`、`image_generation`、`mcp`、Anthropic `computer_*` / `bash_*` / `text_editor_*`）、`background: true`、`item_reference`、未记录在网关本地会话库或已过期的 `previous_response_id`、无内联数据/URL 的 `file_id`、`/bridge/v1/responses/*` 子资源路径以及未知 `include` 项。
- OpenAI `strict: true` 工具 schema 与 `text.format` / `response_format`（`json_schema` / `json_object`）跨到 Anthropic 时降级为普通 `input_schema` 并在 `system` 末尾追加严格 JSON Schema 约束（非原生受限解码）。
- `magpie-rust quota` 优先读取上游真实 usage（含 SSE 的 `message_delta.usage`、`response.completed.usage` 与路由池 Chat 自动注入的 `stream_options.include_usage`），未返回 usage 的非 2xx 失败请求不再伪造估算，仅在 2xx 响应完全缺失 usage 时按 `字节数 / 4` 估算并在 JSON 台账中标记 `estimated: true`、在表格中标记 `EST` / `~`。

</details>

## 文档导航

| 文档 | 内容说明 |
| --- | --- |
| [发布说明（`v0.14.23`）](docs/releases/v0.14.23.md) | 原生 MCP 路由/Hub/按需发现/pin/probe、`mcp-client` 与 OpenWork、桌面端扩展、可选本机 Bun 宿主、台账校验与升级/回退步骤 |
| [变更日志（CHANGELOG）](CHANGELOG.md) | 各版本完整变更记录 |
| [迁移与核验指南](docs/migration.md) | 运行模式、功能对照（`v0.14.11` vs `yetone/magpie v0.1.7847`）、本机测试、回滚步骤与 CLI 体积复现 |
| [MCP 路由与 Hub](docs/mcp.md#中文) | stdio 路由、按客户端策略、`--probe`、`pin`、[回环 Hub](docs/mcp-hub.md) 与 [按需发现](docs/mcp-on-demand.md) |
| [MCP 客户端接线与 OpenWork](docs/mcp-client.md) | 6 客户端（含 OpenWork）防冲突 `mcp-client` 接线/卸载与可选只读 DeskDive 配置片段 |
| [本地 Bun 插件与中间件](docs/plugin-host.zh-CN.md) | 按需 Bun 中间件、[工具宿主与独立切版/回退](docs/plugin-host.md)、[提供商宿主](docs/plugin-provider-host.md)、[Worker 复用](docs/plugin-reuse-experiment.md) 与 [原版桥接](docs/plugin-bridge.md#中文) |
| [桌面端扩展面板](docs/desktop-extensions.md#中文) | 离线扩展管理入口、行内二次确认、点击式连接检查与 CLI 契约 |
| [架构说明](docs/architecture.md) | 请求链路、护栏机制、桥接边界与暂停门控设计 |
| [部署指南](docs/deployment.md) | 预编译安装、Docker Compose、健康检查与隔离运行参数 |
| [支持矩阵](docs/support-matrix.md) | 已验证平台、客户端版本与功能覆盖范围 |
| [Android 签名说明](mobile/android/SIGNING.md) | 离线发布签名、固定证书指纹与校验和验证步骤 |
| [安全策略](SECURITY.md) | 威胁模型、凭据边界与安全漏洞报告方式 |
| [贡献指南](CONTRIBUTING.md) | 开发流程、代码规范与 PR 检查项 |

## 欢迎贡献与社区

非常欢迎提交 PR——无论是新增更多 AI 编程客户端的一键接线适配、补充跨协议转换与 SSE 边界测试，还是改进 8 国语言文档。

提交 PR 前，请在本地运行验证命令：

```sh
cargo fmt --check && cargo test --locked
```

- 欢迎到 [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions) 交流配置经验与使用心得。
- 遇到问题或有功能建议请提 [GitHub Issues](https://github.com/wnzai/magpie-rust/issues)。
- [报告问题](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [建议功能](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [开放的 PR](https://github.com/wnzai/magpie-rust/pulls)
- 详细协作规范请查阅 [`CONTRIBUTING.md`](CONTRIBUTING.md)。

## 相关项目与致谢上游

> Magpie-Rust 是独立的 Rust 项目，与 [yetone/magpie](https://github.com/yetone/magpie) 无官方隶属关系，也未获其背书。

更多由 [@wnzai](https://github.com/wnzai) 开源的 Rust 与 AI Agent 工具：

- **[UnRattle](https://github.com/wnzai/unrattle)**（[unrattle.online](https://unrattle.online/)）— 把 Anthropic Rattle 语言（`.rt`）毫秒级转换为标准 Rust Cargo 工程（浏览器零安装 WASM + 离线 CLI）。*（与 Magpie-Rust 搭配组成纯 Rust AI 工具链。）*
- **[Curtain](https://github.com/wnzai/curtain)** — 看清并遮蔽计算机操控 Agent 在你 Mac 屏幕上看到的内容（Skydive / Claude Computer Use 本地审计与打码防护层）。
- **[Parachute](https://github.com/wnzai/parachute)** — 发给 AI 前在本地给隐私文本与截图自动打码，并扫描网页隐藏指令。
- **[PortaPlug](https://github.com/wnzai/portaplug)** — 把 OpenAI/Codex 插件无缝转换并运行到 Claude Code / Cursor / OpenCode。

社区友链 · [LINUX DO](https://linux.do/)

[更多工具 ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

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

### **觉得有用，顺手点个 ⭐ Star 支持一下！**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT 开源 · 纯 Rust · 零遥测 · 独立开源项目，与 yetone/magpie 无隶属关系 · 由 <a href="https://github.com/wnzai">@wnzai</a> 维护</sub>

</div>

## 开源协议

[MIT](LICENSE)
