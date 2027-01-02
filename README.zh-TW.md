<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · **繁體中文** · [日本語](README.ja.md) · [한국어](README.ko.md) · [Español](README.es.md) · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-TW">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**給 AI 程式助理繫上 Rust 安全帶。**

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-TW#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · 給 AI 程式助理繫上 Rust 安全帶。 429 → 200 · MCP" />
</picture>
</a>

### **凌晨 2 點，Claude Code 遇到 `429`，另一個 Agent 還在無限重試。**

訂閱優先，API Key 備援。Magpie-Rust 遇到限流會嘗試備用模型，可限制單一任務的請求次數，也能用手機暫停新請求。

**CLI** `7.78 MiB` · **閒置記憶體**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>本機實測 · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ 模擬一次 429](https://wnzai.github.io/magpie-rust/?lang=zh-TW#live-demo)** · **[🌐 官網](https://wnzai.github.io/magpie-rust/?lang=zh-TW)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[用 Calc 試跑 MCP](docs/calc-quickstart.md) · [首次使用與系統警告](docs/first-run.md#中文)**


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

<a href="https://wnzai.github.io/magpie-rust/?lang=zh-TW#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Magpie-Rust 互動舞台（模擬）：Agent 綁定 provider/model、路由組 429 自動切換、Profile 切換、配額條、迴圈攔截與手機 PAUSE 熔斷鍵。" />
</picture>
</a>


<p>官網互動舞台的模擬展示（不連接本機，無真實付費呼叫）— <a href="https://wnzai.github.io/magpie-rust/?lang=zh-TW#live-demo">點擊在瀏覽器中親自體驗 ↗</a></p>

<p>Magpie-Rust 是獨立的 Rust 專案，與 <a href="https://github.com/yetone/magpie">yetone/magpie</a> 無官方隸屬關係，也未獲其背書。</p>

</div>

### 為什麼選 Magpie-Rust

為 Claude Code、Codex、OpenCode 和 Gemini CLI 設定 API 金鑰、本機模型或支援的 OAuth 帳號。

| 使用情境 | 🦀 **Magpie-Rust** | 試試看 |
| :--- | :--- | :--- |
| **只改一家供應商** | 單獨更新一家，保留其他供應商設定。 | [`provider update`](docs/provider-edit.md) |
| **沿用外掛** | 可用 Bun 執行 OpenCode 工具。相容外掛可在本機登入，完整 JS 鉤子仍需原版。 | [`plugin host inspect`](docs/plugin-host.md) |
| **六種 MCP 用戶端** | 先預覽專案設定，確認後再連接。 | [`mcp-client preview`](docs/mcp-client.md) |
| **訂閱遇到限流** | 將支援的訂閱帳號排在容錯移轉群組的首位，API Key 作為備援。使用付費服務可能產生費用。 | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=zh-TW#live-demo) |
| **同一步驟反覆執行** | 攔截短時間內的重複請求。帶上 `X-Magpie-Task-Id`，還能限制整個任務的請求次數和輸入位元組數。 | [X-Magpie-Task-Id](docs/architecture.md) |
| **人已經離開電腦** | 透過同一區域網路內配對的手機暫停新請求。已送出的請求仍可完成。 | [Android](mobile/android/SIGNING.md) |

主要服務回傳 HTTP 429 時，路由群組可嘗試備援服務。預設情況下，收到 503 的 POST 請求不會重送給另一家服務。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agent → 127.0.0.1:8787 上的 magpie-rust → Provider 池（429 自動切換路由組、OpenAI ↔ Anthropic 橋接、手機熔斷）。" width="960" />
</picture>

## MCP 與本機外掛 · v0.14.11

六種用戶端可直接接入 MCP，無需 Bun。要執行已審閱的工具外掛、Chat 提供者或中介軟體時，再另行安裝 Bun。

**[→ 從下載 Calc 到在 Claude Code 或 OpenWork 呼叫工具](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>展開 OpenWork 連線與 Calc 外掛範例</strong></summary>

- **Rust/Tauri 原生 MCP 與用戶端接線（無須 Bun/Node）：** 空表啟動 stdio 路由（`mcp serve`）、選用回送 HTTP 工作階段（`mcp hub`）、`--on-demand` 按需發現、唯讀 `mcp doctor --probe`、`mcp pin` 漂移攔截、支援 6 類用戶端（`openwork`、`opencode`、`claude`、`codex`、`gemini`、`cursor`）的防衝突 `mcp-client` 接線（不寫自動核准），以及桌面端離線 **擴充** 面板。
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP 路由](docs/mcp.md#中文) · [回送 Hub](docs/mcp-hub.md) · [按需發現](docs/mcp-on-demand.md) · [用戶端接線與 OpenWork](docs/mcp-client.md) · [桌面端擴充](docs/desktop-extensions.md#中文)
- **選用本機 Bun 宿主（`plugin host`，預設關閉）：** 需另行安裝 Bun（以目前使用者權限執行，非沙箱）。按 SHA-256 審閱啟用（`inspect` → `trust` → `enable`），支援不升級 Magpie-Rust 獨立切換與回退外掛版本（`unpack`/`update`/`rollback`）。涵蓋 OpenCode 工具外掛（`plugin host mcp`）、使用 API 金鑰或相容 OAuth 的 Chat/Responses/SSE 供應商（`plugin host serve`）、離線 `cases.json` 檢查（`check-middleware`）與前景 `POST /v1/chat/completions` 中介軟體（`serve --middleware`）。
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
  [本機 Bun 中介軟體](docs/plugin-host.zh-CN.md) · [本機 Bun 外掛宿主](docs/plugin-host.md) · [供應商宿主](docs/plugin-provider-host.md) · [Worker 重用](docs/plugin-reuse-experiment.md)
- **原版 Magpie 回送橋接：** 僅在需要宿主不支援的登入流程、託管帳號/自動更新、完整 `moejs`/`magpie.hooks`、GUI 頁面或 Library 同步時保留原版運作。[原版橋接](docs/plugin-bridge.md#中文)

</details>

升級、台帳驗證與回退步驟見 [v0.14.22 發行說明](docs/releases/v0.14.22.md)。

升級後，若舊版閘道仍在執行，status、doctor 和 up 會提示版本不符。用 `magpie-rust down && magpie-rust up` 重新啟動。Homebrew 7 安裝前先執行 `brew trust wnzai/tap`。

### 哪些功能可以遷移？

下表對照 Magpie-Rust v0.14.11 與 yetone/magpie v0.1.7847。Magpie-Rust 提供純 Rust MCP 路由/Hub、含 OpenWork 的 `mcp-client` 接線、桌面端擴充入口，以及選用本機 Bun 工具/Chat 供應商/Chat 中介軟體宿主；宿主不支援的登入流程、完整 JS/`magpie.hooks`、GUI 頁面、Library 同步與意圖路由仍需保留 Magpie。

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [對照來源](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [測試依據](docs/migration.md)

| 功能 | 支援程度 | 遷移建議 |
| --- | --- | --- |
| API 金鑰與模型 | 對齊 | 可匯入支援的 Anthropic Messages、OpenAI Chat 和 Responses 供應商、金鑰池、模型清單和 `quotaGroups`。檢查略過的項目。在桌面版或用 `provider update` 單獨編輯一個供應商。 [↗](docs/provider-edit.md) |
| 用戶端設定 | 部分 | HTTP 閘道支援 Claude Code、Codex、OpenCode、Gemini CLI；`mcp-client` 支援 6 類用戶端（`openwork`、`opencode`、`claude`、`codex`、`gemini`、`cursor`）防衝突 MCP 接線且不寫自動核准。Pi 等其他整合繼續使用 Magpie。 [↗](docs/mcp-client.md) |
| 群組路由 | 部分 | 手動重建單層群組。`order` 對應 `failover`，`rotate` 對應 `round-robin`。核對 `usage` 和 `pace` 設定。缺少 `smart`、巢狀群組和意圖分類器。 |
| OAuth 與訂閱 | 部分 | 可匯入 Codex、Claude 或 Gemini 憑證。核對模型與協定。Copilot 繼續使用 Magpie。 |
| 供應商外掛 | 部分 | 本機 Bun 宿主支援 API 金鑰。相容外掛先用 `plugin host login` 登入，再用 `plugin host serve --oauth` 載入已儲存的工作階段並啟動服務。v0.14.13 macOS arm64 另以模擬授權驗證以下原始套件：`doubao-work`、`kimi-work`、`workbuddy`。 [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md#中文) |
| 閘道中介軟體 | 部分 | 原生 `block-patterns` 規則、離線 `cases.json` 檢查（`check-middleware`）及前景按需開啟的 Bun `serve --middleware`（僅回送直連 `POST /v1/chat/completions` 純文字 `request`/`response`/`both`/`event`）。`moejs` 完整掛鉤、工具參數改寫、其他協定與 `magpie.hooks` 仍需原版 Magpie。 [↗](docs/block-patterns.md) · [↗](docs/plugin-host.zh-CN.md) |
| 外掛工具與擴充 | 部分 | 選用本機 Bun `plugin host mcp` 經 MCP stdio 執行已審閱的 OpenCode 工具外掛，支援 SHA-256 核准與 `unpack`/`update`/`rollback` 獨立版本切換回退。`skills:read` 僅能透過 `plugin host skills --help` 明確授權；內建 Agent 介接器與離線頁面取決於套件和平台。沒有共享 JS 工作階段或執行階段擴充。請先執行 `magpie-rust plugin check --help` (main)，檢查結果只代表審閱發現，不能證明外掛一定可執行。 [↗](docs/plugin-host.md) |
| 用戶端外掛 | 缺少 | 不提供 Library 的 Claude 外掛或 Pi 套件同步。用戶端擴充功能需單獨管理。 |
| MCP 與資源庫 | 部分 | 原生 Rust `mcp serve` stdio 路由、選用回送 `mcp hub`、`--on-demand`、`mcp doctor --probe`、`mcp pin`、6 用戶端 `mcp-client`（含 OpenWork）及桌面端擴充面板。不含 MCP OAuth、SSE 傳輸、遠端/區域網路 MCP 共享或 Library/共享技能同步。 [↗](docs/mcp.md#中文) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| 共享與同步 | 部分 | 區域網路呼叫端金鑰支援每日 token 和每月美元額度（`mcp hub` 僅限本機回送）。遠端設定和 WebDAV 或 S3 同步請保留 Magpie。 |

### 先試一個用戶端

關閉 Claude Code。預覽匯入結果並檢查警告。備份現有設定檔後，匯入支援的供應商，用自己的模型 ID 建立群組。匯入時也可能複製支援的登入憑證，可用 `--no-logins` 略過。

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

中斷連線會還原備份的用戶端設定。先合併連線後所做的修改。已匯入的設定會保留。

```sh
magpie-rust disconnect claude
```

只有在本次操作啟動閘道且沒有其他用戶端使用時，才執行 `magpie-rust down`。

> 用 `magpie-rust auth import codex` 匯入已登入的 CLI 憑證（也支援 `claude` 或 `gemini`）。匯入的權杖儲存在 `~/.config/magpie-rust/magpie.json`（Unix 權限 0600），用 `magpie-rust auth status` 查看狀態。依帳號可用模型選擇，例如 `magpie-rust codex codex-oauth/gpt-5.6-luna`。

<details>
<summary><strong>試試模擬器，或在本機驗證</strong></summary>

### 試送一次請求 · 真實閘道，模擬上游

測試中，`POST /v1/messages` 指定模型 `group/safe-g`，閘道先送給 `p1/m1`。遇到 429，`p2/m2` 回傳 200 和 `x-magpie-provider: p2`。遇到 503，用戶端收到 503，備援服務收到零次請求。切換到付費服務可能產生費用。

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>其他安裝方式與三家服務的設定範例</strong></summary>

### 一行指令安裝

Windows x64 可下載 CLI ZIP 或桌面版 MSI，安裝前請核對雜湊值。

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# 新增帳號（金鑰只放在環境變數裡）
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# 跨方案建一個故障轉移組
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# 綁定 Agent，再儲存成場景
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# 啟動、自檢、查看用量台帳
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

支援 macOS arm64 / x86_64 · Linux x86_64。腳本先驗證 `.sha256`，再把 `magpie-rust` 安裝到 `~/.local/bin`（若不在 `PATH` 中，執行 `export PATH="$HOME/.local/bin:$PATH"`）。Windows 請在 Releases 下載 `.zip`。

</details>

[發行說明](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [開放的 Issue](https://github.com/wnzai/magpie-rust/issues) · [開放的 PR](https://github.com/wnzai/magpie-rust/pulls) · [參與貢獻](CONTRIBUTING.md) · **[⭐ 點個 Star](https://github.com/wnzai/magpie-rust)**

### 🤖 或者，讓 AI Agent 替你裝

> 從 github.com/wnzai/magpie-rust 安裝 magpie-rust（透過 `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` 或驗證 checksum 的安裝腳本），用 `magpie-rust provider add` 新增我的 Provider，建立一個故障轉移組，用 `magpie-rust claude group/<name>` 綁定我的 Agent，執行 `magpie-rust up` 和 `magpie-rust doctor`，最後在不產生付費請求的前提下顯示 `magpie-rust quota`。

### 下載（v0.14.22）

| macOS | Windows | Linux | Android 熔斷端 |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **macOS 桌面版** · 在 macOS 上，先對照同版本的 `SHA256SUMS.txt` 核對 DMG 的 SHA-256。DMG 未簽署。掛載後，對其中的 `.app` 執行 `codesign --verify --deep --strict`。應用程式和兩個執行檔僅有 ad-hoc 臨時簽章，未使用 Apple Developer ID 簽署，也未經 Apple 公證。臨時簽章無法證明開發者身分，也無法保證 Gatekeeper 允許啟動。
>
> 腳本會在掛載前對照 `SHA256SUMS.txt` 核對 DMG，並保留現有設定。詳見 [macOS 驗證步驟](docs/deployment.md#macos-desktop-dmg)。
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **檢查更新**　CLI 執行 `magpie-rust update`，桌面版開啟 **設定 → 版本更新**，Android 點選 **Check for updates**。如需關閉自動檢查，請使用 `magpie-rust update --auto off`、`MAGPIE_RUST_NO_UPDATE_CHECK=1` 或應用程式內的開關。

> [!NOTE]
> 官網互動展示、GIF 與桌面端截圖皆使用模擬／mock 資料，不會存取你的本機或送出真實付費請求。若要以真實閘道搭配本機 mock 上游實測，請見 [本機實測](docs/migration.md#try-it-locally)。

## 連接用戶端，隨時還原設定

閘道可提供已設定的模型清單，並將群組名稱改寫為選定的上游模型。

桌面版與 CLI 共用連線設定。請先關閉用戶端。連接時將各檔案備份為 .magpie-rust.bak 並寫入 .magpie-rust.json 標記。中斷時會還原原始內容或刪除新建的檔案。若另有修改，請先手動合併。doctor 檢查連接埠、TCP 延遲與連線設定。可用 --home DIR 隔離環境。

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | 環境變數 | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | 僅用於轉送至 Anthropic 的獨立金鑰（僅限 CLI/環境變數，不寫入 `magpie-rust.env`） |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | 僅用於轉送至 OpenAI 的獨立金鑰（僅限 CLI/環境變數，不寫入 `magpie-rust.env`） |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | 允許攜帶非空 `Idempotency-Key` 的 POST 請求在故障時安全切換 |

連線失敗、429 或明確的額度耗盡（402/422）可觸發切換。POST 遇到結果不明的 5xx 或逾時，可用 --shared-idempotency 搭配共用的 Idempotency-Key，或明確啟用 --failover-on-5xx。重送可能產生費用。

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md) · [v0.14.22 發行說明](docs/releases/v0.14.22.md)

另外還回傳帳號池欄位：`providers`（名稱、協定、模型、優先順序、`enabled`、`api_key_source`，不含金鑰本身）、`groups`（策略與有序 `provider/model` 目標）、`profiles` 與 `active_profile`、`agent_routes`（Agent → `provider/model` 或 `group/name`）、`gate`（手機熔斷狀態）以及 `usage_ledger`（按 Provider / 路由組 / Agent 統計的請求數、429/503 次數、故障轉移與 Token）。`/api/status` 作為別名保留。



> Magpie-Rust 統計的是**請求本文位元組數**，以及上游主動報告的模型 token。這些都是用於護欄的用量估算，不是真實帳單，也不代表費用。

重新啟動會清空記憶體，最多 4096 個任務及 4096 個有效摘要。無內建驗證或負載平衡。

<a id="start"></a>

## 安裝

需要 Rust 工具鏈（MSRV 1.88+）和 Cargo。

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
cargo build --release --locked
```

也可以直接用 `cargo install --path . --locked`，把執行檔裝到 `~/.cargo/bin`。

Linux x86_64 和 macOS arm64 可以安裝 [GitHub Release](https://github.com/wnzai/magpie-rust/releases) 預編譯版本，腳本會驗證 `.sha256` 後裝到 `~/.local/bin`：

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22  # 指定版本
```

如果提示 `~/.local/bin` 不在 `PATH` 中，按提示執行那行 `export PATH=...`。

Docker Compose 只在主機回送位址 `127.0.0.1:8787` 上釋出埠：

```sh
MAGPIE_RUST_UPSTREAM=http://upstream.example.invalid:8080 docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

更多預編譯安裝、容器和健康檢查細節見[部署說明](docs/deployment.md)，各平臺的驗證範圍見[支援矩陣](docs/support-matrix.md)。

## 擴充、MCP 與選用本機 Bun 宿主

Magpie-Rust 將三層執行模式清楚區分，全部按需開啟：

- **Rust/Tauri 原生閘道與 MCP（預設，零 Bun/Node 相依）：** HTTP 模型閘道、原生 [`block-patterns`](docs/block-patterns.md) 規則、內建 [`mcp serve`](docs/mcp.md#中文) stdio 路由（空表啟動、依用戶端 `--allow`/`--limit` 策略、唯讀 `mcp doctor --probe`、`mcp pin` 漂移攔截）、選用回送 [`mcp hub`](docs/mcp-hub.md)（依用戶端權杖檔、`--idle` 回收、顯式 `--share-stateless`）、選用 [`--on-demand`](docs/mcp-on-demand.md) 按需發現（`find_tools` + 重新整理 `tools/list`）、支援 6 類用戶端的防衝突 [`mcp-client`](docs/mcp-client.md) 接線，以及桌面端 **擴充** 面板（[`desktop-extensions.md`](docs/desktop-extensions.md#中文)）。
- **選用本機 Bun 外掛宿主（`plugin host`，預設關閉）：** 需另行安裝 Bun（以目前作業系統使用者權限執行，非沙箱；不自動下載、無線上市場）。須經 `inspect` → `trust --sha256`（預設停用）→ 顯式 `enable`，支援不升級 Magpie-Rust 獨立驗證解包、切換與回退外掛版本（`unpack`/`update`/`rollback --accept`）。支援已審閱的 OpenCode 工具外掛（`plugin host mcp`，選用無狀態 `--reuse-idle-ms`）、使用 API 金鑰或相容 OAuth 的 Chat/Responses/SSE 供應商外掛（`plugin host serve`）、離線 `cases.json` 檢查（`check-middleware`）與前景 `POST /v1/chat/completions` 中介軟體（`serve --middleware`）。
- **原版 Magpie 回送橋接（`plugin discover`/`add`）：** 僅在需要宿主不支援的登入流程、託管帳號/自動更新、完整 `moejs`/`magpie.hooks`、GUI 外掛頁或 Library 同步時保留原版運作（[`plugin-bridge.md`](docs/plugin-bridge.md#中文)）。
- **呼叫核准與 OpenWork 邊界：** `mcp-client` 絕不寫入自動核准旗標（Claude `.mcp.json` 保持待核准，Codex 需信任專案，Gemini 省略 `trust`，選用唯讀 `mcp-client deskdive-guide` 保留 DeskDive 本機 HUD `Confirm`）。OpenWork 僅支援 `--project <WORKSPACE>` 扁平 `mcp` 結構、不改動 `runtime.sqlite`、拒絕 UTF-8 BOM 與扁平/巢狀混用，修改後需在 OpenWork 執行 **Reload engine**。

[MCP 路由](docs/mcp.md#中文) · [用戶端接線與 OpenWork](docs/mcp-client.md) · [回送 MCP Hub](docs/mcp-hub.md) · [工具按需發現](docs/mcp-on-demand.md) · [本機 Bun 中介軟體](docs/plugin-host.zh-CN.md) · [本機 Bun 外掛宿主](docs/plugin-host.md) · [Bun 供應商宿主](docs/plugin-provider-host.md) · [Worker 重用](docs/plugin-reuse-experiment.md) · [原版 Magpie 橋接](docs/plugin-bridge.md#中文) · [桌面端擴充入口](docs/desktop-extensions.md#中文)

## 桌面 App

Magpie-Rust 桌面版（`app/`，Tauri 2）包裝同一個 `magpie-rust` 執行檔：一鍵啟動和停止閘道，像 `magpie-rust init` 一樣寫設定，為 Claude Code、Codex、OpenCode 顯示可複製的連線指令，並可修改預算和重複偵測時間範圍。新增的頂部 **擴充** 入口（[`desktop-extensions.md`](docs/desktop-extensions.md#中文)）無須先設定上游即可離線開啟，顯示 6 類用戶端的 MCP 後端可見性與本機外掛信任變動（不顯示金鑰、`argv` 或本機原始碼路徑），啟停前需行內二次確認，並僅於點擊時執行唯讀連線檢查（`mcp doctor --probe`，不呼叫工具）。儀表板每秒讀取閘道本機的 `GET /api/status`，顯示各任務的預算進度條、上游連通性、p50/p99 延遲，以及最近請求（被攔下的標紅並顯示原因）。亮暗主題和介面語言跟隨系統（支援八種語言，可在頂欄手動切換）。

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-zh-dark.png" />
  <img src="docs/screenshots/app-dashboard-zh-light.png" alt="Magpie-Rust 桌面版 v0.12.3 真實介面（以模擬狀態資料渲染，並非真實付費呼叫）：可逆的用戶端接線、容錯移轉紀錄、依任務預算與本機攔截的請求。" width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="手機熔斷端：從手機一鍵暫停新請求（mock.local）" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust 桌面版 v0.12.3 真實介面（以模擬狀態資料渲染，並非真實付費呼叫）：可逆的用戶端接線、容錯移轉紀錄、依任務預算與本機攔截的請求。</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

詳見 [macOS 驗證步驟](docs/deployment.md#macos-desktop-dmg)。 Windows 安裝檔未簽署，SmartScreen 可能會顯示警告。本機建置：

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test`（vitest）和 `npm run screenshots`（無介面 Chrome，接 mock 狀態資料）不開啟視窗即可測試介面；`app/src-tauri` 下的 `cargo test` 會驅動真實執行檔完成 init、啟動、讀取狀態、停止。

### 狀態介面

`GET /api/status` 只回應來自回送位址且 `Host` 為本機的請求（其他請求返回 `403`，也能擋住 DNS rebinding 網頁）。返回欄位：`version`、`uptime_s`、`config`（監聽位址、上游和全部預算參數）、`upstream`（每 10 秒 TCP 探測一次的 `reachable`、`target`、`connect_ms`、`error`）、`latency`（已轉發請求的 `samples`、`p50_ms`、`p99_ms`）、`tasks`（按任務識別碼列出 `requests` 和 `input_bytes` 的 `used` / `limit` / `remaining`，以及 `output_bytes` 和 `model_tokens`）、`recent_requests`（最近 200 條：`method`、不含查詢字串的 `path`、`status`、`duration_ms`、`blocked`、`reason`、`task`）。不包含任何 API key、請求本文、查詢字串或模型文字。

## 最小命令

```sh
magpie-rust init --upstream http://127.0.0.1:8080   # 寫入 ~/.config/magpie-rust/magpie-rust.env 和 Codex、OpenCode 設定
magpie-rust serve                                   # 監聽 http://127.0.0.1:8787
```

把用戶端的 base URL 指向 `http://127.0.0.1:8787`（Codex 和 OpenCode 用 `http://127.0.0.1:8787/v1`）。三種用戶端的具體設定見 [連接用戶端](#clients)。上游網址不要帶 `/v1`，用戶端路徑和查詢字串會接在上游基底網址之後。

<a id="clients"></a>

## 連接用戶端

只設定可信任的網址。每次嘗試都會轉送原始請求本文及 Authorization 或 x-api-key。無遙測。

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

將 `magpie-rust init` 生成的設定複製到 Codex 目錄。

```sh
cp ~/.config/magpie-rust/codex.config.toml "${CODEX_HOME:-$HOME/.codex}/magpie-rust.config.toml"
export OPENAI_API_KEY=sk-...
codex --profile magpie-rust
```

`codex.config.toml` 的內容如下。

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

也可以把以下 `provider.magpie-rust` 合併到專案的 `opencode.json`。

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

透過 `magpie-rust init --model <name>` 為 Codex 和 OpenCode 選擇上游支援的模型。2026-12-22 已用 Claude Code 2.1.332、codex-cli 0.179.0、opencode 1.19.6 分別透過本地 mock 完成含工具呼叫的流式對話，見 [請求回放](tests/clients.rs)。

| 用戶端 | 設定任務請求頭 |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

## 設定示例

參數優先順序為 CLI 參數、`MAGPIE_RUST_*` 環境變數、設定檔（`$MAGPIE_RUST_CONFIG`，預設 `~/.config/magpie-rust/magpie-rust.env`）：

```sh
export MAGPIE_RUST_UPSTREAM=http://127.0.0.1:8080
export MAGPIE_RUST_LISTEN=127.0.0.1:8787
export MAGPIE_RUST_MAX_TASK_REQUESTS=16
export MAGPIE_RUST_DUPLICATE_WINDOW_MS=2000
magpie-rust serve
```

| CLI 參數 | 環境變數 | 預設值 |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | 必填 |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off`（預設直連；支援 `env`、`off` 或 `http://`/`https://` 代理 URL，不含 SOCKS；本機回送位址永遠略過代理，`up` 會持久化此設定） |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000（0 表示關閉） |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

任務級預算需要請求帶上 `X-Magpie-Task-Id`。識別碼由 1 到 64 個 ASCII 字母、數字、點、連字元或下劃線組成，無效識別碼返回 400。

```sh
curl -s http://127.0.0.1:8787/v1/chat/completions \
  -H "Authorization: Bearer $YOUR_KEY" \
  -H "X-Magpie-Task-Id: refactor-42" \
  -H "Content-Type: application/json" \
  -d '{"model":"local","messages":[{"role":"user","content":"hi"}]}'
```

## 預設本機繫結

預設監聽 `127.0.0.1:8787`，只接受本機連線。埠被佔用時會提示改用 `--listen`；傳 `--listen 127.0.0.1:0` 可讓系統分配埠。如需監聽其他地址，必須顯式設定 `--listen`。閘道本身沒有身分驗證，繫結到非回送位址前請自行評估風險。

## 隱私邊界

- Magpie-Rust 不讀取金鑰檔案。`Authorization` 或 `x-api-key` 由用戶端請求頭傳入，並原樣轉發給上游。
- stderr 日誌只記錄時間、路徑、狀態碼、估算位元組、嘗試次數、錯誤原因和回應用量，不記錄查詢字串、請求本文、`Authorization`、`x-api-key`、原始任務識別碼和模型文字。
- 任務與用戶端認證資訊（`Authorization` 和 `x-api-key`）繫結隔離，回應統計用程序內編號關聯任務。
- 閘道只向 `--upstream` 指定的地址發請求，沒有遙測，也沒有其他外部連線。

## 行為說明

- **單請求預算**：按請求本文位元組計量。正常轉發的回應帶 `x-magpie-estimate-bytes` 和 `x-magpie-limit-bytes`。超限返回 400 和 `x-should-retry: false`（Messages、Chat Completions、Responses 的 POST 請求本文超限時返回 413），錯誤 JSON 含可讀的 `error.message`（說明該調哪個參數）以及 `reason`、`estimate`、`limit` 和 `unit`。返回 400 而不是 429，是因為 Claude Code、Codex 和 OpenCode 會把 429 當作上游限流反覆重試或隱藏原因。沒有 Content-Length 時，拒絕回應裡的位元組估算是已知下界。
- **任務預算**：同一任務的併發請求共用累計請求次數和請求本文位元組額度。額度在連線上游前扣除，連線失敗後不退回。被預算或重複檢測拒絕的請求不計入額度。超限時 `reason` 為 `task_requests_exceeded` 或 `task_input_bytes_exceeded`。
- **重複阻斷**：摘要由方法、路徑與查詢字串、用戶端認證資訊（`Authorization` 和 `x-api-key`）、任務身份和原始請求本文組成。視窗從首次收到該摘要時起算，達到 `--max-identical-requests` 後返回 400（`duplicate_request`）。最多跟蹤 4096 個活躍摘要，容量用盡時返回 `duplicate_tracker_capacity`。
- **重試**：只有上游連線失敗會重試，次數同時受 `--max-attempts` 和 `1 + --retries` 約束，耗盡後返回帶計數的 502。最终最後上游的 HTTP 錯誤碼和回應體原樣轉發。
- **SSE 保護**：逐事件轉發，保留原始位元組順序。如果某個 choice 以 `tool_calls` 結束但沒有可用的工具增量，閘道會丟棄該結束事件，並以回應體錯誤中斷連線（`empty_tool_calls`）。上游中途斷開也會以回應體錯誤傳給用戶端。串流開始後不再重試。
- **用量統計**：stderr 的 `response_usage` 事件記錄寫出的回應體位元組數、回應是否完整、上游報告的 token，以及任務累計值。缺失欄位記為 `null`。輸出位元組和 token 只做統計，不參與額度判斷。

## 當前限制

- 所有狀態只存在程序記憶體中，重啟即清零。最多接納 4096 個任務。
- 預算單位是請求本文位元組，不是 token，也不是金額。
- JSON 用量解析最多檢查 1 MiB 未壓縮回應體。SSE 要求未壓縮，且單一事件不超過 1 MiB，壓縮的 SSE 會返回 `unsupported_sse_encoding`。
- 重新啟動會清空記憶體，最多 4096 個任務及 4096 個有效摘要。無內建驗證或負載平衡。
- 不是 Magpie 的完整替代品。

<a id="help"></a>

## 故障排查

| stderr / HTTP | 原因和處理方法 |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | 未指定上游。執行 `magpie-rust init --upstream <URL>` 或設定 `MAGPIE_RUST_UPSTREAM`。 |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | 連接埠被佔用。停止其他程序，或使用 `--listen 127.0.0.1:<port>` 並更新用戶端地址。 |
| `drop the trailing /v1: clients already send /v1/... paths` | 刪除上游地址末尾的 `/v1`。 |
| stderr `upstream_unreachable` at start; client shows `502 Magpie-Rust: could not connect to the upstream ...` | 啟動上游或修正 `--upstream`，需要重試時使用 `--retries 2 --max-attempts 3`。 |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | 其他路由返回 400。壓縮會話或調高 `--max-request-bytes`（最高 64 MiB）。Claude Code 首輪就約 90 KB。 |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | 更換 `X-Magpie-Task-Id`，或調高 `--max-task-requests` / `--max-task-input-bytes`。 |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | 2 秒內提交了 4 次相同請求。檢查重試迴圈，調高 `--max-identical-requests` 或用 `--duplicate-window-ms 0` 關閉檢測。 |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | 檢查任務識別碼是否合法，確保請求頭只傳送一次。 |

<a id="performance"></a>

## 閘道額外負擔

在自己的硬體與建置環境下本機實測原生回環轉發開銷（不含模型推論、跨協定橋接、桌面端介面與手機端）：

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

[`examples/overhead.rs`](examples/overhead.rs) 會在同程序內啟動立即回應的本機 mock 上游（約 4 KiB JSON 請求本文並攜帶 `x-api-key`，串流情境回傳含 20 個文字增量的 Anthropic 風格 SSE，每則事件獨立分塊），對比直連與經 Magpie-Rust 轉發的表現：延遲以預設參數做 200 次預熱 + 2,000 次序列請求；吞吐以 32 併發持續 5 秒並加 `--duplicate-window-ms 0`（預設重複偵測在 2 秒視窗內最多記錄 4,096 個不同請求本文，超限會依設計回傳 `duplicate_tracker_capacity`）。實際數值取決於硬體、系統與建置版本。

**歷史發行紀錄：** [v0.4.0 本機測量](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 本機驗證](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS arm64 驗證（空閒 RSS 4.6 MiB）](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI 大小驗證** · macOS arm64 CLI 檔案大小（位元組），比值取整。比較解壓縮後的程式和上游獨立執行檔。

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI 大小驗證](docs/migration.md#cli-size-check)

## 測試

```sh
cargo test --offline --locked
```

`tests/gateway.rs` 中的整合測試只連線本機 mock 上游。依賴下載後，測試不需要網際網路或模型。

## 官網

靜態官網在 [`site/`](site/index.html)，使用內嵌 CSS 和[本地語言包](site/languages.js)，不載入外部字型或第三方腳本。[Pages workflow](.github/workflows/pages.yml) 會連同 logo、favicon、hero、終端機示範、桌面端截圖和 [`assets/social-preview.png`](assets/social-preview.png) 一起釋出。

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

## 常見問題（FAQ）

<details>
<summary><strong>接入後會改壞我的 Claude Code / Codex / OpenCode 原設定嗎？如何一鍵無損還原？</strong></summary>

不會。`magpie-rust connect` 在修改任何設定檔前都會先寫入無損的 `.magpie-rust.bak` 備份，並建立 `.magpie-rust.json` 標記（接入前請先關閉對應的用戶端）。執行 `magpie-rust disconnect all` 即可逐位元組還原原始設定，或直接刪除本次新建的檔案。若接入後你又手動編輯了該檔案，Magpie-Rust 會主動提醒而不會覆寫你的修改。

</details>

<details>
<summary><strong>OpenAI ↔ Anthropic 跨協定橋接或 503 容錯移轉會混用、外洩 API Key 嗎？</strong></summary>

絕不會。同協定透傳會把原始 `Authorization` 或 `x-api-key` 原樣送往對應上游；跨協定橋接（`/bridge/v1/*`）與跨協定 `503` 切換**絕不**把一家廠商的憑證轉送給另一家廠商，必須透過 CLI 參數或環境變數明確提供獨立的 `--anthropic-api-key`（`MAGPIE_RUST_ANTHROPIC_API_KEY`）或 `--openai-api-key`（`MAGPIE_RUST_OPENAI_API_KEY`）。獨立金鑰不會寫入 `magpie-rust.env`，也不會出現在 `/api/status` 或 stderr 日誌中。

</details>

<details>
<summary><strong>手機熔斷開關需要雲端伺服器或帳號嗎？</strong></summary>

不需要，完全在區域網路內運作。搭配的 `companion.py` 僅於本機區網提供 HTTPS（`:9443`）服務，透過手機信任的本機憑證與 120 秒一次性 QR 碼或連結配對（24 小時 `HttpOnly` 工作階段，手機端不儲存任何模型 API Key）。閘道本體始終監聽 `127.0.0.1:8787`，且手機端預設唯讀，只有在明確指定 `--control-dir` 時才啟用暫停與恢復控制。

</details>

<details>
<summary><strong>與 Magpie 相比，為什麼只做精簡核心？</strong></summary>

閘道可提供已設定的模型清單，並將群組名稱改寫為選定的上游模型。

</details>

<details>
<summary><strong>為什麼本機攔截回傳 HTTP 400 而不是 429？</strong></summary>

因為 Claude Code、Codex 與 OpenCode 會將 `429` 視為上游限流而反覆重試或隱藏原因；回傳 `400` 搭配 `x-should-retry: false` 能讓用戶端立刻停止並直接顯示可調整的參數名稱。CLI 執行檔（`magpie-rust`）、設定目錄（`~/.config/magpie-rust/`）與 `.magpie-rust.bak` 備份副檔名已全面統一，首次執行自動遷移舊版設定。

</details>

## 文件導覽

| 文件 | 說明 |
| --- | --- |
| [發行說明（`v0.14.22`）](docs/releases/v0.14.22.md) | 原生 MCP 路由/Hub/按需發現/pin/probe、`mcp-client` 與 OpenWork、桌面端擴充、選用本機 Bun 宿主、台帳驗證與升級/回退步驟 |
| [變更紀錄（CHANGELOG）](CHANGELOG.md) | 各版本完整更新歷程 |
| [遷移與驗證指南](docs/migration.md) | 執行模式、功能對照（`v0.14.11` vs `yetone/magpie v0.1.7847`）、本機測試、還原步驟與 CLI 大小驗證 |
| [MCP 路由與 Hub](docs/mcp.md#中文) | stdio 路由、依用戶端策略、`--probe`、`pin`、[回送 Hub](docs/mcp-hub.md) 與 [按需發現](docs/mcp-on-demand.md) |
| [MCP 用戶端接線與 OpenWork](docs/mcp-client.md) | 6 用戶端（含 OpenWork）防衝突 `mcp-client` 接線/移除與選用唯讀 DeskDive 設定片段 |
| [本機 Bun 外掛與中介軟體](docs/plugin-host.zh-CN.md) | 按需 Bun 中介軟體、[工具宿主與獨立切版/回退](docs/plugin-host.md)、[供應商宿主](docs/plugin-provider-host.md)、[Worker 重用](docs/plugin-reuse-experiment.md) 與 [原版橋接](docs/plugin-bridge.md#中文) |
| [桌面端擴充面板](docs/desktop-extensions.md#中文) | 離線擴充管理入口、行內二次確認、點擊式連線檢查與 CLI 契約 |
| [架構說明](docs/architecture.md) | 請求流程、護欄機制、橋接邊界與暫停門控設計 |
| [部署指南](docs/deployment.md) | 預編譯安裝、Docker Compose、健康檢查與隔離參數 |
| [支援矩陣](docs/support-matrix.md) | 已驗證平台、用戶端版本與功能涵蓋範圍 |
| [Android 簽章說明](mobile/android/SIGNING.md) | 離線發佈簽章、固定憑證指紋與雜湊驗證步驟 |
| [安全政策](SECURITY.md) | 威脅模型、憑證邊界與漏洞回報方式 |
| [貢獻指南](CONTRIBUTING.md) | 開發流程、程式風格與 PR 檢查清單 |

## 歡迎貢獻與社群

非常歡迎提交 PR——不論是新增更多 AI 寫程式用戶端的一鍵接線支援、補齊跨協定轉換與 SSE 邊界測試，或改善 8 語文件。

送出 PR 前，請先在本機執行驗證指令：

```sh
cargo fmt --check && cargo test --locked
```

- 歡迎到 [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions) 分享設定與討論使用經驗。
- 回報問題或提出功能建議請前往 [GitHub Issues](https://github.com/wnzai/magpie-rust/issues)。
- [回報問題](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [建議功能](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [開放的 PR](https://github.com/wnzai/magpie-rust/pulls)
- 詳細協作方式請參閱 [`CONTRIBUTING.md`](CONTRIBUTING.md)。

## 相關專案與致謝上游

> Magpie-Rust 是獨立的 Rust 專案，與 [yetone/magpie](https://github.com/yetone/magpie) 無官方隸屬關係，也未獲其背書。

更多由 [@wnzai](https://github.com/wnzai) 開源的 Rust 與 AI Agent 工具：

- **[UnRattle](https://github.com/wnzai/unrattle)**（[unrattle.online](https://unrattle.online/)）— 將 Anthropic Rattle 語言（`.rt`）毫秒級轉換為標準 Rust Cargo 專案（瀏覽器免安裝 WASM + 離線 CLI）。
- **[Curtain](https://github.com/wnzai/curtain)** — 看清並遮蔽電腦操控 Agent 在你 Mac 螢幕上看到的內容（Skydive / Claude Computer Use 本機稽核與打碼防護層）。
- **[Parachute](https://github.com/wnzai/parachute)** — 傳給 AI 前在本機為隱私文字與截圖自動打碼，並掃描網頁隱藏指令。
- **[PortaPlug](https://github.com/wnzai/portaplug)** — 將 OpenAI/Codex 外掛無縫轉換並執行於 Claude Code / Cursor / OpenCode。

社群友站 · [LINUX DO](https://linux.do/)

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

### **覺得實用，順手點個 ⭐ Star 支持一下！**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT 授權 · 純 Rust · 零遙測 · 獨立開源專案，與 yetone/magpie 無隸屬關係 · 由 <a href="https://github.com/wnzai">@wnzai</a> 維護</sub>

</div>

## 授權條款

[MIT](LICENSE)
