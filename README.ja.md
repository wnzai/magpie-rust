<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · **日本語** · [한국어](README.ko.md) · [Español](README.es.md) · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=ja">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**コーディングエージェントのための Rust 製シートベルト。**

<a href="https://wnzai.github.io/magpie-rust/?lang=ja#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · コーディングエージェントのための Rust 製シートベルト。 429 → 200 · MCP" />
</picture>
</a>

### **午前 2 時。Claude Code は `429` で停止。別のエージェントは再試行の繰り返し。**

サブスクを優先し、API キーを予備に。レート制限時の切り替え、タスクごとの上限設定、スマホからの新規リクエストの一時停止に対応します。

**CLI** `7.78 MiB` · **待機時**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>ローカル計測 · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ 429 をシミュレート](https://wnzai.github.io/magpie-rust/?lang=ja#live-demo)** · **[🌐 公式サイト](https://wnzai.github.io/magpie-rust/?lang=ja)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[Calc で MCP を試す](docs/calc-quickstart.md) · [初回起動と警告](docs/first-run.md)**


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

<a href="https://wnzai.github.io/magpie-rust/?lang=ja#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Magpie-Rust インタラクティブステージ（シミュレーション）：エージェントの provider/model 割当、429 フェイルオーバー、プロファイル切替、クォータバー、ループ遮断、スマホ PAUSE ボタン。" />
</picture>
</a>


<p>公式サイトのシミュレーションデモ（ローカル接続・課金なし）— <a href="https://wnzai.github.io/magpie-rust/?lang=ja#live-demo">ブラウザで今すぐ試す ↗</a></p>

<p>Magpie-Rust は独立した Rust プロジェクトです。<a href="https://github.com/yetone/magpie">yetone/magpie</a> の公式プロジェクトではなく、提携や承認もありません。</p>

</div>

### Magpie-Rust を選ぶ理由

Claude Code、Codex、OpenCode、Gemini CLI で API キー、ローカルモデル、対応する OAuth アカウントを使えます。

| 利用シーン | 🦀 **Magpie-Rust** | 試す |
| :--- | :--- | :--- |
| **個別のプロバイダー編集** | 他の設定を保ったまま 1 件だけ更新。 | [`provider update`](docs/provider-edit.md) |
| **プラグインの移行** | ソースとハッシュを確認し、審査したバージョンのみ承認。 | [`plugin host inspect`](docs/plugin-host.md) |
| **6 種類の MCP クライアント** | 接続前にプロジェクトの変更を確認。 | [`mcp-client preview`](docs/mcp-client.md) |
| **サブスクのレート制限** | 対応するサブスクを優先し、API キーをフェイルオーバー先に設定します。従量課金先の利用には料金が発生します。 | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=ja#live-demo) |
| **エージェントが同じ処理を繰り返す** | 重複リクエストをブロック。`X-Magpie-Task-Id` でタスクごとにリクエスト数と入力バイト数を制限できます。 | [X-Magpie-Task-Id](docs/architecture.md) |
| **スマホから一時停止** | 同じ LAN にあるペアリング済みのスマホで新規リクエストを止められます。処理中のリクエストは完了できます。 | [Android](mobile/android/SIGNING.md) |

グループに予備の接続先があれば HTTP 429 で切り替えられます。既定では 503 を返した POST を別のプロバイダーに再送しません。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="エージェント → 127.0.0.1:8787 の magpie-rust → 429 自動切替・OpenAI ↔ Anthropic ブリッジ・スマホ遮断を備えたプロバイダープール。" width="960" />
</picture>

## MCP とローカルプラグイン · v0.14.11

6 種類のクライアントを Bun なしで MCP に接続。確認済みのツール、Chat プロバイダー、ミドルウェアの実行には Bun を別途インストールします。

**[→ Claude Code・OpenWork で Calc を試す](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>OpenWork と Calc の設定例</strong></summary>

- **Rust/Tauri ネイティブ MCP・クライアント配線（Bun/Node 不要）:** 空の登録で起動する stdio ルーター（`mcp serve`）、任意のループバック HTTP セッション（`mcp hub`）、`--on-demand` 発見、読み取り専用 `mcp doctor --probe`、`mcp pin` 変化遮断、OpenWork を含む 6 クライアント向け競合回避 `mcp-client` 配線（自動承認フラグなし）、オフライン対応のデスクトップ **Extensions** タブ。
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP ルーター](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [オンデマンド発見](docs/mcp-on-demand.md) · [クライアント配線・OpenWork](docs/mcp-client.md) · [デスクトップ Extensions](docs/desktop-extensions.md)
- **任意のローカル Bun ホスト（`plugin host`・既定で無効）:** 別途インストールした Bun が必要（OS ユーザー権限で実行、サンドボックスではない）。SHA-256 で精査・承認（`inspect` → `trust` → `enable`）し、Magpie-Rust 本体を更新せず `unpack`/`update`/`rollback` で独立切替・復元できます。OpenCode ツールプラグイン（`plugin host mcp`）、API キーまたは対応する OAuth を使う Chat/Responses/SSE プロバイダー（`plugin host serve`）、オフライン `cases.json` 検証（`check-middleware`）、フォアグラウンド `POST /v1/chat/completions` ミドルウェア（`serve --middleware`）に対応。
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
  [ローカル Bun プラグイン/ミドルウェア](docs/plugin-host.md) · [プロバイダーホスト](docs/plugin-provider-host.md) · [ワーカー再利用](docs/plugin-reuse-experiment.md)
- **本家 Magpie ループバックブリッジ:** 未対応の認証方式、管理対象アカウント/自動更新、完全な `moejs`/`magpie.hooks`、GUI ページ、Library 同期が必要な場合のみ併用してください。[プラグインブリッジ](docs/plugin-bridge.md)

</details>

アップグレード・台帳検証・ダウングレード手順は [v0.14.23 リリースノート](docs/releases/v0.14.23.md) を参照してください。

更新後に古いゲートウェイが稼働中なら、status、doctor、up がバージョンの不一致を通知します。`magpie-rust down && magpie-rust up` で再起動してください。Homebrew 7 ではインストール前に `brew trust wnzai/tap` を実行します。

### 移行できる機能

Magpie-Rust v0.14.11 と yetone/magpie v0.1.7847 を比較します。純 Rust の MCP ルーター/Hub、OpenWork 対応 `mcp-client` 配線、デスクトップ拡張 UI、および任意のローカル Bun ツール/Chat プロバイダー/Chat ミドルウェアホストを利用できます。未対応の認証方式、完全な JS/`magpie.hooks`、GUI ページ、Library 同期、意図ルーティングには Magpie を維持してください。

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [比較資料](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [テストの根拠](docs/migration.md)

| 機能 | 対応状況 | 移行の判断 |
| --- | --- | --- |
| API キーとモデル | 対応 | 対応する Anthropic Messages、OpenAI Chat と Responses のプロバイダー、キープール、モデル一覧、`quotaGroups` を取り込めます。除外された項目を確認してください。デスクトップ版または `provider update` でプロバイダーを個別に編集できます。 [↗](docs/provider-edit.md) |
| クライアント設定 | 一部対応 | HTTP ゲートウェイは上記 4 種類の CLI 連携に対応。`mcp-client` は OpenWork を含む 6 クライアント（`openwork`/`opencode`/`claude`/`codex`/`gemini`/`cursor`）の MCP 配線に競合回避・自動承認なしで対応します。Pi 等は Magpie を維持してください。 [↗](docs/mcp-client.md) |
| グループルーティング | 一部対応 | 単層のグループを作り直します。`order` は `failover` に、`rotate` は `round-robin` に変更し、`usage` と `pace` の設定を確認します。`smart`、入れ子、意図分類は未対応です。 |
| OAuth とサブスクリプション | 一部対応 | Codex、Claude、Gemini の認証情報を取り込めます。モデルとプロトコルを確認します。Copilot には Magpie を使います。 |
| プロバイダープラグイン | 一部対応 | ローカル Bun ホストは API キーに対応しています。対応プラグインでは `plugin host login` でログインし、次に `plugin host serve --oauth` で保存済みセッションを読み込んでサービスを開始します。v0.14.13 macOS arm64 で別途、次の原版パッケージの模擬認証を検証しました：`doubao-work`、`kimi-work`、`workbuddy`。 [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| ゲートウェイのミドルウェア | 一部対応 | ネイティブ `block-patterns`、オフライン `cases.json` 検証（`check-middleware`）、および任意のフォアグラウンド Bun `serve --middleware`（ループバック直接 `POST /v1/chat/completions` のプレーンテキスト `request`/`response`/`both`/`event` のみ）。`moejs` 全体やツール引数書き換え・他プロトコル・`magpie.hooks` は Magpie が必要です。 [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| プラグインツールと拡張 | 一部対応 | 任意のローカル Bun `plugin host mcp` が精査済み OpenCode ツールプラグインを MCP stdio で実行し、SHA-256 承認と独立した `unpack`/`update`/`rollback` に対応します。`skills:read` は `plugin host skills --help` で明示的に許可できます。組み込み Agent アダプターとオフラインページはパッケージとプラットフォームに依存します。共有 JS セッションとランタイム拡張はありません。先に `magpie-rust plugin check --help` (main) を確認し、検出結果だけで実行可能とは判断しないでください。 [↗](docs/plugin-host.md) |
| クライアントプラグイン | 未対応 | Library による Claude プラグインや Pi パッケージの同期はありません。クライアントの拡張は個別に管理します。 |
| MCP とライブラリ | 一部対応 | 純 Rust の `mcp serve` stdio ルーター、任意ループバック `mcp hub`、`--on-demand`、`mcp doctor --probe`、`mcp pin`、6 クライアント `mcp-client`（OpenWork 含む）、デスクトップ Extensions タブを提供。MCP OAuth、SSE 転送、LAN/リモート MCP 共有、Library/スキル同期は非対応です。 [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| 共有と同期 | 一部対応 | LAN の利用者キーに日単位のトークンと月単位の米ドル上限を設定できます（`mcp hub` はループバック限定）。リモート設定と WebDAV や S3 の同期には Magpie を使います。 |

### クライアントを一つ試す

Claude Code を終了し、取り込みのプレビューと警告を確認します。既存の設定をバックアップし、対応プロバイダーを取り込んで自分のモデル ID でグループを作成します。対応するログイン情報もコピーされる場合があります。除外するには `--no-logins` を指定します。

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

切断するとクライアントの設定を復元します。接続後の編集は先に調整してください。取り込んだ設定は残ります。

```sh
magpie-rust disconnect claude
```

今回起動したゲートウェイを他のクライアントが使っていない場合のみ、`magpie-rust down` を実行します。

> ログイン済みの CLI から `magpie-rust auth import codex` で OAuth 認証情報を取り込めます（`claude`、`gemini` にも対応）。トークンは `~/.config/magpie-rust/magpie.json`（Unix では 0600）に保存されます。状態は `magpie-rust auth status` で確認し、アカウントで利用可能なモデルを選択してください。例 `magpie-rust codex codex-oauth/gpt-5.6-luna`。

<details>
<summary><strong>シミュレーターまたはローカルテストで確認</strong></summary>

### リクエストを試す · 実際のゲートウェイと模擬サーバー

テストでは `POST /v1/messages` のモデル `group/safe-g` を `p1/m1` に送信します。429 の場合は `p2/m2` が 200 と `x-magpie-provider: p2` を返します。503 の場合はクライアントに 503 を返し、予備への送信は 0 件です。有料の接続先への切り替えには費用がかかる場合があります。

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>その他のインストール方法と 3 プロバイダーの設定例</strong></summary>

### 1 行でインストール

Windows x64 では CLI の ZIP またはデスクトップ版の MSI をダウンロードし、インストール前にチェックサムを照合します。

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# アカウントを追加（キーは環境変数のみ）
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# プランをまたぐフェイルオーバーグループ
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# エージェントを割り当てて保存
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# 起動、診断、使用量台帳を確認
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

macOS arm64 / x86_64 · Linux x86_64 対応。スクリプトが `.sha256` を検証し、`magpie-rust` を `~/.local/bin` にインストールします（`PATH` に未登録の場合は `export PATH="$HOME/.local/bin:$PATH"` を実行）。Windows は Releases から `.zip` を取得してください。

</details>

[リリースノート](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [未解決の Issue](https://github.com/wnzai/magpie-rust/issues) · [未マージの PR](https://github.com/wnzai/magpie-rust/pulls) · [貢献ガイド](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 AI エージェントに任せる

> github.com/wnzai/magpie-rust から magpie-rust をインストールし（`brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` またはチェックサム検証スクリプト）、`magpie-rust provider add` でプロバイダーを追加、フェイルオーバーグループを作成、`magpie-rust claude group/<name>` でエージェントを割り当て、`magpie-rust up` と `magpie-rust doctor` を実行し、有料リクエストを送らずに `magpie-rust quota` を表示してください。

### ダウンロード（v0.14.22）

| macOS | Windows | Linux | Android 遮断端末 |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **macOS デスクトップ版** · macOS では、まず同じリリースの `SHA256SUMS.txt` と DMG の SHA-256 を照合してください。DMG は未署名です。マウント後、内部の `.app` に対して `codesign --verify --deep --strict` を実行します。アプリと 2 つの実行ファイルは ad-hoc 署名のみで、Apple Developer ID による署名も Apple の公証もありません。この署名は開発者の身元を証明できず、Gatekeeper が起動を許可する保証もありません。
>
> スクリプトはマウント前に DMG を `SHA256SUMS.txt` と照合し、既存の設定を保持します。[macOS の検証手順](docs/deployment.md#macos-desktop-dmg)をご覧ください。
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **更新の確認**　CLI では `magpie-rust update` を実行します。デスクトップでは **設定 → アップデート**、Android では **Check for updates** を選択します。自動確認は `magpie-rust update --auto off`、`MAGPIE_RUST_NO_UPDATE_CHECK=1` またはアプリの設定で無効にできます。

> [!NOTE]
> **注記：** サイトの対話デモ、GIF、スクリーンショットはシミュレーション／モックデータを使用しており、あなたのマシンへの接続や課金 API 呼び出しは行いません。実ゲートウェイとローカルモックの検証は [ローカル検証](docs/migration.md#try-it-locally) を参照してください。

## クライアントの接続と設定の復元

設定済みのモデル一覧を提供し、グループ名を選択した接続先のモデル名に書き換えられます。

デスクトップと CLI は同じ接続設定を使います。クライアントを終了してから接続すると、各ファイルに .magpie-rust.bak と .magpie-rust.json が付きます。解除すると元のバイト列を復元し、新規ファイルは削除します。変更があれば手動で統合してください。doctor はポート、TCP 遅延と接続設定を確認します。隔離には --home DIR を使います。

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | 環境変数 | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Anthropic 転送専用の独立キー（CLI／環境変数のみ、`magpie-rust.env` には未保存） |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | OpenAI 転送専用の独立キー（CLI／環境変数のみ、`magpie-rust.env` には未保存） |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | 非空の `Idempotency-Key` を持つ POST の安全フェイルオーバーを許可 |

接続失敗、429、明示的なクォータ枯渇（402/422）で切り替えることがあります。POST の 5xx やタイムアウトで処理結果が不明な場合は --shared-idempotency と共通の Idempotency-Key を使うか、--failover-on-5xx を明示的に指定します。再送には費用がかかる場合があります。

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md) · [v0.14.23 リリースノート](docs/releases/v0.14.23.md)


- **利用上限** — 本文のバイト数をリクエストごとに、合計バイト数と回数を X-Magpie-Task-Id ごとに制限します。HTTP 400（Messages・Chat Completions・Responses の POST 本文が大きすぎる場合は 413）の error.message に変更すべき引数を示し、reason、estimate、limit を返します。
- **重複の防止** — メソッド、パス、クエリ、認証情報、タスク、本文が同じリクエストが一定期間内の上限を超えると、転送前に拒否します（duplicate_request）。
- **JSON / SSE** — JSON と SSE はバイト順を維持します。ツールの差分がないまま tool_calls で終了した場合や転送先との接続が切れた場合はエラーで終了し、配信開始後は再試行しません。

> 上限はリクエスト数と本文のバイト数で判定します。出力バイト数と報告されたトークン数は統計専用です。推定値は請求額や削減額を示すものではありません。 再起動でリセットされ、最大 4096 タスクと 4096 件のダイジェストを保持します。組み込み認証と負荷分散はありません。



<a id="start"></a>

## クイックスタート

### 1. インストール

Linux x86_64 · macOS arm64 — 最新リリースを .sha256 で検証して ~/.local/bin にインストールします。

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
magpie-rust --version
```

必要に応じて表示された `export PATH=...` で `~/.local/bin` を追加してください。バージョン指定は `... | sh -s -- v0.14.22`

Windows x86_64 — ZIP と .sha256 をダウンロードし、Get-FileHash で検証します。 [デプロイ手順](docs/deployment.md#install-a-github-release)

安定版 Rust と Cargo でソースからビルド — `cargo install --locked --git https://github.com/wnzai/magpie-rust`

### 2. 設定と起動

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init` は `~/.config/magpie-rust/magpie-rust.env` と同じ場所に Codex プロファイルと OpenCode 設定を作成し、次の手順を表示します。クライアントが `/v1/...` を送るため、ベース URL の末尾に `/v1` は不要です。`magpie-rust serve` はリクエストごとに JSON を 1 行 stderr に出力します。

`http://127.0.0.1:8787` · `curl http://127.0.0.1:8787/healthz` — GET /healthz の 200 ok はゲートウェイの稼働のみを示し、転送先や認証情報は検証しません。

設定済みのモデル一覧を提供し、グループ名を選択した接続先のモデル名に書き換えられます。



### 3. クライアント接続

信頼できる転送先のみ指定してください。各転送先に元の本文と Authorization または x-api-key が送られます。テレメトリはありません。

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

生成されたプロファイルを Codex の設定ディレクトリにコピーします。

```sh
cp ~/.config/magpie-rust/codex.config.toml "${CODEX_HOME:-$HOME/.codex}/magpie-rust.config.toml"
export OPENAI_API_KEY=sk-...
codex --profile magpie-rust
```

`codex.config.toml`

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

または以下の `provider.magpie-rust` をプロジェクトの `opencode.json` に統合します。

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

Codex と OpenCode には転送先で使えるモデルを `magpie-rust init --model <name>` で指定します。以下の各版でローカルモックへのツール呼び出しを含むストリーミングを確認しました。

2026-12-22 · Claude Code 2.1.332 · codex-cli 0.179.0 · opencode 1.19.6 · [`tests/clients.rs`](tests/clients.rs)

### タスク別の上限

`X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` — タスクは ID と認証情報で区別します。ID がなくても本文上限と重複判定は有効です。ヘッダーは 1 回だけ送信してください。

| CLI | X-Magpie-Task-Id |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

### Docker

Compose はホストのループバック（127.0.0.1:8787）にのみ公開します。コンテナから届く転送先を指定し、外部公開前に認証と TLS を追加してください。

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

[デプロイ手順](docs/deployment.md) · [対応環境](docs/support-matrix.md) · [仕組み](docs/architecture.md)

## 拡張機能・MCP・任意のローカル Bun ホスト

Magpie-Rust は 3 つの実行層を明確に分離し、すべてオプトインで提供します。

- **Rust/Tauri ネイティブ層（既定・Bun/Node 不要）:** HTTP ゲートウェイ、ネイティブ [`block-patterns`](docs/block-patterns.md)、組み込み [`mcp serve`](docs/mcp.md) stdio ルーター（空の登録で起動、クライアント別 `--allow`/`--limit`、読み取り専用 `mcp doctor --probe`、`mcp pin` 変化遮断）、任意ループバック [`mcp hub`](docs/mcp-hub.md)（クライアント別トークン、`--idle` 回収、明示的 `--share-stateless`）、任意 [`--on-demand`](docs/mcp-on-demand.md) 発見（`find_tools` + `tools/list` 再取得）、6 クライアント対応 [`mcp-client`](docs/mcp-client.md)、デスクトップ **Extensions** タブ（[`desktop-extensions.md`](docs/desktop-extensions.md)）。
- **任意のローカル Bun ホスト（`plugin host`・既定で無効）:** 別途インストールした Bun を使用（OS ユーザー権限で実行、サンドボックスではない、自動ダウンロードやオンライン市場なし）。`inspect` → `trust --sha256`（無効状態で登録）→ 明示的 `enable` が必要で、Magpie-Rust を更新せずに `unpack`/`update`/`rollback --accept` で独立切替・復元できます。OpenCode ツールプラグイン（`plugin host mcp`、任意のステートレス `--reuse-idle-ms`）、API キーまたは対応する OAuth を使う Chat/Responses/SSE プロバイダー（`plugin host serve`）、オフライン `cases.json` 検証（`check-middleware`）、フォアグラウンド `POST /v1/chat/completions` ミドルウェア（`serve --middleware`）を扱います。
- **本家 Magpie ループバックブリッジ（`plugin discover`/`add`）:** 未対応の認証方式、管理対象アカウント/自動更新、完全な `moejs`/`magpie.hooks`、GUI ページ、Library 同期が必要な場合のみ併用します（[`plugin-bridge.md`](docs/plugin-bridge.md)）。
- **承認境界と OpenWork:** `mcp-client` は自動承認フラグを一切書き込みません（Claude `.mcp.json` は承認待ち、Codex は信頼済みプロジェクト必須、Gemini は `trust` 省略、任意の `mcp-client deskdive-guide` も DeskDive のローカル HUD `Confirm` を保持）。OpenWork は `--project <WORKSPACE>` のフラット `mcp` 形式のみ対応し、`runtime.sqlite` を変更せず UTF-8 BOM や混在形式を拒否します（変更後は OpenWork で **Reload engine** を実行）。

[MCP ルーター](docs/mcp.md) · [クライアント配線・OpenWork](docs/mcp-client.md) · [ループバック MCP Hub](docs/mcp-hub.md) · [オンデマンド発見](docs/mcp-on-demand.md) · [ローカル Bun プラグイン/ミドルウェア](docs/plugin-host.md) · [Bun プロバイダーホスト](docs/plugin-provider-host.md) · [ワーカー再利用](docs/plugin-reuse-experiment.md) · [本家 Magpie ブリッジ](docs/plugin-bridge.md) · [デスクトップ Extensions UI](docs/desktop-extensions.md)

<a id="desktop"></a>

## Magpie-Rust Desktop

[`app/`](app/) — Tauri 2 から同じ magpie-rust を起動・停止し、magpie-rust init と同じ設定を書き込めます。接続コマンドのコピーや上限と重複判定期間の変更も可能です。新設の **Extensions** タブ（[`desktop-extensions.md`](docs/desktop-extensions.md)）は上流未設定でもオフラインで開け、6 クライアント別の MCP 可視性とローカルプラグインの信頼変化を表示（シークレット・`argv`・ローカルパスは非表示）、有効/無効切替時のインライン確認とクリック時のみの接続確認（`mcp doctor --probe`、ツール呼び出しなし）を備えます。毎秒 GET /api/status でタスク別の利用状況、接続状態、p50/p99 レイテンシ、最近のリクエストを取得し、拒否したものは理由付きで赤く表示します。テーマは OS に連動し、上部で 8 言語を選べます。

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-ja-dark.png" />
  <img src="docs/screenshots/app-dashboard-ja-light.png" alt="Magpie-Rust Desktop v0.12.3 の実際の画面（モックのステータスで描画。実際の課金リクエストではありません）：可逆なクライアント接続、フェイルオーバー履歴、タスク別上限、ローカルで拒否したリクエスト。" width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="スマホ遮断アプリ：スマホから新規リクエストを一時停止（mock.local）" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3 の実際の画面（モックのステータスで描画。実際の課金リクエストではありません）：可逆なクライアント接続、フェイルオーバー履歴、タスク別上限、ローカルで拒否したリクエスト。</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

[macOS の検証手順](docs/deployment.md#macos-desktop-dmg)をご覧ください。 Windows のインストーラーは未署名で、SmartScreen が警告を表示する場合があります。

### ローカルビルド

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (Vitest) · `npm run screenshots` — 画面を開かずに UI を確認します。後者はモックデータを使うヘッドレス Chrome です。実バイナリの初期化、起動、状態取得、停止は `app/src-tauri` で `cargo test` を実行します。

### `GET /api/status`

クライアントと `Host` の両方がループバックの場合のみ許可し、それ以外は DNS リバインディング対策で `403` を返します。キー、本文、クエリ、モデル出力は含みません。TCP 検査は 10 秒ごと、レイテンシは転送分のみ、履歴は直近 200 件です。

- `version`, `uptime_s`, `config` (`listen`, `upstream`, 利用上限)
- `upstream` → `reachable`, `target`, `connect_ms`, `error`
- `latency` → `samples`, `p50_ms`, `p99_ms`
- `tasks` → ID → `requests`, `input_bytes` (`used` / `limit` / `remaining`), `output_bytes`, `model_tokens`
- `recent_requests` → `method`, `path`, `status`, `duration_ms`, `blocked`, `reason`, `task`
- `providers`、`groups`、`profiles`、`active_profile`、`agent_routes`、`gate`、`usage_ledger` → プロバイダープール、フェイルオーバーグループ、プロファイル、エージェントのルート、スマホ遮断状態、使用量台帳（API キーは含まない）

<a id="help"></a>

## トラブルシューティング

クライアントは 429 をレート制限と解釈して再試行したり理由を隠したりするため、拒否時は 400 を使います。 `x-should-retry: false` · HTTP 400 / 413 / 502

| stderr / HTTP | 原因と対処 |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | 設定がありません。 `magpie-rust init --upstream <URL>` · `MAGPIE_RUST_UPSTREAM` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | ポート使用中。使用中のプロセスを停止するか、ポートとクライアント URL を変更します。 `--listen 127.0.0.1:<port>` |
| `drop the trailing /v1: clients already send /v1/... paths` | 末尾の `/v1` を削除します。 `--upstream` |
| `upstream_unreachable` · stderr → `502 Magpie-Rust: could not connect to the upstream ...` | 転送先を起動するか URL を修正します。接続再試行の例 `--upstream` · `--retries 2 --max-attempts 3` |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | ほかのルートでは 400 です。会話を要約するか上限を上げます（Claude Code の初回だけで約 90 KB）。 `--max-request-bytes` ≤ 64 MiB |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | タスク上限に達しました。新しい ID を使うか上限を上げます。 `X-Magpie-Task-Id` · `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | 2 秒で同じ本文を 4 回受信。再試行ループを調べ、上限を上げるか検査を無効にします。 `--max-identical-requests` / `--duplicate-window-ms 0` |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | ヘッダーの値と重複を確認します。 `X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` |

<a id="performance"></a>

## 実測結果

お使いのハードウェアとビルドで、ネイティブなローカル転送オーバーヘッドを再現測定できます（モデル推論、プロトコル変換、デスクトップ UI、コンパニオンは含みません）：

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

[`examples/overhead.rs`](examples/overhead.rs) は同一プロセス内で即時応答するローカル HTTP モック（約 4 KiB の JSON 本文 + `x-api-key`、ストリーミングは 20 件のテキスト差分を含む Anthropic 形式 SSE をイベントごとにチャンク送信）に対し、直結と Magpie-Rust 経由を比較します。遅延は既定設定で 200 回の予熱後に 2,000 回逐次実行し、スループットは 32 並列で 5 秒間、`--duplicate-window-ms 0` を指定して測定します（既定の重複検出は 2 秒に 4,096 種類までで、`duplicate_tracker_capacity` を返します）。結果はハードウェア・OS・ビルドに依存します。

**過去のリリース記録：** [v0.4.0 ローカル測定](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 ローカル検証](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS arm64 検証（待機 RSS 4.6 MiB）](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI サイズの確認** · macOS arm64 の CLI のバイト数と丸めた比率です。展開したバイナリと上流の単体実行ファイルを比較します。

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI サイズの確認](docs/migration.md#cli-size-check)

## 設定

設定の優先順位（高い順） — CLI → `MAGPIE_RUST_*` → `$MAGPIE_RUST_CONFIG` (`~/.config/magpie-rust/magpie-rust.env`, `KEY=VALUE`) · `magpie-rust serve --help`

| オプション | 環境変数 | 既定値 |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | 必須 |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off`（既定は直接接続。`env` で `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` を使用、または `http://`/`https://` URL を指定。SOCKS 非対応、ループバックは常に除外、`up` で永続化） |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0 で無効) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

## プライバシーと制限

- stderr の JSON ログ（request、response_usage）にクエリ、本文、プロンプト、モデル出力、認証情報、生のタスク ID は残しません。
接続失敗、429、明示的なクォータ枯渇（402/422）で切り替えることがあります。POST の 5xx やタイムアウトで処理結果が不明な場合は --shared-idempotency と共通の Idempotency-Key を使うか、--failover-on-5xx を明示的に指定します。再送には費用がかかる場合があります。
- 使用量の解析対象は非圧縮 JSON の先頭 1 MiB までです。SSE は各イベント最大 1 MiB で、圧縮時は unsupported_sse_encoding を返します。
- HTTP → `x-magpie-estimate-bytes`, `x-magpie-limit-bytes` · `X-Magpie-Task-Id` → `x-magpie-task-requests`, `x-magpie-task-input-bytes`
- HTTP 400 → `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, `duplicate_tracker_capacity`
- HTTP 413 → Messages・Chat Completions・Responses の POST での `request_bytes_exceeded`
- [简体中文](README.zh-CN.md)

## テスト

```sh
cargo test --offline --locked
```

依存関係の導入後はモデルやネット接続なしで実際のクライアントのリクエストを再生できます。 [`tests/gateway.rs`](tests/gateway.rs) · [`tests/clients.rs`](tests/clients.rs)

## 静的サイトと画像の再生成

[`site/`](site/index.html) · [`languages.js`](site/languages.js) · [GitHub Pages](.github/workflows/pages.yml) · [`assets/`](assets) · [`social-preview.png`](assets/social-preview.png)

外部フォント、外部スクリプト、トラッカーは使用していません。

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

- `python3 scripts/brand/hero.py`
- `python3 assets/brand/src/build.py` ([assets/brand](assets/brand/README.md))
- `python3 -I scripts/brand/demo.py target/release/magpie-rust assets/demo.svg`

## よくある質問（FAQ）

<details>
<summary><strong><code>magpie-rust connect</code> で Claude Code / Codex / OpenCode の既存設定は壊れませんか？元に戻す方法は？</strong></summary>

壊れません。設定を変更する前に各ファイルの無損失バックアップ `.magpie-rust.bak` と `.magpie-rust.json` マーカーを作成します（先にクライアントを終了してください）。`magpie-rust disconnect all` を実行すると元のバイト列をそのまま復元し、新規作成したファイルは削除します。接続後に手動編集があった場合は上書きせず警告します。

</details>

<details>
<summary><strong>OpenAI ↔ Anthropic のクロスプロトコル変換や 503 フェイルオーバーで API キーが混ざることはありますか？</strong></summary>

ありません。同一プロトコルのパススルーは元の `Authorization` または `x-api-key` をそのまま送信しますが、クロスプロトコル変換（`/bridge/v1/*`）や `503` 切替では他社の認証情報を転送しません。CLI／環境変数で指定する独立キー（`--anthropic-api-key` / `--openai-api-key`）のみを使用し、`magpie-rust.env`・`/api/status`・stderr ログには一切書き出しません。

</details>

<details>
<summary><strong>スマホ遮断スイッチにはクラウドサーバーやアカウントが必要ですか？</strong></summary>

不要です。すべて自宅や職場のローカル LAN 内 HTTPS（`companion.py` の `:9443`）で完結します。スマホで信頼されたローカル証明書と 120 秒間有効なワンタイム QR／リンクでペアリングし（24 時間 `HttpOnly` セッション、プロバイダキーはスマホに保存しません）、ゲートウェイ自体は `127.0.0.1:8787` に留まります。既定は読み取り専用で、`--control-dir` を明示したときのみ一時停止／再開が有効になります。

</details>

<details>
<summary><strong>Magpie と比べて、なぜ最小コアに絞っているのですか？</strong></summary>

設定済みのモデル一覧を提供し、グループ名を選択した接続先のモデル名に書き換えられます。

</details>

<details>
<summary><strong>ローカル拒否が 429 ではなく HTTP 400 なのはなぜですか？</strong></summary>

Claude Code・Codex・OpenCode は `429` を上流のレート制限と見なして自動リトライしたり理由を隠したりするためです。`400` と `x-should-retry: false` を返すことで即座に停止し、調整すべきフラグを明示できます。CLI バイナリ（`magpie-rust`）、設定ディレクトリ（`~/.config/magpie-rust/`）、`.magpie-rust.bak` バックアップはすべて統一され、旧設定は初回起動時に自動移行されます。

</details>

## ドキュメント一覧

| ドキュメント | 内容 |
| --- | --- |
| [リリースノート（`v0.14.23`）](docs/releases/v0.14.23.md) | ネイティブ MCP ルーター/Hub/オンデマンド/pin/probe、`mcp-client` と OpenWork、デスクトップ Extensions、任意 Bun ホスト、台帳確認とアップグレード/復元手順 |
| [変更履歴（CHANGELOG）](CHANGELOG.md) | バージョンごとの変更一覧 |
| [移行・検証ガイド](docs/migration.md) | 実行モード、機能比較（`v0.14.11` vs `yetone/magpie v0.1.7847`）、ローカルテスト、復元手順、CLI サイズ検証 |
| [MCP ルーティングと Hub](docs/mcp.md) | stdio ルーター、クライアント別ポリシー、`--probe`、`pin`、[ループバック Hub](docs/mcp-hub.md)、[オンデマンド発見](docs/mcp-on-demand.md) |
| [MCP クライアント配線と OpenWork](docs/mcp-client.md) | OpenWork を含む 6 クライアントの競合回避 `mcp-client` 配線・解除と任意の読み取り専用 DeskDive 例 |
| [ローカル Bun プラグインとミドルウェア](docs/plugin-host.md) | 任意の Bun ツールホスト、独立 `unpack`/`update`/`rollback`、Chat ミドルウェア、[プロバイダーホスト](docs/plugin-provider-host.md)、[ワーカー再利用](docs/plugin-reuse-experiment.md)、[本家ブリッジ](docs/plugin-bridge.md) |
| [デスクトップ Extensions パネル](docs/desktop-extensions.md) | オフライン拡張 UI、インライン確認、クリック式接続チェック、CLI 契約 |
| [アーキテクチャ](docs/architecture.md) | リクエスト経路、ガードレール、ブリッジ境界、一時停止ゲート |
| [デプロイガイド](docs/deployment.md) | ビルド済みバイナリ、Docker Compose、ヘルスチェック、隔離オプション |
| [サポートマトリクス](docs/support-matrix.md) | 検証済みプラットフォーム、クライアント版本、機能カバレッジ |
| [Android 署名手順](mobile/android/SIGNING.md) | オフライン署名、固定証明書フィンガープリント、チェックサム検証 |
| [セキュリティポリシー](SECURITY.md) | 脅威モデル、認証情報境界、脆弱性報告窓口 |
| [コントリビュートガイド](CONTRIBUTING.md) | 開発フロー、コード規約、PR チェックリスト |

## コントリビュートとコミュニティ

新しい AI コーディングクライアントの接続アダプター追加、クロスプロトコル変換や SSE 境界ケースのテスト拡充、8 言語ドキュメントの改善など、PR を歓迎しています。

PR を作成する前にローカルで検証を実行してください：

```sh
cargo fmt --check && cargo test --locked
```

- 質問や運用事例の共有は [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions) へ。
- バグ報告や機能要望は [GitHub Issues](https://github.com/wnzai/magpie-rust/issues) へ。
- [問題を報告](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [機能を提案](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [未マージの PR](https://github.com/wnzai/magpie-rust/pulls)
- 詳しいガイドラインは [`CONTRIBUTING.md`](CONTRIBUTING.md) をご覧ください。

## 関連プロジェクトと謝辞

> Magpie-Rust は独立した Rust プロジェクトです。[yetone/magpie](https://github.com/yetone/magpie) の公式プロジェクトではなく、提携や承認もありません。

[@wnzai](https://github.com/wnzai) によるその他のツール：

- **[UnRattle](https://github.com/wnzai/unrattle)**（[unrattle.online](https://unrattle.online/)）— Anthropic Rattle（`.rt`）を数ミリ秒で慣用的な Rust Cargo プロジェクトに変換（ブラウザ WASM + オフライン CLI）。
- **[Curtain](https://github.com/wnzai/curtain)** — Computer Use エージェントが Mac 画面で見ている内容を可視化・マスキング。
- **[Parachute](https://github.com/wnzai/parachute)** — AI 送信前に機密テキストやスクリーンショットをローカルで自動マスキングし、隠しプロンプト注入を検出。
- **[PortaPlug](https://github.com/wnzai/portaplug)** — OpenAI/Codex プラグインを Claude Code・Cursor・OpenCode でシームレスに実行。

コミュニティ · [LINUX DO](https://linux.do/)

[他のツール ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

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

### **役に立ったら、ぜひ ⭐ Star で応援してください！**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT ライセンス · Pure Rust · テレメトリゼロ · 独立プロジェクト（yetone/magpie とは無関係） · <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## ライセンス

[MIT](LICENSE)
